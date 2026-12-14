//! systemd integration for podbox: unit control, status queries, and
//! diagnostics. `systemctl` helpers live in [`units`], status parsing and
//! diagnostics in [`status`].

mod status;
pub mod units;
pub use status::UnitStatus;
pub use units::{
    daemon_reload, enable_linger, enable_now_socket, is_available, is_unit_enabled, is_unit_failed,
    reset_failed, restart_unit, start_unit, stop_compositor, stop_socket_and_host, stop_unit,
    stop_x11,
};

use std::time::{Duration, Instant};

use anyhow::Result;

use crate::podman::{ContainerState, query_state};

use status::{diagnostic_card, journal_tail, query_unit_status};
use units::heal_missing_guest_socket;

const POLL_INTERVAL_MS: u64 = 300;

/// Phase of [`start_unit_friendly`] (spec 13/SM3): the start sequence
/// made explicit. Transitions are logged at debug; the sequence itself
/// (reload? → reset-failed → heal socket → start → poll → on error
/// heal+retry once → diagnose) is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartPhase {
    /// `query_unit_status` said a daemon-reload is needed; run it.
    Reload,
    /// `systemctl reset-failed` so a previously failed unit can start.
    ResetFailed,
    /// Rebind a vanished guest socket file before (re)starting.
    HealSocket,
    /// `systemctl start` the unit.
    Start,
    /// Poll podman state until the container reports running.
    Poll,
    /// First attempt failed: try the heal+retry-once edge.
    RetryHeal,
    /// Gather unit status + journal into the returned `Problem`.
    Diagnose,
}

impl StartPhase {
    fn enter(self, name: &str) {
        tracing::debug!("systemd: starting '{name}' phase {self:?}");
    }
}

/// Typed internal outcome of one start attempt (spec 13/SM3): the
/// friendly wrapper matches on this instead of bare `Result` plumbing,
/// then converts `Failed` into the long-standing `Problem` report.
enum StartOutcome {
    Started,
    Failed(anyhow::Error),
}

/// One `start_unit` + wait-for-running attempt, threaded through the
/// [`StartPhase::Start`] → [`StartPhase::Poll`] phases.
fn attempt_start(name: &str, timeout_secs: u64, phase: &mut StartPhase) -> StartOutcome {
    *phase = StartPhase::Start;
    phase.enter(name);
    if let Err(err) = start_unit(name) {
        return StartOutcome::Failed(err);
    }
    *phase = StartPhase::Poll;
    phase.enter(name);
    match wait_for_running(name, timeout_secs) {
        Ok(()) => StartOutcome::Started,
        Err(err) => StartOutcome::Failed(err),
    }
}

