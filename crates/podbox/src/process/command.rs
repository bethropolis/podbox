use std::ffi::OsString;
use std::io::{self, BufRead, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

/// Number of child spawns observed while timing is enabled
/// (`PODBOX_TIMING=1`, see [`set_timing_enabled`]). Zero-cost when timing
/// is off: the counters only move behind the [`TIMING_ENABLED`] gate.
static SPAWN_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Sum of child wall times (milliseconds) while timing is enabled.
static SPAWN_TOTAL_MS: AtomicU64 = AtomicU64::new(0);
static TIMING_ENABLED: AtomicBool = AtomicBool::new(false);

/// Enable the spawn counters behind the `PODBOX_TIMING=1` phase table.
/// Called once at startup from `main`; when unset (the default) the
/// counters never move.
pub fn set_timing_enabled(enabled: bool) {
    TIMING_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Whether the spawn counters are collecting (see [`set_timing_enabled`]).
pub fn timing_enabled() -> bool {
    TIMING_ENABLED.load(Ordering::Relaxed)
}

/// How many children this process has spawned through these helpers while
/// timing was enabled.
pub fn spawn_count() -> usize {
    SPAWN_COUNT.load(Ordering::Relaxed)
}

/// Total wall time (milliseconds) spent waiting for those children.
pub fn spawn_total_ms() -> u64 {
    SPAWN_TOTAL_MS.load(Ordering::Relaxed)
}

/// Record one finished spawn: bump the timing counters (only when timing
/// is enabled) and emit the xtrace line at debug level (spec 14/G2):
/// `+ <argv> (<ms> ms, exit N)`. The argv is rendered with secret values
/// redacted — see [`describe_for_log`].
fn note_spawn(bin: &str, args: &[OsString], started: Instant, status: ExitStatus) {
    let ms = started.elapsed().as_millis();
    if TIMING_ENABLED.load(Ordering::Relaxed) {
        SPAWN_COUNT.fetch_add(1, Ordering::Relaxed);
        SPAWN_TOTAL_MS.fetch_add(u64::try_from(ms).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
    tracing::debug!(
        "+ {} ({} ms, exit {})",
        describe_for_log(bin, args),
        ms,
        exit_code_of(status)
    );
}

/// Whether an env/flag key names a secret (spec 14/G2 redaction rule):
/// `secret`, `token`, `password`, `api[_-]?key` (case-insensitive).
fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "secret", "token", "password", "passwd", "api_key", "api-key", "apikey",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

/// `bin arg...` rendered for the xtrace log only: shell-quoted like
/// [`describe`], but a `KEY=VALUE` argument whose key looks secret loses
/// its value, and so does the argument following a bare secret flag
/// (`--password hunter2`). Debug output goes to the user's own terminal /
/// journal, but there is no reason to spray credentials into either.
fn describe_for_log(bin: &str, args: &[OsString]) -> String {
    let mut parts: Vec<String> = vec![bin.to_string()];
    let mut prev_was_secret_flag = false;
    for arg in args {
        let text = arg.to_string_lossy();
        if prev_was_secret_flag {
            parts.push("<redacted>".to_string());
        } else if let Some((key, _)) = text.split_once('=') {
            if is_secret_key(key) {
                parts.push(format!("{key}=<redacted>"));
            } else {
                parts.push(shell_quote(&text));
            }
        } else {
            parts.push(shell_quote(&text));
        }
        prev_was_secret_flag = !text.contains('=') && is_secret_key(&text);
    }
    parts.join(" ")
}

/// Build a `Vec<OsString>` from a slice of `&str`/`&String` literals.
pub fn args<S: AsRef<str>>(items: &[S]) -> Vec<OsString> {
    items.iter().map(|s| OsString::from(s.as_ref())).collect()
}

/// Replace the current process with the given binary and arguments.
///
/// Uses `CommandExt::exec()` so the shell gets a real TTY.
/// On success this function never returns; on failure it returns an error.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn exec_replace(bin: &str, args: &[OsString]) -> anyhow::Error {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let err = cmd.exec();
    anyhow::Error::from(err).context(format!("failed to exec {bin}"))
}

/// Run a command, capturing stdout and stderr.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn run_piped(bin: &str, args: &[OsString]) -> anyhow::Result<Output> {
    let started = Instant::now();
    let output = Command::new(bin)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?
        .wait_with_output()?;
    note_spawn(bin, args, started, output.status);
    Ok(output)
}

/// Run a command with `input` written to stdin, capturing stdout/stderr.
///
/// Used to feed secret material to `podman secret create` without putting it
/// in argv (so it never reaches the xtrace log) or in error messages.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn run_piped_with_stdin(bin: &str, args: &[OsString], input: &[u8]) -> anyhow::Result<Output> {
    let started = Instant::now();
    let mut child = Command::new(bin)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // Best effort: a child that exits early makes this a broken pipe;
        // the exit status and stderr below are the real report.
        drop(stdin.write_all(input));
    }
    let output = child.wait_with_output()?;
    note_spawn(bin, args, started, output.status);
    Ok(output)
}

