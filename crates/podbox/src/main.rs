//! Binary entrypoint: option parsing, tracing init, and the exit-code
//! mapping of the client contract. Everything else lives in the `main/*`
//! modules — [`dispatch`] classifies and runs commands, [`resolve`] is the
//! single config-resolution chain, [`handlers`] holds shared command
//! helpers, and [`ctx`] threads dispatch-level flags into handlers.

use std::ffi::OsString;
use std::process::ExitCode;

use anyhow::Result;
use usage_rs::embedded::Outcome;

use podbox::cli::{Cli, Command};
use podbox::error::PodboxError;
use podbox::ui;

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "command data output, dry-run previews, and progress confirmations are intentional stdout; warnings go to stderr"
)]
mod commands;

#[path = "main/ctx.rs"]
mod ctx;

#[path = "main/dispatch.rs"]
mod dispatch;

#[path = "main/handlers.rs"]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "profile listing is stdout contract output; rebuild hints go to stderr"
)]
mod handlers;

#[path = "main/resolve.rs"]
#[expect(
    clippy::print_stderr,
    reason = "first-run wizard offer is a diagnostic stderr notice"
)]
mod resolve;

use ctx::Ctx;

/// Whether `command` is a long-running unit process rather than an
/// interactive CLI invocation. Units log to the journal; the CLI logs to
/// stderr so `-v` is visible in the terminal on systemd hosts.
fn is_unit_command(command: &Command) -> bool {
    matches!(
        command,
        Command::Serve(_) | Command::Compositor(_) | Command::InternalStdinWatchdog(_)
    )
}

/// Default tracing level when neither `PODBOX_LOG` nor `RUST_LOG` is set.
/// Interactive CLI defaults to `warn` (diagnostics only); long-running
/// units keep `info` in the journal.
fn default_level(verbosity: u8, unit: bool) -> &'static str {
    match verbosity {
        0 if unit => "info",
        0 => "warn",
        1 => "debug",
        _ => "trace",
    }
}

/// Build the env filter: `PODBOX_LOG` wins over `RUST_LOG`, which wins over
/// the verbosity-derived default. An empty or invalid value falls through
/// to the next source.
fn env_filter_from(
    verbosity: u8,
    unit: bool,
    podbox_log: Option<&str>,
    rust_log: Option<&str>,
) -> tracing_subscriber::EnvFilter {
    for value in [podbox_log, rust_log].into_iter().flatten() {
        let value = value.trim();
        if !value.is_empty() {
            if let Ok(filter) = tracing_subscriber::EnvFilter::try_new(value) {
                return filter;
            }
        }
    }
    tracing_subscriber::EnvFilter::new(default_level(verbosity, unit))
}

fn init_tracing(verbosity: u8, command: &Command) {
    use tracing_subscriber::prelude::*;
    let unit = is_unit_command(command);
    let env_filter = env_filter_from(
        verbosity,
        unit,
        std::env::var("PODBOX_LOG").ok().as_deref(),
        std::env::var("RUST_LOG").ok().as_deref(),
    );
    if unit {
        // Long-running host units (serve/compositor/watchdog) run under
        // systemd: journald is the right sink, stderr only as fallback
        // when no journal socket is reachable (manual runs, tests).
        // The syslog identifier tags each role's events so they can be
        // filtered (`podbox events` reads the host one); event fields
        // are emitted unprefixed so the journal record reads
        // `container=… cap=… action=… outcome=… ms=…` (spec 14/G4).
        let identifier = match command {
            Command::Serve(_) => commands::events::HOST_EVENT_IDENTIFIER,
            Command::Compositor(_) => "podbox-compositor",
            _ => "podbox-unit",
        };
        if let Ok(layer) = tracing_journald::layer() {
            let layer = layer
                .with_syslog_identifier(identifier.to_string())
                .with_field_prefix(None);
            drop(
                tracing_subscriber::registry() // best effort: tracing init at startup; already-initialized must not abort the process
                    .with(env_filter)
                    .with(layer)
                    .try_init(),
            );
            return;
        }
    }
    // Interactive CLI: always stderr, even on systemd hosts. Installing
    // only the journald layer here made `-v`/`RUST_LOG` produce no visible
    // output on any systemd machine.
    drop(
        tracing_subscriber::fmt() // best effort: tracing init at startup; already-initialized must not abort the process
            .compact()
            .without_time()
            .with_target(verbosity >= 2)
            .with_env_filter(env_filter)
            .with_writer(std::io::stderr)
            .try_init(),
    );
}

