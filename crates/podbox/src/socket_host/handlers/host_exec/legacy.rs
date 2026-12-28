use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

use crate::config::{Config, HostExecCwd};
use crate::protocol::{ExecStream, HostMessage, write_frame};
use crate::socket_host::{CwdMap, HostActions};

use super::approval::authorize_host_exec;
use super::{Outcome, exit_code_and_signal, host_exec_failed, resolve_host_exec_request};

/// Default cap for a legacy (non fd-passing) host-exec child when its
/// allowlist entry sets no `timeout`. The fd-passing session instead uses
/// the entry's own timeout or none at all.
const HOST_EXEC_TIMEOUT: Duration = Duration::from_mins(1);

/// Total output (stdout + stderr) a streaming host-exec child may produce
/// before it is killed. Bounds host memory and keeps every frame far under
/// the frame cap. Per-entry configuration would need a config key.
const MAX_HOST_EXEC_OUTPUT: u64 = 64 * 1024 * 1024;

/// One read from a streaming child's pipe. Small enough that the JSON
/// encoding of a chunk stays far under the frame cap.
const EXEC_CHUNK_LEN: usize = 16 * 1024;

/// Handle a `HostExec` message from the guest.
///
/// When the guest negotiated `host_exec_stream`, the child's pipes are
/// forwarded in raw-byte chunks as the command runs, so output larger
/// than a frame (or not valid UTF-8) survives. Otherwise the whole output
/// is buffered and sent as one frame per pipe, exactly as before, for
/// guests that predate streaming.
/// One legacy host-exec request: the command, its arguments, and whether the
/// guest negotiated streaming output.
#[derive(Debug, Clone, Copy)]
pub(in crate::socket_host) struct LegacyHostExec<'a> {
    pub cmd: &'a str,
    pub args: &'a [String],
    pub streaming: bool,
}

/// Execute an allowlisted command on the host, relaying its output to the
/// guest (or streaming it when the guest negotiated that capability).
#[expect(
    clippy::disallowed_methods,
    reason = "host-exec child spawn with inherited/piped guest stdio; no process helper shapes this spawn"
)]
pub(in crate::socket_host) fn handle_host_exec(
    stream: &mut UnixStream,
    config: &Config,
    cwd_map: &CwdMap,
    actions: &dyn HostActions,
    container: &str,
    request: LegacyHostExec<'_>,
) -> anyhow::Result<Outcome> {
    let LegacyHostExec {
        cmd,
        args,
        streaming,
    } = request;
    let canonical_path = match resolve_host_exec_request(&config.integration, cmd, args) {
        Ok(p) => p,
        Err(msg) => return host_exec_failed(stream, &msg),
    };
    let Some(entry) = config.integration.host_exec.resolve(cmd) else {
        return host_exec_failed(
            stream,
            &format!("Permission denied: '{cmd}' is not in the host-exec allowlist"),
        );
    };
    // The legacy request carries no guest working directory, so its
    // effective cwd is always the host home. Apply the same guardrails the
    // fd-passing session enforces for that outcome before anything runs.
    if entry.refuse_home_enabled() {
        let msg = format!(
            "host-exec: refusing '{cmd}': the legacy request carries no guest working directory \
             and refuse_home = true forbids starting in the host home; set refuse_home = false \
             explicitly"
        );
        return host_exec_failed(stream, &msg);
    }
    if config.integration.host_exec.cwd == HostExecCwd::Refuse {
        let msg = format!(
            "host-exec: refusing to execute '{cmd}': the legacy request carries no guest working \
             directory and integration.host_exec.cwd = \"refuse\""
        );
        return host_exec_failed(stream, &msg);
    }
    if let Err(msg) = authorize_host_exec(config, actions, container, cmd, entry, args) {
        return host_exec_failed(stream, &msg);
    }
    let timeout = entry
        .timeout_secs()
        .map_or(HOST_EXEC_TIMEOUT, Duration::from_secs);

    match Command::new(&canonical_path)
        .args(args)
        .current_dir(cwd_map.host_home())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => {
            if streaming {
                stream_child_output(stream, child, timeout, MAX_HOST_EXEC_OUTPUT)?;
                Ok(Outcome::Ok)
            } else {
                buffered_child_output(stream, child, timeout)?;
                Ok(Outcome::Ok)
            }
        }
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::NotFound {
                format!("host-exec: '{cmd}' not found in allowlist path or host $PATH")
            } else {
                format!("host-exec: failed to execute '{cmd}': {e}")
            };
            host_exec_failed(stream, &msg)
        }
    }
}