/// Spawn a command attached to the current terminal.
///
/// Returns the exit status without judging it. Mutating callers should use
/// [`spawn_interactive_checked`]; this stays for callers that pass the status
/// on (for example `enter`, which forwards the shell's exit code).
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn spawn_interactive(bin: &str, args: &[OsString]) -> anyhow::Result<ExitStatus> {
    let started = Instant::now();
    let status = Command::new(bin).args(args).status()?;
    note_spawn(bin, args, started, status);
    Ok(status)
}

/// Run a command and fail if it exits non-zero.
///
/// The error names the program, its shell-quoted arguments, and the trimmed
/// stderr, so a failed `podman` call is visible in the message rather than
/// reported as success.
pub fn run_checked(bin: &str, args: &[OsString]) -> anyhow::Result<Output> {
    let output = run_piped(bin, args)?;
    if !output.status.success() {
        anyhow::bail!(
            "{} failed ({}): {}",
            describe(bin, args),
            status_text(output.status),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output)
}

/// Spawn an interactive command and fail if it exits non-zero.
///
/// Stdio is inherited, so the child's own diagnostics are already on the
/// terminal. The returned error is [`PodboxError::ChildExit`], which carries
/// the child's code to the process exit status without adding a second message.
pub fn spawn_interactive_checked(bin: &str, args: &[OsString]) -> anyhow::Result<()> {
    let status = spawn_interactive(bin, args)?;
    if status.success() {
        return Ok(());
    }
    Err(crate::error::PodboxError::ChildExit(exit_code_of(status)).into())
}

/// Exit code to report for a finished child.
///
/// A normal exit gives its code. A signal gives the shell convention `128 + n`.
pub fn exit_code_of(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(1)
}

/// Shell-quoted `bin arg...` for error messages.
fn describe(bin: &str, args: &[OsString]) -> String {
    std::iter::once(bin.to_string())
        .chain(args.iter().map(|a| shell_quote(&a.to_string_lossy())))
        .collect::<Vec<_>>()
        .join(" ")
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn status_text(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit {code}"),
        None => format!("killed by signal {}", exit_code_of(status) - 128),
    }
}

/// Run a command while teeing stdout+stderr into a log file.
///
/// Every child line is appended to `log` as produced. When `mirror` is true
/// (verbose mode) lines are also echoed to our stdout so long operations
/// stream live; otherwise output is captured silently and the caller shows a
/// tail from the log on failure.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn run_with_log(
    bin: &str,
    args: &[OsString],
    log: &mut std::fs::File,
    mirror: bool,
) -> anyhow::Result<ExitStatus> {
    let started = Instant::now();
    let mut child = Command::new(bin)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::Error::new(e).context(format!("failed to execute {bin}")))?;

    let mut out = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("stdout was not piped"))?;
    let mut err = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("stderr was not piped"))?;
    let mut log_out = log.try_clone()?;
    let mut log_err = log.try_clone()?;

    let t_out = std::thread::spawn(move || tee_stream(&mut out, &mut log_out, false, mirror));
    let t_err = std::thread::spawn(move || tee_stream(&mut err, &mut log_err, true, mirror));

    let status = child.wait()?;
    drop(t_out.join()); // best effort: the thread ends on its own (EOF/stop flag); there is nothing left to collect
    drop(t_err.join()); // best effort: the thread ends on its own (EOF/stop flag); there is nothing left to collect
    drop(log.flush()); // best effort: flush of the spawn log on teardown; the captured output is already complete
    note_spawn(bin, args, started, status);
    Ok(status)
}

/// Copy one child pipe into the log until EOF; optionally mirror to stderr.
fn tee_stream<R: io::Read, W: io::Write>(src: &mut R, dst: &mut W, to_stderr: bool, mirror: bool) {
    let mut reader = io::BufReader::new(src);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if dst.write_all(line.as_bytes()).is_err() {
                    break;
                }
                if mirror {
                    // best effort: optional mirroring of child output to the terminal; the piped capture is authoritative
                    if to_stderr {
                        drop(io::stderr().write_all(line.as_bytes()));
                    } else {
                        drop(io::stdout().write_all(line.as_bytes()));
                    }
                }
            }
        }
    }
}

/// Run a command with a timeout, capturing stdout and stderr.
///
/// The child process receives SIGKILL after `timeout` if it has not exited.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn run_piped_timeout(
    bin: &str,
    args: &[OsString],
    timeout: Duration,
) -> anyhow::Result<Output> {
    let started = Instant::now();
    let child = Command::new(bin)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let output = wait_child_timeout(child, timeout)?;
    note_spawn(bin, args, started, output.status);
    Ok(output)
}

