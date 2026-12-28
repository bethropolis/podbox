use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};

use crate::config::{Config, HostExecCwd};
use crate::process::FdCapturingReader;
use crate::protocol::{FrameRead, FrameReader, GuestMessage, HostMessage, write_frame};
use crate::socket_host::HostActions;
use crate::socket_host::{CwdMap, PING_INTERVAL};

use super::approval::authorize_host_exec;
use super::{
    Outcome, allowlisted_exec_env, exit_code_and_signal, host_exec_failed,
    resolve_host_exec_request,
};

/// Exactly how many descriptors a `HostExecV2` request carries: the child
/// reads fd 0 and writes fds 1 and 2. A peer that sends a different count
/// is refused rather than guessed at.
const EXEC_FD_COUNT: usize = 3;

/// How long the host-exec relay loop waits for a peer frame before it
/// reaps the child instead. Short enough for interactive Ctrl-C forwarding
/// when the host is idle.
const SIGNAL_RELAY_POLL: Duration = Duration::from_millis(100);

/// The parsed fields of a `HostExecV2` request, without its descriptors.
pub(in crate::socket_host) struct HostExecV2Request {
    pub(super) cmd: String,
    pub(super) args: Vec<String>,
    pub(super) env: Vec<(String, String)>,
    pub(super) cwd: Option<String>,
    pub(super) tty: bool,
}

impl HostExecV2Request {
    pub(in crate::socket_host) fn from_message(
        cmd: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<String>,
        tty: bool,
    ) -> Self {
        Self {
            cmd,
            args,
            env,
            cwd,
            tty,
        }
    }
}

/// What a guest cwd request resolves to on the host, after the config's
/// `integration.host_exec.cwd` policy and the container's bind mappings.
enum GuestCwd {
    /// Start the child in the mapped host directory.
    Mapped(String),
    /// Start in the host home: either the policy ignores the guest path or
    /// a `map` guest path had no mapping and the policy falls back. `warn`
    /// is the stderr note the guest sees through its own descriptor in the
    /// fallback case. A per-entry `refuse_home` guard converts this outcome
    /// to [`Refused`](Self::Refused) before anything executes.
    HostHome { warn: Option<String> },
    /// Run nothing: the cwd policy or per-entry home guard refuses the
    /// request.
    Refused,
}

/// Whether a mapped path resolves to the same directory as host home.
/// Canonicalization catches symlinked home paths and mappings; if either
/// path cannot be resolved, the lexical comparison is the best available
/// check and a nonexistent cwd will fail at spawn anyway.
fn resolves_to_host_home(host: &std::path::Path, host_home: &std::path::Path) -> bool {
    let host = std::fs::canonicalize(host).unwrap_or_else(|_| host.to_path_buf());
    let host_home = std::fs::canonicalize(host_home).unwrap_or_else(|_| host_home.to_path_buf());
    host == host_home
}

/// Resolve the configured cwd behaviour for a V2 request.
fn resolve_guest_cwd(
    cwd: &Option<String>,
    policy: HostExecCwd,
    cwd_map: &CwdMap,
    refuse_home: bool,
) -> GuestCwd {
    let resolved = if let Some(guest_path) = cwd {
        match policy {
            HostExecCwd::Home => GuestCwd::HostHome { warn: None },
            HostExecCwd::Map => match cwd_map.translate(guest_path) {
                Some(host) => GuestCwd::Mapped(host),
                None => GuestCwd::HostHome {
                    warn: Some(format!(
                        "host-exec: guest working directory '{guest_path}' has no mapping to the \
                         host; starting in the host home\n"
                    )),
                },
            },
            HostExecCwd::Refuse => match cwd_map.translate(guest_path) {
                Some(host) => GuestCwd::Mapped(host),
                None => GuestCwd::Refused,
            },
        }
    } else {
        // No path carried: the historical V2 default is the host home.
        GuestCwd::HostHome { warn: None }
    };

    if !refuse_home {
        return resolved;
    }
    match resolved {
        GuestCwd::HostHome { .. } => GuestCwd::Refused,
        GuestCwd::Mapped(host)
            if resolves_to_host_home(std::path::Path::new(&host), cwd_map.host_home()) =>
        {
            GuestCwd::Refused
        }
        other => other,
    }
}