/// Hidden subcommand the stdin watchdog child is spawned with (see
/// `commands::runtime::watchdog::spawn_stdin_watchdog`).
const WATCHDOG_COMMAND: &str = "internal-stdin-watchdog";

/// Pure recogniser for the watchdog fast path: `Some(pid)` only for the
/// exact spawned shape `[WATCHDOG_COMMAND, <pid>]` with a `u32`-parseable
/// pid. Anything else (missing/garbage pid, extra args, another command)
/// is `None` and falls through to the normal handling in [`main`].
fn watchdog_parent_pid(args: &[OsString]) -> Option<u32> {
    let [command, pid] = args else {
        return None;
    };
    if command.to_str() != Some(WATCHDOG_COMMAND) {
        return None;
    }
    pid.to_str()?.parse().ok()
}

/// Hidden subcommand the tty host-exec helper is spawned with (see
/// `socket_host::handlers::host_exec::v2`): the daemon re-execs this binary
/// already carrying the guest pty as stdio, the helper claims it as the
/// controlling terminal, then execs the real target in the same pid.
const TTY_EXEC_COMMAND: &str = "internal-tty-exec";

/// Pure recogniser for the tty-exec fast path: `Some((target, rest))` only
/// for the exact spawned shape `[TTY_EXEC_COMMAND, "--", target, args...]`.
/// Anything else (missing separator/target, another command) is `None` and
/// falls through to the normal handling in [`main`].
fn tty_exec_target(args: &[OsString]) -> Option<(&OsString, &[OsString])> {
    let [command, sep, target, rest @ ..] = args else {
        return None;
    };
    if command.to_str() != Some(TTY_EXEC_COMMAND) || sep.to_str() != Some("--") {
        return None;
    }
    Some((target, rest))
}

/// Body of the `internal-tty-exec` helper: become a session leader, claim
/// stdin (the guest pty slave the daemon handed us as stdio) as the
/// controlling terminal, then exec the target. On success this never
/// returns (same pid, so the daemon's wait/signal relay is unchanged);
/// setup failures report on stderr — which is the child's own stderr,
/// wired to that same pty — and exit nonzero.
#[expect(
    clippy::print_stderr,
    reason = "helper setup failures go to the child's stderr (the guest pty) by design"
)]
#[expect(
    clippy::disallowed_methods,
    reason = "the tty-exec helper must exec the target directly (CommandExt::exec); process helpers spawn and wait, which would break session-leader identity"
)]
fn exec_tty_target(target: &OsString, rest: &[OsString]) -> ExitCode {
    use std::os::fd::AsFd;
    use std::os::unix::process::CommandExt as _;

    if let Err(e) = rustix::process::setsid() {
        eprintln!("podbox: internal-tty-exec: setsid failed: {e}");
        return ExitCode::FAILURE;
    }
    let stdin = std::io::stdin();
    if let Err(e) = rustix::process::ioctl_tiocsctty(stdin.as_fd()) {
        eprintln!("podbox: internal-tty-exec: setting the controlling terminal failed: {e}");
        return ExitCode::FAILURE;
    }
    let err = std::process::Command::new(target).args(rest).exec();
    eprintln!(
        "podbox: internal-tty-exec: failed to exec {}: {err}",
        target.to_string_lossy()
    );
    ExitCode::from(127)
}