/// Start a container with friendly diagnostics on failure.
///
/// Checks for `NeedDaemonReload` and auto-fixes it. If the start fails,
/// queries systemd and journalctl to build a diagnostic card for the user.
pub fn start_unit_friendly(name: &str, timeout_secs: u64) -> Result<()> {
    if !is_available() {
        anyhow::bail!("systemctl not available");
    }
    let mut phase = StartPhase::Reload;

    // Check if daemon-reload is needed first
    phase.enter(name);
    match query_unit_status(name) {
        Ok(status) if status.need_daemon_reload => {
            tracing::info!("systemd needs reload — running daemon-reload...");
            daemon_reload()?;
        }
        Ok(_) => {}
        Err(_) => {
            // Unit might not exist yet — that's fine, we're about to try starting.
        }
    }

    // Clear any previous failure so a unit that landed in `failed` (e.g. from
    // an idle stop or a transient error) can be started again without the
    // user having to run `systemctl --user reset-failed` manually.
    phase = StartPhase::ResetFailed;
    phase.enter(name);
    reset_failed(name)?;

    // Self-heal: if the guest socket file vanished while its unit stayed
    // active, rebind it before starting — otherwise podman fails with
    // `statfs .../podbox/<name>.sock: no such file or directory`.
    phase = StartPhase::HealSocket;
    phase.enter(name);
    if let Err(e) = heal_missing_guest_socket(name) {
        tracing::warn!("failed to heal missing guest socket for '{name}': {e}");
    }

    let mut start_result = attempt_start(name, timeout_secs, &mut phase);

    if matches!(start_result, StartOutcome::Failed(_)) {
        // One retry: a socket that went missing mid-start gets rebound first.
        phase = StartPhase::RetryHeal;
        phase.enter(name);
        if let Ok(true) = heal_missing_guest_socket(name) {
            crate::ui::step("Retrying start after socket rebind...");
            phase = StartPhase::ResetFailed;
            phase.enter(name);
            reset_failed(name)?;
            start_result = attempt_start(name, timeout_secs, &mut phase);
        }
    }

    match start_result {
        StartOutcome::Started => Ok(()),
        StartOutcome::Failed(start_err) => {
            phase = StartPhase::Diagnose;
            phase.enter(name);
            // One failure, one report (spec 12/E6): gather diagnostics and
            // return them as a Problem-carrying error with NO printing here.
            // `main` renders it once, by tier: summary + hint by default,
            // the full diagnostic card (unit state + 10-line journal tail)
            // as debug-only detail. The classifying text pairs the start
            // error with systemd's LoadError and the journal tail; the
            // systemctl child already printed its own line (inherited
            // stdio), so classification leans on the journal/status words.
            let status = query_unit_status(name).unwrap_or_default();
            let journal = journal_tail(name, 10).ok();
            let card = diagnostic_card(name, &status, journal.as_deref());
            let classify_text = format!(
                "{start_err:#}\n{}\n{}",
                status.load_error,
                journal.as_deref().unwrap_or_default()
            );
            let mut problem =
                crate::diagnose::classify(crate::error::Source::Systemd, &classify_text)
                    .unwrap_or_else(|| crate::error::Problem {
                        code: "unit_failed",
                        summary: String::new(),
                        hint: None,
                        source: crate::error::Source::Systemd,
                        detail: None,
                    });
            problem.summary = format!("container '{name}' failed to start");
            if problem.hint.is_none() {
                problem.hint = Some(start_failure_hint(name, &status, journal.as_deref()));
            }
            problem.detail = Some(card);
            Err(problem.into())
        }
    }
}

/// Default-tier hint core for a failed start: the unit's state plus the
/// last meaningful journal line (exit status/signal lives there), pointing
/// at `podbox logs` for the full tail in the detail block.
fn start_failure_hint(name: &str, status: &status::UnitStatus, journal: Option<&str>) -> String {
    let mut hint = format!(
        "run `podbox logs {name}` for recent journal output (unit {name}.service: {}/{})",
        empty_as_unknown(&status.active_state),
        empty_as_unknown(&status.sub_state),
    );
    if let Some(journal) = journal {
        let last = journal
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty());
        if let Some(last) = last {
            use std::fmt::Write as _;
            let _written = write!(hint, "; last journal line: {}", truncate_line(last, 160)); // best effort: writing to an in-memory String cannot fail
        }
    }
    hint
}

fn empty_as_unknown(value: &str) -> &str {
    if value.trim().is_empty() {
        "unknown"
    } else {
        value.trim()
    }
}

/// One line, at most `max` chars (plus a trailing `…` when cut).
fn truncate_line(line: &str, max: usize) -> String {
    let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut cut: String = flat.chars().take(max).collect();
    cut.push('…');
    cut
}

/// Poll until the container reaches Running state or timeout.
fn wait_for_running(name: &str, timeout_secs: u64) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        match query_state(name)? {
            ContainerState::Running => return Ok(()),
            _ if Instant::now() >= deadline => {
                let state = query_state(name)?;
                anyhow::bail!(
                    "container '{name}' did not become ready within {timeout_secs}s (final state: {state:?})",
                );
            }
            _ => {
                std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
            }
        }
    }
}