/// Executable that carries the `internal-tty-exec` helper (see `main`).
///
/// Production re-execs *this* binary, so the slot stays empty. The socket
/// host's tests drive connections in-process, where `current_exe` is the
/// libtest harness and does not recognise the helper argv; they point this
/// at the real `podbox` binary instead.
static TTY_HELPER_EXE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Name the binary that provides the `internal-tty-exec` helper. The first
/// call wins; production never calls this.
pub(crate) fn set_tty_helper_exe(exe: std::path::PathBuf) {
    // First call wins; a later call is a harmless no-op.
    drop(TTY_HELPER_EXE.set(exe));
}

/// The executable to re-exec as the tty helper: the override when set,
/// otherwise this process.
fn tty_helper_exe() -> std::io::Result<std::path::PathBuf> {
    match TTY_HELPER_EXE.get() {
        Some(exe) => Ok(exe.clone()),
        None => std::env::current_exe(),
    }
}

/// Handle a `HostExecV2` message: run the allowlisted command with the
/// guest's descriptors as the child's stdio, relay signals to it while it
/// runs, and report its exit.
#[expect(
    clippy::disallowed_methods,
    clippy::manual_let_else,
    reason = "host-exec child spawn with guest fd stdio (no helper shapes this spawn); match arms return guest-facing refusal frames a let-else would obscure"
)]
pub(in crate::socket_host) fn handle_host_exec_v2(
    stream: &mut UnixStream,
    config: &Config,
    cwd_map: &CwdMap,
    actions: &dyn HostActions,
    container: &str,
    request: HostExecV2Request,
    fds: Vec<OwnedFd>,
) -> anyhow::Result<Outcome> {
    let HostExecV2Request {
        cmd,
        args,
        env,
        cwd,
        tty,
    } = request;
    // Descriptors are consumed by every path below: moved into the child's
    // stdio, or dropped here — dropping closes them, so a refused request
    // never leaves a stray fd describing guest state in the host process.
    // A tty request carries the slave end of the guest's own pty; the
    // descriptors still flow the same way.
    // The cwd policy and per-entry home guard are applied before anything
    // runs: a refusal must not execute a command whose working directory
    // the admin did not allow.
    let refuse_home = config
        .integration
        .host_exec
        .resolve(&cmd)
        .is_some_and(|entry| entry.refuse_home_enabled());
    let guest_cwd = resolve_guest_cwd(&cwd, config.integration.host_exec.cwd, cwd_map, refuse_home);
    if let GuestCwd::Refused = &guest_cwd {
        let reason = if refuse_home {
            match &cwd {
                Some(path) => format!(
                    "host-exec: refusing '{cmd}' with guest working directory '{path}': \
                     refuse_home = true forbids starting in the host home; use a mapped \
                     directory or set refuse_home = false explicitly"
                ),
                None => format!(
                    "host-exec: refusing '{cmd}': no guest working directory was supplied and \
                     refuse_home = true forbids starting in the host home; use a mapped \
                     directory or set refuse_home = false explicitly"
                ),
            }
        } else {
            match &cwd {
                Some(path) => format!(
                    "host-exec: refusing to execute with guest working directory '{path}': \
                     no known mapping to the host (integration.host_exec.cwd = \"refuse\")"
                ),
                None => "host-exec: refusing the request".to_string(),
            }
        };
        return host_exec_v2_refused(stream, &reason, "not_allowed");
    }
    let canonical_path = match resolve_host_exec_request(&config.integration, &cmd, &args) {
        Ok(p) => p,
        Err(msg) => return host_exec_failed(stream, &msg),
    };
    let Some(entry) = config.integration.host_exec.resolve(&cmd) else {
        return host_exec_failed(
            stream,
            &format!("Permission denied: '{cmd}' is not in the host-exec allowlist"),
        );
    };
    if let Err(msg) = authorize_host_exec(config, actions, container, &cmd, entry, &args) {
        return host_exec_failed(stream, &msg);
    }
    let ok_fds = match <Vec<OwnedFd> as TryInto<[OwnedFd; EXEC_FD_COUNT]>>::try_into(fds) {
        Ok(f) => f,
        Err(_) => {
            return host_exec_v2_refused(
                stream,
                &format!(
                    "host-exec: the request must carry exactly {EXEC_FD_COUNT} descriptors (stdin, stdout, stderr)"
                ),
                "bad_request",
            );
        }
    };

    // Security model: these descriptors arrived from the guest over the
    // host connection and are guest-side pipes, files and terminals —
    // plumbing between the guest's own processes. With them as its stdio
    // the host child reads and writes what the guest asked it to, and the
    // host gains no access it did not already have for running the
    // allowlisted command. The delivery copies are consumed by the child's
    // stdio and dropped right after spawn, so fds are closed here rather
    // than leaked into later requests.
    let [child_stdin, child_stdout, child_stderr] = ok_fds;

    // Open the canonical binary and spawn through `/proc/self/fd/<fd>`
    // (non-tty only): the kernel executes the file this descriptor pins,
    // so a container that swaps the path between `canonicalize` above and
    // exec — the writable-allowlist TOCTOU — cannot redirect the spawn to
    // a replacement binary. Clearing `FD_CLOEXEC` lets the child inherit
    // the descriptor across the exec (its `/proc/self/fd` then resolves
    // to the same open file); it is restored right after `spawn`, and
    // fork copies the descriptor table, so restoring in the parent
    // cannot race the child's exec. The tty path keeps spawning by path
    // through a re-exec helper (below): its session/controlling-tty
    // setup makes the fd dance unsafe to combine, and a tty session is
    // interactive by definition.
    let mut exec_file: Option<std::fs::File> = None;
    let program_path: std::path::PathBuf = if tty {
        canonical_path.clone()
    } else {
        match std::fs::File::open(&canonical_path) {
            Ok(file) => {
                let cleared = rustix::io::fcntl_setfd(file.as_fd(), rustix::io::FdFlags::empty());
                if let Err(e) = cleared {
                    return host_exec_failed(
                        stream,
                        &format!("host-exec: failed to exec '{cmd}': {e}"),
                    );
                }
                let path = std::path::PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
                exec_file = Some(file);
                path
            }
            Err(e) => {
                return host_exec_failed(
                    stream,
                    &format!("host-exec: failed to exec '{cmd}': {e}"),
                );
            }
        }
    };

    // Only the allowlisted keys reach through; the child otherwise runs in
    // the host daemon's own environment. The cwd policy and per-entry
    // `refuse_home` guard decide where the child starts: `map` uses the
    // matching host directory, while `home` and map-fallback outcomes are
    // reachable only when the guard is explicitly disabled.
    // A tty child needs its own session with the guest pty as controlling
    // terminal (U2): instead of an unsafe `pre_exec` closure in this
    // process, spawn a fresh copy of this binary as the `internal-tty-exec`
    // helper (dispatched at the top of `main`, next to the watchdog fast
    // path). The helper runs `setsid` + `TIOCSCTTY` with safe rustix calls,
    // then `exec`s the target — same pid, so the wait/signal-relay
    // semantics below are unchanged. Env and cwd set on the helper command
    // are inherited across its exec.
    let mut command = if tty {
        match tty_helper_exe() {
            Ok(exe) => {
                let mut c = Command::new(exe);
                c.arg("internal-tty-exec")
                    .arg("--")
                    .arg(&program_path)
                    .args(&args);
                c
            }
            Err(e) => {
                return host_exec_failed(
                    stream,
                    &format!("host-exec: failed to locate the tty helper copy of podbox: {e}"),
                );
            }
        }
    } else {
        // `/proc/self/fd/<fd>` is the executable *source* only: argv[0]
        // stays the allowlisted canonical path, so a program that inspects
        // its own name or re-execs itself sees what the user configured,
        // not a transient descriptor path.
        let mut c = Command::new(&program_path);
        c.arg0(&canonical_path);
        c.args(&args);
        c
    };
    for (key, value) in allowlisted_exec_env(&env) {
        command.env(key, value);
    }
    match guest_cwd {
        GuestCwd::Mapped(host_dir) => {
            tracing::info!("host-exec: starting child in mapped host cwd {host_dir:?}");
            command.current_dir(host_dir);
        }
        GuestCwd::HostHome { warn } => {
            // The fallback warning goes through the guest's own stderr
            // descriptor, before any child output: no protocol frame is
            // needed and both the pipe and pty session shapes deliver it.
            if let Some(text) = warn {
                rustix::io::write(&child_stderr, text.as_bytes()).ok();
            }
            command.current_dir(cwd_map.host_home());
        }
        // Unreachable: a refusal returned above, and there is no path
        // that resolves to `Refused` twice.
        GuestCwd::Refused => {}
    }
    // Own process group for pipe sessions: a relayed SIGINT/SIGTERM reaches
    // the child and nothing above it, unlike a child sharing the daemon's
    // group. A tty child gets its own session instead (ties the terminal
    // to it and gives it a group of its pid anyway), and must NOT be made
    // a group leader here, or the helper's `setsid` would fail.
    if !tty {
        command.process_group(0);
    }
    let child = command
        .stdin(Stdio::from(child_stdin))
        .stdout(Stdio::from(child_stdout))
        .stderr(Stdio::from(child_stderr))
        .spawn();
    // The spawn is done (successfully or not): put the exec descriptor
    // back behind `FD_CLOEXEC` so no later child inherits it from us.
    if let Some(file) = &exec_file {
        drop(crate::process::set_cloexec(file.as_fd())); // best effort: FD_CLOEXEC hardening for the passed fd (see above)
    }

    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::NotFound {
                format!("host-exec: '{cmd}' not found in allowlist path or host $PATH")
            } else {
                format!("host-exec: failed to execute '{cmd}': {e}")
            };
            return host_exec_failed(stream, &msg);
        }
    };

    // Spawn succeeded: the stdio descriptors are in the child now, and the
    // host's own copies are closed by `Stdio`'s drop after `spawn` — no
    // leaked fd holds the guest's pipes open past the child's lifetime.
    // The per-entry timeout kills only this child's group, and is reported
    // as a signal death like any other kill; a session with no configured
    // timeout is never time-limited here, and neither is a tty session —
    // an interactive child outliving its request is correct behaviour.
    let timeout = if tty {
        None
    } else {
        config
            .integration
            .host_exec
            .resolve(&cmd)
            .and_then(|entry| entry.timeout_secs())
            .map(Duration::from_secs)
    };
    run_child_with_signal_relay(stream, &mut child, timeout)?;
    Ok(Outcome::Ok)
}