/// Panic hook (spec 14/G6): a panic is a podbox bug, so say so, point at
/// the debug bundle + issue tracker, and leave the panic with a forced
/// backtrace in `last-error.log` (the same writer the error path uses).
/// The hook must never panic itself; the file write is additionally
/// wrapped in `catch_unwind`. With `panic = "abort"` the hook still runs
/// before the abort.
#[expect(
    clippy::print_stderr,
    reason = "panic report goes to stderr by design (see fn doc)"
)]
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload: String = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "unknown panic".to_string()
        };
        let location = info.location().map_or_else(String::new, |loc| {
            format!("{}:{}:{}", loc.file(), loc.line(), loc.column())
        });
        let backtrace = std::backtrace::Backtrace::force_capture();
        let repository = env!("CARGO_PKG_REPOSITORY");
        let report_hint = if repository.is_empty() {
            "the project's issue tracker".to_string()
        } else {
            format!("{repository}/issues")
        };
        eprintln!("podbox hit an internal bug (panic): {payload} at {location}");
        eprintln!(
            "This is a bug in podbox, not in your config. Please report it at {report_hint} \
             — a `podbox debug --bundle podbox-debug.tar.gz` bundle (redacted) helps most."
        );
        // best effort: panic-path reporting; the original panic is already reported on stderr
        drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || {
                let detail = format!("panic: {payload} at {location}\n{backtrace}");
                let err = anyhow::anyhow!("{detail}");
                let problem = podbox::error::Problem {
                code: "internal_panic",
                summary: format!("podbox panicked: {payload}"),
                hint: Some(
                    "Run `podbox debug --bundle podbox-debug.tar.gz` and attach it to a bug report"
                        .to_string(),
                ),
                source: podbox::error::Source::Host,
                detail: Some(detail),
            };
                write_last_error(&err, &problem);
            },
        )));
    }));
}

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "help/version text is the stdout contract; usage errors flagged stderr go to stderr"
)]
fn main() -> ExitCode {
    install_panic_hook();
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Fast path (01/P5): the watchdog child is a fresh exec of this binary,
    // so dispatch it before the full CLI parse (and therefore before
    // `init_tracing` inside `run`) to skip that startup cost in the child.
    if let Some(parent_pid) = watchdog_parent_pid(&argv) {
        // No tracing subscriber on this path by design; watchdog errors are
        // best-effort cleanup, so map `Err` to FAILURE without printing.
        // (`watchdog` is re-exported at `commands::runtime`; the module
        // itself is private to `runtime`.)
        return match commands::runtime::run_stdin_watchdog(parent_pid) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if argv
        .first()
        .is_some_and(|arg| arg.to_str() == Some(WATCHDOG_COMMAND))
    {
        // Flag present but pid missing/unparseable (or extra args): a
        // malformed internal invocation. Exit 2 (usage) directly instead
        // of falling through to the full parser — the watchdog is only
        // ever spawned by us with a valid pid, so this can only be a
        // manual/mangled invocation, and the parser adds nothing here.
        return ExitCode::from(2);
    }
    // Fast path (U2): the tty host-exec helper is a fresh exec of this
    // binary (see `TTY_EXEC_COMMAND`), dispatched before the full CLI
    // parse like the watchdog: it only claims the controlling terminal
    // and execs the real target.
    if let Some((target, rest)) = tty_exec_target(&argv) {
        return exec_tty_target(target, rest);
    }
    if argv
        .first()
        .is_some_and(|arg| arg.to_str() == Some(TTY_EXEC_COMMAND))
    {
        // Flag present but not in the exact spawned shape: a malformed
        // internal invocation (only the host-exec tty path spawns this,
        // always with "--" and a target). Exit 2 like the watchdog.
        return ExitCode::from(2);
    }
    match Cli::embedded_outcome_paletted(&argv, podbox::cli::help_palette()) {
        Outcome::Parsed(cli) => run_main(cli),
        Outcome::Exit(exit) => {
            if exit.stderr {
                eprint!("{}", exit.text);
            } else {
                print!("{}", exit.text);
            }
            ExitCode::from(u8::try_from(exit.code).unwrap_or(1))
        }
    }
}

#[expect(
    clippy::print_stdout,
    reason = "JSON error envelope on stdout in JSON/NDJSON mode is the client contract"
)]
fn run_main(cli: Cli) -> ExitCode {
    let format = dispatch::command_output_format(&cli.command);
    if let Err(e) = run(cli) {
        // Contract: in JSON mode failures also print a structured error on
        // stdout (same exit code). Diagnostics stay on stderr either way.
        // Skipped when the command already printed its JSON report and the
        // error only carries the exit status (doctor failures, --check).
        // NDJSON streams get the compact one-line form so line parsers keep
        // working; the envelope terminates the stream.
        // One presentable form drives the JSON envelope, the human
        // rendering (once, by tier), and last-error.log. Non-PodboxError
        // failures (incl. Problem-carrying ones from systemd) map through
        // Problem::from_anyhow: code "error" unless a Problem was carried.
        let problem = podbox::error::Problem::from_anyhow(&e);
        // Spec 12/E3: every failure reaching this path leaves a
        // last-error.log (best-effort, never masks the real error) —
        // including ChildExit, whose own output was already shown but
        // whose versions/command context are exactly what the log is for.
        write_last_error(&e, &problem);
        if matches!(
            format,
            Some(podbox::cli::OutputFormat::Json | podbox::cli::OutputFormat::Ndjson)
        ) {
            let reported = e
                .downcast_ref::<PodboxError>()
                .is_some_and(PodboxError::json_reported);
            if !reported {
                // JSON detail only in the debug tier (spec 12/E7);
                // `message` is the short summary, `hint` additive.
                let payload = podbox::contract::error_payload(&problem, ui::is_verbose());
                let text = match format {
                    Some(podbox::cli::OutputFormat::Ndjson) => serde_json::to_string(&payload),
                    _ => serde_json::to_string_pretty(&payload),
                };
                if let Ok(text) = text {
                    println!("{text}");
                }
            }
        }
        if !matches!(
            e.downcast_ref::<PodboxError>(),
            Some(PodboxError::ChildExit(_))
        ) {
            ui::error_problem(&problem);
        }
        exit_code_for_error(&e)
    } else {
        ExitCode::SUCCESS
    }
}

