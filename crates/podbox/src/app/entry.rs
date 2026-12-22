//! CLI process entry: argv fast paths, panic hook, error rendering,
//! exit status, and the tracing/verbosity setup around the dispatch.
//! `main.rs` only calls [`main_entry`].

use std::ffi::OsString;
use std::process::ExitCode;

use anyhow::Result;
use usage_rs::embedded::Outcome;

use crate::app::{Ctx, dispatch, handlers, last_error, tracing_init};
use crate::cli::Cli;
use crate::commands;
use crate::error::PodboxError;
use crate::ui;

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
                let problem = crate::error::Problem {
                code: "internal_panic",
                summary: format!("podbox panicked: {payload}"),
                hint: Some(
                    "Run `podbox debug --bundle podbox-debug.tar.gz` and attach it to a bug report"
                        .to_string(),
                ),
                source: crate::error::Source::Host,
                detail: Some(detail),
            };
                last_error::write_last_error(&err, &problem);
            },
        )));
    }));
}

/// Real process entry called by `main.rs`: installs the panic hook, takes
/// the early argv fast paths (watchdog, tty-exec) before any tracing or
/// CLI parse, then parses and runs the command.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "help/version text is the stdout contract; usage errors flagged stderr go to stderr"
)]
pub fn main_entry() -> ExitCode {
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
    match Cli::embedded_outcome_paletted(&argv, crate::cli::help_palette()) {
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
        let problem = crate::error::Problem::from_anyhow(&e);
        // Spec 12/E3: every failure reaching this path leaves a
        // last-error.log (best-effort, never masks the real error) —
        // including ChildExit, whose own output was already shown but
        // whose versions/command context are exactly what the log is for.
        last_error::write_last_error(&e, &problem);
        if matches!(
            format,
            Some(crate::cli::OutputFormat::Json | crate::cli::OutputFormat::Ndjson)
        ) {
            let reported = e
                .downcast_ref::<PodboxError>()
                .is_some_and(PodboxError::json_reported);
            if !reported {
                // JSON detail only in the debug tier (spec 12/E7);
                // `message` is the short summary, `hint` additive.
                let payload = crate::contract::error_payload(&problem, ui::is_verbose());
                let text = match format {
                    Some(crate::cli::OutputFormat::Ndjson) => serde_json::to_string(&payload),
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

/// Exit status of a failed command: a typed [`PodboxError`] carries its
/// contract code (`PodboxError::exit_code`); any other error (a bare
/// `anyhow` context) exits 1.
fn exit_code_for_error(err: &anyhow::Error) -> ExitCode {
    err.downcast_ref::<PodboxError>()
        .map_or(ExitCode::FAILURE, |e| ExitCode::from(e.exit_code()))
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
    crate::process::set_timing_enabled(timing);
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
    let child_ms = u128::from(crate::process::spawn_total_ms());
    eprintln!("[podbox timing] total: {total_ms} ms");
    eprintln!(
        "[podbox timing] spawns: {} (child time: {child_ms} ms)",
        crate::process::spawn_count()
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
    tracing_init::init_tracing(verbosity, &cli.command);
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
        crate::config::validate_container_name("container", name)?;
    }
    match dispatch::needs_config(&cli.command) {
        dispatch::ConfigNeed::None => dispatch::dispatch_no_config(&ctx, &cli, target.as_deref()),
        dispatch::ConfigNeed::Named | dispatch::ConfigNeed::All | dispatch::ConfigNeed::Trusted => {
            dispatch::dispatch_with_config(&ctx, &cli, target.as_deref())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