/// Refuse a `HostExecV2` request before anything runs: a typed `Error`
/// frame, with the request's descriptors (if any) dropped by the caller of
/// this handler not being run.
fn host_exec_v2_refused(
    stream: &mut UnixStream,
    reason: &str,
    code: &str,
) -> anyhow::Result<Outcome> {
    write_frame(
        stream,
        &HostMessage::Error {
            reason: reason.to_string(),
            code: Some(code.to_string()),
        },
    )?;
    Ok(Outcome::Refused)
}

/// While a V2 child runs, the connection carries relay messages only:
/// poll the peer for `HostExecSignal` frames with a short timeout and
/// reap the child in the gaps. On any disconnect or foreign frame with
/// attached descriptors, stray descriptors are closed, and the child is
/// killed and reaped so nothing outlives its session.
///
/// `timeout` is the allowlist entry's configured execution timeout: once
/// it expires the child's process group is SIGKILLed and the death is
/// reported like any signal death (`128 + 9`, signal 9). `None` — the
/// default for entries without `timeout` — never time-limits the child.
#[expect(
    clippy::unwrap_used,
    reason = "invariant: `exited` is set before this point on every loop exit path"
)]
fn run_child_with_signal_relay(
    stream: &mut UnixStream,
    child: &mut std::process::Child,
    timeout: Option<Duration>,
) -> anyhow::Result<()> {
    let pgid = Pid::from_child(child);
    let mut reader = FrameReader::new();
    stream.set_read_timeout(Some(SIGNAL_RELAY_POLL))?;
    let deadline = timeout.map(|t| std::time::Instant::now() + t);

    let mut exited: Option<std::process::ExitStatus> = None;
    while exited.is_none() {
        // Check the child and the deadline on every iteration, not only
        // after a read timeout: a peer sending a steady stream of signal
        // frames would otherwise keep reads returning before the poll gap
        // and never let the deadline fire.
        match child.try_wait() {
            Ok(Some(status)) => {
                exited = Some(status);
                break;
            }
            Ok(None) => {
                // A child that exits inside the poll gap is reaped
                // normally: the deadline never kills a command that
                // finished on its own. Only a live child past its deadline
                // gets the kill.
                if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                    tracing::warn!("host-exec: allowlist entry timeout expired; killing the child");
                    let _ignored = kill_process_group(pgid, Signal::KILL); // best effort: teardown kill of the child's group; it may already have exited
                    exited = Some(child.wait()?);
                    break;
                }
            }
            // A reap failure means the child is gone and unknown: fail
            // loudly, the caller treats it as host drift.
            Err(e) => {
                stream.set_read_timeout(Some(PING_INTERVAL))?;
                return Err(anyhow::Error::from(e));
            }
        }

        // A peer that attaches descriptors to a relay frame misuses the
        // session: capture and close them instead of leaving them for a
        // later (different) request.
        let mut stray: Vec<OwnedFd> = Vec::new();
        let read = reader.read(&mut FdCapturingReader::new(stream, &mut stray));
        drop(stray);
        match read {
            Ok(FrameRead::Frame(bytes)) => {
                if let Ok(GuestMessage::HostExecSignal { sig }) =
                    serde_json::from_slice::<GuestMessage>(&bytes)
                {
                    relay_signal(pgid, sig);
                } else {
                    tracing::debug!("host-exec: ignoring non-relay frame while child runs");
                }
            }
            Ok(FrameRead::Eof) => {
                // The shim died without reporting: nothing is left to
                // write output to, so the child should not keep running.
                tracing::warn!("host-exec: peer closed the connection; killing the child");
                let _ignored = kill_process_group(pgid, Signal::KILL); // best effort: teardown kill; the child may already have exited
                child.wait()?;
                stream.set_read_timeout(Some(PING_INTERVAL))?;
                return Ok(());
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                // No frame within the poll interval; loop back to reap or
                // enforce the deadline.
            }
            Err(e) => {
                tracing::warn!("host-exec: relay read failed: {e}");
                let _ignored = kill_process_group(pgid, Signal::KILL); // best effort: teardown kill; the child may already have exited
                drop(child.wait()); // best effort: reap after kill; the failure path is already being reported
                stream.set_read_timeout(Some(PING_INTERVAL))?;
                return Err(anyhow::Error::from(e));
            }
        }
    }

    stream.set_read_timeout(Some(PING_INTERVAL))?;
    let (exit_code, signal) = exit_code_and_signal(exited.as_ref().unwrap());
    write_frame(stream, &HostMessage::HostExecDone { exit_code, signal })?;
    Ok(())
}

