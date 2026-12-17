//! Minimal terminal-output helpers for the podbox CLI.
//!
//! Contract (`docs/cli.md`, `docs/clients.md`):
//! - Read commands print data on stdout; diagnostics always go to stderr.
//! - [`step`]/[`ok`] are human progress lines: suppressed by `--quiet`.
//! - [`warn`], [`hint`], [`error`], and [`error_problem`] are always shown:
//!   `-q` never hides errors.
//! - Errors render by verbosity tier (spec 12/E2): the default tier prints
//!   `Error: <summary>`, an optional `Hint:`, and — only when raw detail was
//!   captured — one `Details: re-run with --debug` line. The debug tier
//!   (`-v`, `--debug`, `PODBOX_DEBUG=1`) additionally prints the detail
//!   block (anyhow `Caused by:` chain, journal tail, raw stderr); trace
//!   (`-vv`) renders identically in this wave.
//! - Colors use `owo-colors` + `supports-color`, which honor `NO_COLOR`.
//!
//! This module is intentionally not a framework: plain functions, no macros,
//! no global logger. Verbosity beyond progress lines goes through `tracing`.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use owo_colors::{OwoColorize, Stream};

static QUIET: AtomicBool = AtomicBool::new(false);
static VERBOSE: AtomicU8 = AtomicU8::new(0);

/// Enable/disable quiet mode (wired to the global `--quiet` flag).
pub fn set_quiet(quiet: bool) {
    QUIET.store(quiet, Ordering::Relaxed);
}

pub fn is_quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

/// Store the `-v` count (0 = info, 1 = debug, 2+ = trace).
pub fn set_verbose(count: u8) {
    VERBOSE.store(count, Ordering::Relaxed);
}

/// True when any `--verbose` level is active. Long-running child processes
/// (podman build/pull) stream their output to the terminal in this mode
/// instead of being captured to the build log.
pub fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed) > 0
}