/// Run an interactive command with a timeout (SIGTERM, then SIGKILL).
///
/// Unlike `run_piped_timeout`, this sends SIGTERM first with a 5-second
/// grace period before SIGKILL, giving well-behaved processes a chance
/// to clean up.
#[expect(
    clippy::disallowed_methods,
    reason = "process/ is the sanctioned spawn home (AGENTS.md); raw Command::new is confined to this module"
)]
pub fn spawn_interactive_timeout(
    bin: &str,
    args: &[OsString],
    timeout: Duration,
) -> anyhow::Result<ExitStatus> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    spawn_interactive_timeout_cmd(&mut cmd, timeout, Some((bin, args)))
}

/// Same as [`spawn_interactive_timeout`] but takes a pre-built command so
/// callers can set stdin/stdout (e.g. null stdin for one-shot exec).
pub fn spawn_interactive_timeout_with_stdio(
    cmd: &mut Command,
    timeout: Duration,
) -> anyhow::Result<ExitStatus> {
    spawn_interactive_timeout_cmd(cmd, timeout, None)
}

fn spawn_interactive_timeout_cmd(
    cmd: &mut Command,
    timeout: Duration,
    logged: Option<(&str, &[OsString])>,
) -> anyhow::Result<ExitStatus> {
    // The xtrace line needs the argv: the by-name callers supply it, the
    // pre-built-command caller only exposes its program, so those spawns
    // log the program alone.
    let (log_bin, log_args): (String, Vec<OsString>) = match logged {
        Some((bin, args)) => (bin.to_string(), args.to_vec()),
        None => (cmd.get_program().to_string_lossy().into_owned(), Vec::new()),
    };
    let started = Instant::now();
    let mut child = cmd.spawn()?;
    let pid = Pid::from_child(&child);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if rx.recv_timeout(timeout).is_err() {
            let _ignored = kill_process(pid, Signal::TERM); // best effort: escalating teardown; the child may already have exited
            std::thread::sleep(Duration::from_secs(5));
            let _ignored = kill_process(pid, Signal::KILL); // best effort: teardown kill; the child may already have exited and wait() reaps it
        }
    });
    let status = child.wait()?;
    let _ignored = tx.send(()); // best effort: the receiver may already be gone; there is nothing to recover
    note_spawn(&log_bin, &log_args, started, status);
    Ok(status)
}

/// Wait for a child process to complete, enforcing a timeout via SIGKILL.
pub fn wait_child_timeout(child: std::process::Child, timeout: Duration) -> anyhow::Result<Output> {
    Ok(crate::protocol::sysutil::wait_child_timeout(
        child, timeout,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_builds_osstring_vec() {
        let v = args(&["foo", "bar", "baz"]);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], "foo");
        assert_eq!(v[1], "bar");
        assert_eq!(v[2], "baz");
    }

    #[test]
    fn run_checked_fails_on_nonzero_and_names_stderr() {
        let err = run_checked("sh", &args(&["-c", "echo boom >&2; exit 3"])).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("exit 3"), "missing status: {text}");
        assert!(text.contains("boom"), "missing stderr: {text}");
    }

    #[test]
    fn run_checked_succeeds_on_zero() {
        assert!(run_checked("true", &[]).is_ok());
    }

    #[test]
    fn spawn_interactive_checked_reports_child_exit_code() {
        let err = spawn_interactive_checked("sh", &args(&["-c", "exit 3"])).unwrap_err();
        let code = err
            .downcast_ref::<crate::error::PodboxError>()
            .map(|e| matches!(e, crate::error::PodboxError::ChildExit(3)));
        assert_eq!(code, Some(true), "expected ChildExit(3), got {err:#}");
    }

    #[test]
    fn spawn_interactive_checked_passes_success_through() {
        assert!(spawn_interactive_checked("true", &[]).is_ok());
    }

    #[test]
    fn signal_exit_maps_to_shell_convention() {
        let status = spawn_interactive("sh", &args(&["-c", "kill -TERM $$"])).unwrap();
        assert_eq!(exit_code_of(status), 143);
    }

    #[test]
    fn shell_quote_leaves_plain_words_and_quotes_the_rest() {
        assert_eq!(shell_quote("dev-box_1"), "dev-box_1");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn xtrace_rendering_redacts_secret_values() {
        let rendered = describe_for_log(
            "podman",
            &args(&[
                "exec",
                "-e",
                "API_KEY=hunter2",
                "--password",
                "s3cret",
                "plain",
            ]),
        );
        assert!(rendered.contains("API_KEY=<redacted>"), "{rendered}");
        assert!(rendered.contains("<redacted> plain"), "{rendered}");
        assert!(!rendered.contains("hunter2"), "{rendered}");
        assert!(!rendered.contains("s3cret"), "{rendered}");
        // Non-secret assignments pass through quoted as before.
        let rendered = describe_for_log("podman", &args(&["exec", "-e", "DEBUG=1"]));
        assert!(rendered.contains("DEBUG=1"), "{rendered}");
    }

    #[test]
    fn args_accepts_mixed_types() {
        let s = String::from("hello");
        let v = args(&["a", &s, "c"]);
        assert_eq!(v[1], "hello");
    }
}