/// Map a guest-relayed signal number to the child's process group. Only
/// the shim's known set is relayed (SIGHUP, SIGINT, SIGTERM, SIGWINCH):
/// `HostExecSignal` is a relay channel for terminal signals, not an
/// arbitrary host API, so any other number is dropped with a log. Relay
/// errors are debug-logged, since a child that has just exited races any
/// late `HostExecSignal` with an unavoidable `ESRCH`.
fn relay_signal(pgid: Pid, sig: i32) {
    let signal = match sig {
        1 => Signal::HUP,
        2 => Signal::INT,
        15 => Signal::TERM,
        28 => Signal::WINCH,
        other => {
            tracing::debug!("host-exec: ignoring unforwardable signal {other}");
            return;
        }
    };
    // The child leads its own process group (`process_group(0)` at spawn
    // for pipe sessions, the helper's `setsid` for tty sessions), so the
    // relay reaches only it — not the daemon's group — however the guest
    // shim was itself signalled.
    match kill_process_group(pgid, signal) {
        Err(e) if e.raw_os_error() == rustix::io::Errno::SRCH.raw_os_error() => {}
        Err(e) => {
            tracing::debug!("host-exec: relay of signal {} failed: {e}", signal.as_raw())
        }
        Ok(()) => {
            tracing::debug!(
                "host-exec: relayed signal {} to the child's group",
                signal.as_raw()
            )
        }
    }
}