fn write_stderr(line: &str) {
    let _written = writeln!(std::io::stderr(), "{line}"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
}

/// Print a progress line ("→ msg") to stderr unless quiet.
pub fn step(msg: &str) {
    if is_quiet() {
        return;
    }
    let glyph = "→".if_supports_color(Stream::Stderr, |t| t.dimmed());
    write_stderr(&format!("{glyph} {msg}"));
}

/// Print a success line ("✔ msg") to stderr unless quiet.
pub fn ok(msg: &str) {
    if is_quiet() {
        return;
    }
    let mark = "✔".if_supports_color(Stream::Stderr, |t| t.green());
    let body = msg.if_supports_color(Stream::Stderr, |t| t.green());
    write_stderr(&format!("{mark} {body}"));
}

/// Print a warning to stderr (never suppressed).
pub fn warn(msg: &str) {
    let mark = "!".if_supports_color(Stream::Stderr, |t| t.yellow());
    let body = msg.if_supports_color(Stream::Stderr, |t| t.yellow());
    write_stderr(&format!("{mark} {body}"));
}

/// Print an actionable hint block to stderr (never suppressed).
pub fn hint(lines: &[&str]) {
    if lines.is_empty() {
        return;
    }
    let head = "Hint:".if_supports_color(Stream::Stderr, |t| t.cyan().bold().to_string());
    let mut err = std::io::stderr();
    let _written = writeln!(err, "\n{head} {}", lines[0]); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    for l in &lines[1..] {
        let _written = writeln!(err, "      {l}"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    }
}

/// Print the top-level error line to stderr (never suppressed).
///
/// Used once from `main`; command code should return errors instead of
/// printing them so exit-code mapping stays centralized. Prefer
/// [`error_problem`] for new call sites: it hides raw detail behind the
/// debug tier instead of printing the whole error chain.
pub fn error(msg: &str) {
    let head = "Error:".if_supports_color(Stream::Stderr, |t| t.red().bold().to_string());
    write_stderr(&format!("\n{head} {msg}"));
}

/// Print the top-level failure for a [`crate::error::Problem`] (never
/// suppressed, including under `--quiet`).
///
/// Default tier: `Error: <summary>`, then `Hint: <hint>` when present, then
/// — only when the problem carries detail beyond the summary — one line
/// `Details: re-run with --debug`. (The `podbox debug last` half of the
/// spec line arrives with spec 14's `debug` command; do not print it before
/// the command exists.) Debug tier (`-v`/`--debug`/`PODBOX_DEBUG=1`, i.e.
/// any [`is_verbose`]): additionally prints the detail block verbatim — for
/// chained anyhow errors that is the `Caused by:` chain, for start failures
/// the full diagnostic card.
pub fn error_problem(problem: &crate::error::Problem) {
    let head = "Error:".if_supports_color(Stream::Stderr, |t| t.red().bold().to_string());
    let mut err = std::io::stderr();
    let _written = writeln!(err, "\n{head} {}", problem.summary); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    if let Some(hint) = problem
        .hint
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        let _written = writeln!(err, "Hint: {hint}"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    }
    // Detail that merely restates the summary hides nothing, so it earns
    // neither the default-tier pointer nor a debug-tier block.
    let detail = problem
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != problem.summary.trim());
    if is_verbose()
        && let Some(detail) = detail
    {
        let _written = writeln!(err, "Details:"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
        for line in detail.lines() {
            let _written = writeln!(err, "{line}"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
        }
    } else if detail.is_some() {
        let _written = writeln!(err, "Details: re-run with --debug"); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    }
}

/// Print a dry-run plan line (`would: …`) to stderr, never suppressed.
///
/// Plans are diagnostics, not data: under `--output json` stdout must stay a
/// single JSON document, so they never go to stdout.
pub fn would(msg: &str) {
    write_stderr(&format!("would: {msg}"));
}

/// Format an OSC 9;4 taskbar/tab progress sequence
/// (`ESC ]9;4;<state>[;<pct>] BEL`, spec 09/O6): state `0` removes the
/// indicator, `1` sets it to `pct` percent, `2` is an error, `3` is
/// indeterminate (no percent emitted). Unknown states degrade to `1`;
/// percent is clamped to 100. Pure, so tests pin the bytes without a
/// terminal.
pub fn format_osc_progress(state: &str, percent: u8) -> String {
    let state = match state {
        "0" | "1" | "2" | "3" => state,
        _ => "1",
    };
    // OSC 9 is a de-facto family: `9;4;<state>` is ConEmu's progress
    // subcommand, adopted by many terminals. The shared codec keeps the
    // framing in one place; BEL is retained because that is the spelling
    // these terminals shipped with.
    let payload = if state == "3" {
        format!("4;{state}")
    } else {
        format!("4;{state};{}", percent.min(100))
    };
    crate::protocol::osc::Sequence::new(9, payload)
        .encode_string(crate::protocol::osc::Terminator::Bel)
}

/// Whether OSC progress may be emitted: only on a tty stderr, never under
/// `NO_COLOR` and never on a dumb terminal.
fn osc_progress_allowed(stderr_is_tty: bool, no_color: bool, term_is_dumb: bool) -> bool {
    stderr_is_tty && !no_color && !term_is_dumb
}

/// Emit taskbar/tab progress (OSC 9;4) for `percent` on stderr.
///
/// `label` names the operation for call sites/debugging; OSC 9;4 carries
/// no label field, so nothing textual is printed. Emits only when stderr
/// is a tty, `NO_COLOR` is unset and `TERM != dumb`.
///
/// Call sites (`build`, `pull`) emit coarse 0%/100% milestones only:
/// those commands stream child output through their own paths, so no
/// intermediate percentages are invented (spec 09/O6, wired spec 13).
pub fn osc_progress(percent: u8, label: &str) {
    use std::io::IsTerminal as _;

    let _ = label; // best effort: label is reserved for the deferred call-site wiring (see fn doc)
    let no_color = std::env::var_os("NO_COLOR").is_some();
    let term_is_dumb = std::env::var("TERM").is_ok_and(|term| term == "dumb");
    if !osc_progress_allowed(std::io::stderr().is_terminal(), no_color, term_is_dumb) {
        return;
    }
    let mut err = std::io::stderr().lock();
    let _written = write!(err, "{}", format_osc_progress("1", percent)); // best effort: diagnostic display to stderr; a broken pipe must not panic or mask the real error
    drop(err.flush()); // best effort: flush of diagnostic stderr display; nothing actionable on error
}

/// Per-invocation context threaded through command handlers.
///
/// Carries the global flags that affect prompting and planning so individual
/// commands do not have to thread `--yes`/`--force`/`--dry-run` separately.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub yes: bool,
    pub force: bool,
    pub dry_run: bool,
}

impl Ctx {
    pub fn new(yes: bool, force: bool, dry_run: bool) -> Self {
        Self {
            yes,
            force,
            dry_run,
        }
    }
}

/// Ask for confirmation.
///
/// - `ctx.yes` or `ctx.force` → Ok (no prompt).
/// - Non-TTY stdin without `--yes`/`--force` → `ConfirmationRequired`.
/// - User declines → `Cancelled`.
pub fn confirm(ctx: &Ctx, prompt: &str, default: bool) -> Result<(), crate::error::PodboxError> {
    use crate::error::PodboxError;
    use std::io::IsTerminal;

    if ctx.yes || ctx.force {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(PodboxError::ConfirmationRequired);
    }

    // dialoguer-based prompt so behaviour matches the rest of the CLI.
    let confirmed = dialoguer::Confirm::with_theme(&dialoguer::theme::ColorfulTheme::default())
        .with_prompt(prompt)
        .default(default)
        .interact()
        .map_err(|_| PodboxError::Cancelled)?;
    if confirmed {
        Ok(())
    } else {
        Err(PodboxError::Cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::{format_osc_progress, osc_progress_allowed};

    #[test]
    fn osc_progress_format_states_and_clamps() {
        assert_eq!(format_osc_progress("1", 42), "\x1b]9;4;1;42\x07");
        assert_eq!(format_osc_progress("1", 200), "\x1b]9;4;1;100\x07");
        assert_eq!(format_osc_progress("0", 0), "\x1b]9;4;0;0\x07");
        assert_eq!(format_osc_progress("2", 80), "\x1b]9;4;2;80\x07");
        // Indeterminate carries no percent field.
        assert_eq!(format_osc_progress("3", 0), "\x1b]9;4;3\x07");
        // Unknown states degrade to a determinate set-point.
        assert_eq!(format_osc_progress("bogus", 7), "\x1b]9;4;1;7\x07");
    }

    #[test]
    fn osc_progress_needs_tty_no_color_free_and_not_dumb() {
        assert!(osc_progress_allowed(true, false, false));
        assert!(!osc_progress_allowed(false, false, false));
        assert!(!osc_progress_allowed(true, true, false));
        assert!(!osc_progress_allowed(true, false, true));
    }
}