/// Best-effort `last-error.log` writer (spec 12/E3). Never panics and never
/// masks the original error: every failure here is ignored by the caller.
fn write_last_error(err: &anyhow::Error, problem: &podbox::error::Problem) {
    drop(write_last_error_inner(err, problem)); // best effort: diagnostic last-error log; see fn doc — failures must never mask the real error
}

fn write_last_error_inner(
    err: &anyhow::Error,
    problem: &podbox::error::Problem,
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let Some(path) = last_error_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // argv[1] only: the full argv may carry the user's own command
    // arguments (and secrets) meant for the container, not for a log.
    let command = std::env::args_os()
        .nth(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    let contents = last_error_contents(
        err,
        problem,
        command.as_deref(),
        podman_version_line().as_deref(),
    );
    let redacted = redact_log(&contents, std::env::var("HOME").ok().as_deref());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(redacted.as_bytes())?;
    // An existing file keeps its old mode across truncate; tighten it.
    drop(std::fs::set_permissions(
        &path,
        std::fs::Permissions::from_mode(0o600),
    )); // best effort: permission hardening on the diagnostic log; the write above already succeeded
    Ok(())
}

/// `$XDG_STATE_HOME/podbox/last-error.log` via `dirs::state_dir()` (which
/// honours `XDG_STATE_HOME`, else `$HOME/.local/state`), with an explicit
/// `$HOME`-based fallback when even that has no answer.
fn last_error_path() -> Option<std::path::PathBuf> {
    let base = dirs::state_dir().or_else(|| {
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .map(|home| home.join(".local").join("state"))
    })?;
    Some(base.join("podbox").join("last-error.log"))
}

/// One `podman --version` spawn with a short timeout; `None` (section
/// skipped) on any failure — this must never delay or fail the error path
/// beyond the timeout.
fn podman_version_line() -> Option<String> {
    let output = podbox::process::run_piped_timeout(
        "podman",
        &podbox::process::args(&["--version"]),
        std::time::Duration::from_secs(2),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// The log body: timestamp, versions, argv[1] command name, the Problem
/// triple, and the full detail. Unredacted here; [`redact_log`] runs last.
fn last_error_contents(
    err: &anyhow::Error,
    problem: &podbox::error::Problem,
    command: Option<&str>,
    podman_version: Option<&str>,
) -> String {
    let detail = problem.detail.clone().unwrap_or_else(|| format!("{err:?}"));
    let mut out = format!(
        "time: {}\npodbox: {} (build {})\n",
        podbox::history::now_rfc3339(),
        podbox::VERSION,
        podbox::BUILD_VERSION,
    );
    use std::fmt::Write as _;
    if let Some(podman_version) = podman_version.filter(|v| !v.trim().is_empty()) {
        let _written = writeln!(out, "podman: {}", podman_version.trim()); // best effort: writing to an in-memory String cannot fail
    }
    if let Some(command) = command.filter(|c| !c.is_empty()) {
        let _written = writeln!(out, "command: {command}"); // best effort: writing to an in-memory String cannot fail
    }
    let _written = write!(
        // best effort: writing to an in-memory String cannot fail
        out,
        "code: {}\nsummary: {}\n",
        problem.code,
        problem.summary
    );
    if let Some(hint) = problem.hint.as_deref() {
        let _written = writeln!(out, "hint: {hint}"); // best effort: writing to an in-memory String cannot fail
    }
    let _written = writeln!(out, "detail:\n{detail}"); // best effort: writing to an in-memory String cannot fail
    out
}

const LAST_ERROR_MAX_BYTES: usize = 64 * 1024;

/// Redact secrets and the home prefix, then cap at 64 KiB. A line naming a
/// secret-ish key with an `=` loses everything after the `=` (over-redaction
/// is safe for a best-effort debug log); `$HOME` collapses to `~`.
fn redact_log(text: &str, home: Option<&str>) -> String {
    let mut joined = text
        .lines()
        .map(redact_secrets_in_line)
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        joined = joined.replace(home, "~");
    }
    truncate_to_bytes(&joined, LAST_ERROR_MAX_BYTES)
}

fn redact_secrets_in_line(line: &str) -> String {
    const KEYS: &[&str] = &[
        "secret", "token", "password", "api_key", "api-key", "apikey",
    ];
    // ASCII fold: byte indices stay aligned with `line` for slicing.
    let lower = line.to_ascii_lowercase();
    let key_at = KEYS.iter().filter_map(|key| lower.find(key)).min();
    let Some(pos) = key_at else {
        return line.to_string();
    };
    match line[pos..].find('=') {
        Some(eq) => format!("{}=<redacted>", &line[..pos + eq]),
        None => line.to_string(),
    }
}

fn truncate_to_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    const MARKER: &str = "\n<truncated>\n";
    let mut end = max.saturating_sub(MARKER.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{MARKER}", &text[..end])
}

fn exit_code_for_error(err: &anyhow::Error) -> ExitCode {
    if let Some(podbox_err) = err.downcast_ref::<PodboxError>() {
        match podbox_err {
            // 2: the definition file (or the explicit `--config` file) is missing,
            // unreadable or unparseable. A missing `--config` is a hard error here.
            PodboxError::DefinitionNotFound { .. }
            | PodboxError::ConfigFileMissing { .. }
            | PodboxError::ProjectUntrusted { .. }
            | PodboxError::DefinitionReadFailed(_)
            | PodboxError::DefinitionParseFailed(_) => ExitCode::from(2),
            PodboxError::ContainerMissing(_) => ExitCode::from(3),
            PodboxError::BuildFailed(_) | PodboxError::PodmanInspectFailed { .. } => {
                ExitCode::from(4)
            }
            PodboxError::PodmanNotFound => ExitCode::from(5),
            // 64 is EX_USAGE: a name that cannot be used. Not 2, which is the
            // definition-file code above.
            PodboxError::InvalidName { .. } => ExitCode::from(64),
            PodboxError::ChildExit(code) => ExitCode::from(u8::try_from(*code).unwrap_or(1)),
            PodboxError::PullFailed { .. } | PodboxError::TagFailed { .. } => ExitCode::from(6),
            // Publish errors.
            PodboxError::ManifestMissing { .. }
            | PodboxError::ManifestInvalid { .. }
            | PodboxError::PublishDefinitionLoad { .. }
            | PodboxError::ContainerfileNameInvalid { .. }
            | PodboxError::InvalidOptionValue { .. } => ExitCode::from(2),
            PodboxError::ImageMissing { .. } => ExitCode::from(3),
            PodboxError::NoTags { .. } | PodboxError::NotBuildable { .. } => ExitCode::from(1),
            PodboxError::EngineUnavailable { engine, .. } => {
                if engine == "podman" {
                    ExitCode::from(5)
                } else {
                    ExitCode::from(1)
                }
            }
            PodboxError::BaseUnresolved { .. }
            | PodboxError::RegistryProbeFailed { .. }
            | PodboxError::AuthFailed { .. }
            | PodboxError::PublishPushFailed { .. } => ExitCode::from(6),
            PodboxError::RegistryProbeUnavailable => ExitCode::from(5),
            _ => ExitCode::FAILURE,
        }
    } else {
        ExitCode::FAILURE
    }
}

/// Effective verbosity tier (spec 12/E2): `-v`/`-vv` win, then `--debug`
/// or `PODBOX_DEBUG=1` promote a plain invocation to the debug tier (1).
/// `--debug` is an `-v` alias for discoverability; it drives both the
/// tracing level and the error-rendering tier in `ui`.
fn effective_verbosity(cli: &Cli) -> u8 {
    if cli.global.verbose > 0 {
        return cli.global.verbose;
    }
    let podbox_debug =
        std::env::var("PODBOX_DEBUG").is_ok_and(|value| matches!(value.trim(), "1" | "true"));
    u8::from(cli.global.debug || podbox_debug)
}

/// `PODBOX_TIMING=1` phase table (spec 14/G2): one env lookup at
/// startup arms the spawn counters in `process`; the table prints to
/// stderr after the command finishes (success or failure — `run_main`
/// still renders errors exactly as before). Unset, everything here is a
/// single env check and the counters never move.
fn run(cli: Cli) -> Result<()> {
    let timing =
        std::env::var("PODBOX_TIMING").is_ok_and(|value| matches!(value.trim(), "1" | "true"));
    podbox::process::set_timing_enabled(timing);
    let started = std::time::Instant::now();
    let result = run_inner(cli);
    if timing {
        print_timing(started);
    }
    result
}

#[expect(
    clippy::print_stderr,
    reason = "PODBOX_TIMING diagnostics go to stderr so stdout stays the command contract"
)]
fn print_timing(started: std::time::Instant) {
    let total_ms = started.elapsed().as_millis();
    let child_ms = u128::from(podbox::process::spawn_total_ms());
    eprintln!("[podbox timing] total: {total_ms} ms");
    eprintln!(
        "[podbox timing] spawns: {} (child time: {child_ms} ms)",
        podbox::process::spawn_count()
    );
    eprintln!(
        "[podbox timing] podbox itself: {} ms",
        total_ms.saturating_sub(child_ms)
    );
}