/// Wait for the child, then send its whole stdout and stderr as one frame
/// each. Preserves the historical framing for guests that did not
/// negotiate `host_exec_stream`.
fn buffered_child_output(
    stream: &mut UnixStream,
    child: std::process::Child,
    timeout: Duration,
) -> anyhow::Result<()> {
    let output = crate::process::wait_child_timeout(child, timeout)?;
    if !output.stdout.is_empty() {
        write_frame(
            stream,
            &HostMessage::HostExecStdout {
                data: String::from_utf8_lossy(&output.stdout).to_string(),
            },
        )?;
    }
    if !output.stderr.is_empty() {
        write_frame(
            stream,
            &HostMessage::HostExecStderr {
                data: String::from_utf8_lossy(&output.stderr).to_string(),
            },
        )?;
    }
    let (exit_code, signal) = exit_code_and_signal(&output.status);
    write_frame(stream, &HostMessage::HostExecDone { exit_code, signal })?;
    Ok(())
}

/// One item moving from a streaming child's pipe readers to the sender.
enum ExecChunk {
    Out(Vec<u8>),
    Err(Vec<u8>),
    OutEof,
    ErrEof,
}

/// Forward a streaming child's pipes as raw-byte chunks until both hit
/// EOF, then report the exit. Kills the child when `timeout` elapses or
/// `max_bytes` of total output is exceeded.
pub(in crate::socket_host) fn stream_child_output(
    stream: &mut UnixStream,
    mut child: std::process::Child,
    timeout: Duration,
    max_bytes: u64,
) -> anyhow::Result<()> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<ExecChunk>();
    if let Some(pipe) = stdout {
        pump_pipe(pipe, tx.clone(), ExecChunk::Out, ExecChunk::OutEof);
    }
    if let Some(pipe) = stderr {
        pump_pipe(pipe, tx.clone(), ExecChunk::Err, ExecChunk::ErrEof);
    }
    drop(tx);

    // Same killer as the buffered path: SIGKILL past the timeout. The done
    // signal disarms it once the child has been reaped.
    let pid = Pid::from_child(&child);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if done_rx.recv_timeout(timeout).is_err() {
            let _ignored = kill_process(pid, Signal::KILL); // best effort: teardown kill; the child may already have exited and wait() reaps it
        }
    });

    let mut eofs = 0;
    let mut total: u64 = 0;
    while eofs < 2 {
        let (payload, wire_stream) = match rx.recv() {
            Ok(ExecChunk::Out(data)) => (data, ExecStream::Stdout),
            Ok(ExecChunk::Err(data)) => (data, ExecStream::Stderr),
            Ok(ExecChunk::OutEof | ExecChunk::ErrEof) => {
                eofs += 1;
                continue;
            }
            // Readers only exit after sending their EOF; a dead channel
            // here means both are gone.
            Err(_) => break,
        };
        total = total.saturating_add(payload.len() as u64);
        if total > max_bytes {
            tracing::warn!("host-exec: output exceeded {max_bytes} bytes, killing child");
            let _ignored = kill_process(pid, Signal::KILL); // best effort: teardown kill; the child may already have exited and wait() reaps it
            write_frame(
                stream,
                &HostMessage::HostExecStderr {
                    data: format!("host-exec: output exceeded {max_bytes} bytes, truncated"),
                },
            )?;
            // Reap the killed child; unread pipe data dies with the
            // readers, which exit on EOF by themselves.
            child.wait()?; // best effort: reap after kill; the failure path is already being reported
            write_frame(
                stream,
                &HostMessage::HostExecDone {
                    exit_code: 1,
                    signal: None,
                },
            )?;
            let _ignored = done_tx.send(()); // best effort: the receiver may already be gone; there is nothing to recover
            return Ok(());
        }
        write_frame(
            stream,
            &HostMessage::HostExecOutput {
                stream: wire_stream,
                data: payload,
            },
        )?;
    }
    let status = child.wait()?;
    let _ignored = done_tx.send(()); // best effort: the receiver may already be gone; there is nothing to recover
    let (exit_code, signal) = exit_code_and_signal(&status);
    write_frame(stream, &HostMessage::HostExecDone { exit_code, signal })?;
    Ok(())
}

/// Copy one child pipe into the channel in 16 KiB chunks until EOF, then
/// report EOF. A broken pipe (child killed) ends the stream like an EOF.
fn pump_pipe<R: std::io::Read + Send + 'static>(
    mut pipe: R,
    tx: std::sync::mpsc::Sender<ExecChunk>,
    wrap: fn(Vec<u8>) -> ExecChunk,
    eof: ExecChunk,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; EXEC_CHUNK_LEN];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => {
                    let _ignored = tx.send(eof); // best effort: the receiver may already be gone; there is nothing to recover
                    return;
                }
                Ok(n) => {
                    if tx.send(wrap(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let _ignored = tx.send(eof); // best effort: the receiver may already be gone; there is nothing to recover
                    return;
                }
            }
        }
    });
}