fn run_inner(mut cli: Cli) -> Result<()> {
    ui::set_quiet(cli.global.quiet);
    let verbosity = effective_verbosity(&cli);
    ui::set_verbose(verbosity);
    init_tracing(verbosity, &cli.command);
    tracing::debug!("podbox starting (verbosity={verbosity})");

    // `exec` / `run` accept an optional leading container name (podman-style).
    // Must run before config resolution so the promoted name wins over
    // PODBOX_CONTAINER / active context, but never overrides an explicit -C.
    handlers::promote_leading_container_name(&mut cli.command, &mut cli.global.container);
    dispatch::validate_cli_names(&cli)?;

    // Exit early if podman is not installed — clean error instead of a cryptic
    // spawn failure deep in the stack.
    if dispatch::needs_podman(&cli.command) && which::which("podman").is_err() {
        return Err(PodboxError::PodmanNotFound.into());
    }

    let ctx = Ctx::from_cli(&cli);
    let target = dispatch::target_name(&cli.command, cli.global.container.as_deref());
    // `$PODBOX_CONTAINER` and the active context enter after
    // `validate_cli_names`, so validate the resolved target too.
    if let Some(name) = &target {
        podbox::config::validate_container_name("container", name)?;
    }
    match dispatch::needs_config(&cli.command) {
        dispatch::ConfigNeed::None => dispatch::dispatch_no_config(&ctx, &cli, target),
        dispatch::ConfigNeed::Named | dispatch::ConfigNeed::All | dispatch::ConfigNeed::Trusted => {
            dispatch::dispatch_with_config(&ctx, &cli, target)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use podbox::cli::command::{CompositorArgs, InternalStdinWatchdogArgs, ServeArgs};

    #[test]
    fn unit_commands_are_serve_compositor_and_watchdog() {
        assert!(is_unit_command(&Command::Serve(ServeArgs {
            name: "dev".into(),
        })));
        assert!(is_unit_command(&Command::Compositor(CompositorArgs {
            name: "dev".into(),
        })));
        assert!(is_unit_command(&Command::InternalStdinWatchdog(
            InternalStdinWatchdogArgs { parent_pid: 1 }
        )));
    }

    #[test]
    fn cli_defaults_to_warn_and_units_to_info() {
        assert_eq!(default_level(0, false), "warn");
        assert_eq!(default_level(0, true), "info");
        assert_eq!(default_level(1, false), "debug");
        assert_eq!(default_level(1, true), "debug");
        assert_eq!(default_level(2, false), "trace");
    }

    #[test]
    fn podbox_log_wins_over_rust_log_and_verbosity() {
        let filter = env_filter_from(0, false, Some("podbox=debug"), Some("trace"));
        assert!(filter.to_string().contains("podbox=debug"), "{filter}");

        let filter = env_filter_from(0, false, None, Some("trace"));
        assert!(filter.to_string().contains("trace"), "{filter}");

        // Empty and invalid values fall through to the verbosity default.
        let filter = env_filter_from(1, false, Some("  "), Some("=not a filter="));
        assert!(filter.to_string().contains("debug"), "{filter}");
    }

    fn sample_problem() -> podbox::error::Problem {
        podbox::error::Problem {
            code: "unit_missing",
            summary: "systemd unit not found".into(),
            hint: Some("run `podbox enable`".into()),
            source: podbox::error::Source::Systemd,
            detail: Some("Unit x.service not found.".into()),
        }
    }

    #[test]
    fn last_error_contents_carry_code_versions_and_detail() {
        let err = anyhow::anyhow!("Unit x.service not found.");
        let text = last_error_contents(
            &err,
            &sample_problem(),
            Some("start"),
            Some("podman version 6.2.1"),
        );
        assert!(text.contains("code: unit_missing"), "{text}");
        assert!(text.contains("summary: systemd unit not found"), "{text}");
        assert!(text.contains("podbox: "), "{text}");
        assert!(text.contains("podman: podman version 6.2.1"), "{text}");
        assert!(text.contains("command: start"), "{text}");
        assert!(text.contains("Unit x.service not found."), "{text}");
        // No podman version obtainable: the section is skipped, not faked.
        let text = last_error_contents(&err, &sample_problem(), None, None);
        assert!(!text.contains("podman:"), "{text}");
        assert!(!text.contains("command:"), "{text}");
    }

    #[test]
    fn redact_log_hides_secret_values_and_home_prefix() {
        let text = "API_KEY=hunter2\npassword = s3cret\nhome is /home/tester/box\nplain line";
        let out = redact_log(text, Some("/home/tester"));
        assert!(out.contains("API_KEY=<redacted>"), "{out}");
        assert!(out.contains("password =<redacted>"), "{out}");
        assert!(out.contains("home is ~/box"), "{out}");
        assert!(out.contains("plain line"), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        assert!(!out.contains("s3cret"), "{out}");
    }

    #[test]
    fn redact_log_caps_at_64_kib_on_a_char_boundary() {
        let text = "é".repeat(40_000); // 80_000 bytes, 2-byte chars
        let out = redact_log(&text, None);
        assert!(out.len() <= LAST_ERROR_MAX_BYTES, "{}", out.len());
        assert!(out.ends_with("<truncated>\n"), "{out:?}");
    }

    #[test]
    fn watchdog_parent_pid_accepts_the_exact_spawned_shape() {
        let args: Vec<OsString> = vec!["internal-stdin-watchdog".into(), "4242".into()];
        assert_eq!(watchdog_parent_pid(&args), Some(4242));
    }

    #[test]
    fn watchdog_parent_pid_rejects_missing_and_garbage_pids() {
        let missing: Vec<OsString> = vec!["internal-stdin-watchdog".into()];
        assert_eq!(watchdog_parent_pid(&missing), None);

        let garbage: Vec<OsString> = vec!["internal-stdin-watchdog".into(), "not-a-pid".into()];
        assert_eq!(watchdog_parent_pid(&garbage), None);

        let negative: Vec<OsString> = vec!["internal-stdin-watchdog".into(), "-1".into()];
        assert_eq!(watchdog_parent_pid(&negative), None);

        let extra: Vec<OsString> = vec![
            "internal-stdin-watchdog".into(),
            "4242".into(),
            "extra".into(),
        ];
        assert_eq!(watchdog_parent_pid(&extra), None);
    }

    #[test]
    fn tty_exec_target_accepts_the_exact_spawned_shape() {
        let args: Vec<OsString> = vec![
            "internal-tty-exec".into(),
            "--".into(),
            "/bin/bash".into(),
            "-l".into(),
        ];
        let (target, rest) = tty_exec_target(&args).expect("spawned shape recognised");
        assert_eq!(target.to_str(), Some("/bin/bash"));
        assert_eq!(rest, &[OsString::from("-l")]);
    }

    #[test]
    fn tty_exec_target_rejects_malformed_shapes() {
        // Missing separator, missing target, and unrelated commands.
        let no_sep: Vec<OsString> = vec!["internal-tty-exec".into(), "/bin/bash".into()];
        assert_eq!(tty_exec_target(&no_sep), None);
        let no_target: Vec<OsString> = vec!["internal-tty-exec".into(), "--".into()];
        assert_eq!(tty_exec_target(&no_target), None);
        let unrelated: Vec<OsString> = vec!["--".into(), "/bin/bash".into()];
        assert_eq!(tty_exec_target(&unrelated), None);
        assert_eq!(tty_exec_target(&[]), None);
    }

    #[test]
    fn watchdog_parent_pid_rejects_unrelated_commands() {
        let unrelated: Vec<OsString> = vec!["enter".into(), "dev".into()];
        assert_eq!(watchdog_parent_pid(&unrelated), None);

        assert_eq!(watchdog_parent_pid(&[]), None);
    }
}
