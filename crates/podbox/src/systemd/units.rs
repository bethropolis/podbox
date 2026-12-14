//! `systemctl` command helpers: unit start/stop/restart, enable/failed
//! queries, linger, daemon-reload, and guest-socket self-healing.
//!
//! Extracted verbatim from `systemd.rs`.

use std::process::Command;

use anyhow::{Context, Result};

/// Whether systemctl is available on this system.
pub fn is_available() -> bool {
    which::which("systemctl").is_ok()
}

/// Ensure linger is enabled for the current user.
pub fn enable_linger() -> Result<()> {
    let whoami = std::env::var("USER").unwrap_or_default();
    if whoami.is_empty() || which::which("loginctl").is_err() {
        return Ok(());
    }
    let output = crate::process::run_piped(
        "loginctl",
        &crate::process::args(&["enable-linger", whoami.as_str()]),
    )
    .context("failed to spawn loginctl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!("Warning: enable-linger failed: {stderr}");
    } else {
        // Diagnostic, not data: stderr via ui (suppressed by --quiet),
        // never stdout where a caller redirecting output would capture it.
        crate::ui::ok("Linger enabled for user.");
    }
    Ok(())
}

/// Run `systemctl --user daemon-reload`.
pub fn daemon_reload() -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    let output = crate::process::run_piped(
        "systemctl",
        &crate::process::args(&["--user", "daemon-reload"]),
    )
    .context("failed to spawn systemctl daemon-reload")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        // Raw systemctl text belongs in `detail` (debug tier /
        // last-error.log), not in the one-line summary the user reads by
        // default. Classified shapes (e.g. a missing user session) keep
        // their code/hint; anything else is the generic daemon-reload
        // failure with the stderr attached. Exit code unchanged (1).
        let problem = crate::diagnose::classify(crate::error::Source::Systemd, &stderr)
            .map(|mut problem| {
                problem.summary = "systemd daemon-reload failed".into();
                problem
            })
            .unwrap_or_else(|| crate::error::Problem {
                code: "error",
                summary: "systemd daemon-reload failed".into(),
                hint: None,
                source: crate::error::Source::Systemd,
                detail: Some(stderr),
            });
        return Err(problem.into());
    }
    Ok(())
}

/// Run a best-effort `systemctl` command with stderr captured, warning
/// (never failing) when it exits non-zero for a reason other than units
/// that simply are not loaded. The command's own output stays discarded:
/// these are housekeeping calls whose failure must not fail the caller's
/// operation, but a real refusal (bad unit name, no user session) was
/// previously invisible and is now logged. "Not loaded" lines remain
/// ignored exactly as before this captured stderr: most containers
/// legitimately lack some optional units, so resetting or stopping those
/// is expected noise, not a warning.
fn best_effort_status(mut cmd: Command, units: &[String]) {
    let units_label = units.join(", ");
    let output = match cmd.spawn() {
        Ok(child) => match child.wait_with_output() {
            Ok(output) => output,
            Err(e) => {
                tracing::warn!("systemctl for {units_label} did not complete: {e}");
                return;
            }
        },
        Err(e) => {
            tracing::warn!("failed to spawn systemctl for {units_label}: {e}");
            return;
        }
    };
    if output.status.success() {
        return;
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let unexpected: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains("not loaded"))
        .collect();
    if !unexpected.is_empty() {
        tracing::warn!(
            "systemctl for {units_label} exited {}: {}",
            output.status,
            unexpected.join("; ")
        );
    }
}

/// Run `systemctl --user reset-failed` for a container's units.
#[expect(
    clippy::disallowed_methods,
    reason = "best_effort_status consumes a pre-built Command (stdout null, stderr piped for refusal warnings)"
)]
pub fn reset_failed(name: &str) -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    let unit_names = [
        format!("{name}.service"),
        format!("{name}.socket"),
        format!("{name}-host.service"),
        format!("{name}-proxy.service"),
        format!("{name}-compositor.service"),
        format!("{name}-x11.service"),
    ];
    // One invocation for all units: `systemctl reset-failed` accepts many
    // units at once. The exit status is still not propagated (best
    // effort, as the per-unit calls were), but stderr is captured so an
    // unexpected failure is warned about instead of vanishing;
    // per-unit "not loaded" lines stay ignored.
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "reset-failed"])
        .args(&unit_names)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    best_effort_status(cmd, &unit_names);
    Ok(())
}

/// Start and enable a socket unit.
pub fn enable_now_socket(name: &str) -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    let status = crate::process::spawn_interactive(
        "systemctl",
        &crate::process::args(&["--user", "enable", "--now", &format!("{name}.socket")]),
    )
    .context("failed to spawn systemctl enable --now")?;
    if !status.success() {
        anyhow::bail!("systemctl --user enable --now {name}.socket failed");
    }
    Ok(())
}

/// Stop socket and host service units.
#[expect(
    clippy::disallowed_methods,
    reason = "best_effort_status consumes a pre-built Command (stderr piped for refusal warnings)"
)]
pub fn stop_socket_and_host(name: &str) -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    // One invocation for both units, like `reset_failed`: the exit status
    // stays unpropagated and stdout inherited, exactly as before, but
    // stderr is captured so a real refusal is warned about instead of
    // only surfacing later as a unit that refused to stop.
    let unit_names = [format!("{name}.socket"), format!("{name}-host.service")];
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "stop"])
        .args(&unit_names)
        .stderr(std::process::Stdio::piped());
    best_effort_status(cmd, &unit_names);
    Ok(())
}

/// Stop the Wayland compositor proxy service if it exists.
pub fn stop_compositor(name: &str) -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    drop(crate::process::spawn_interactive(
        "systemctl",
        &crate::process::args(&["--user", "stop", &format!("{name}-compositor.service")]),
    )); // best effort: stopping an optional unit that may not be loaded
    Ok(())
}

/// Stop the optional X11 bridge service if it exists.
#[expect(
    clippy::disallowed_methods,
    reason = "stdout/stderr are nulled; spawn_interactive inherits stdio, so this stop needs a raw Command"
)]
pub fn stop_x11(name: &str) -> Result<()> {
    if !is_available() {
        return Ok(());
    }
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "stop", &format!("{name}-x11.service")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    drop(cmd.status()); // best effort: stopping an optional unit that may not be loaded
    Ok(())
}

/// Path of the guest-facing socket for a container (`%t/podbox/<name>.sock`).
pub(crate) fn guest_socket_path(name: &str) -> std::path::PathBuf {
    crate::protocol::sysutil::xdg_runtime_dir()
        .join("podbox")
        .join(format!("{name}.sock"))
}

/// Restart the container's socket unit so systemd rebinds a fresh socket file.
///
/// The `.socket` unit can outlive its filesystem entry: an external unlink or
/// a RuntimeDirectory recreation leaves the unit "active (listening)" on an
/// orphaned fd while the path is gone. A container bind-mounting that path
/// then fails at create time with `statfs ...: no such file or directory`.
fn rebind_guest_socket(name: &str) -> Result<()> {
    let status = crate::process::spawn_interactive(
        "systemctl",
        &crate::process::args(&["--user", "restart", &format!("{name}.socket")]),
    )
    .context("failed to spawn systemctl restart")?;
    if !status.success() {
        anyhow::bail!("systemctl --user restart {name}.socket failed");
    }
    Ok(())
}

/// Rebind the guest socket if its filesystem entry went missing.
///
/// Returns `true` when a heal was performed (socket was missing and the
/// restart succeeded).
pub(crate) fn heal_missing_guest_socket(name: &str) -> Result<bool> {
    if guest_socket_path(name).exists() {
        return Ok(false);
    }
    eprintln!(
        "Warning: {} is missing but {}.socket is active — restarting the socket unit to rebind it.",
        guest_socket_path(name).display(),
        name
    );
    rebind_guest_socket(name)?;
    Ok(true)
}

/// Run `systemctl --user <verb> <name>.service` and fail on a non-zero exit.
///
/// Used by the lifecycle helpers below, so callers see a failed stop or restart
/// as an error instead of a silent success.
fn unit_action(verb: &str, name: &str) -> Result<()> {
    let unit = format!("{name}.service");
    let status = crate::process::spawn_interactive(
        "systemctl",
        &crate::process::args(&["--user", verb, unit.as_str()]),
    )
    .with_context(|| format!("failed to spawn systemctl {verb}"))?;
    if !status.success() {
        anyhow::bail!("systemctl --user {verb} {unit} failed ({status})");
    }
    Ok(())
}

/// Start a service unit via `systemctl --user start`.
pub fn start_unit(name: &str) -> Result<()> {
    unit_action("start", name)
}

/// Stop a service unit via `systemctl --user stop`.
pub fn stop_unit(name: &str) -> Result<()> {
    unit_action("stop", name)
}

/// Restart a service unit via `systemctl --user restart`.
pub fn restart_unit(name: &str) -> Result<()> {
    unit_action("restart", name)
}

/// Check whether a unit is enabled in systemd.
pub fn is_unit_enabled(name: &str) -> bool {
    if !is_available() {
        return false;
    }
    crate::process::spawn_interactive(
        "systemctl",
        &crate::process::args(&[
            "--user",
            "--quiet",
            "is-enabled",
            &format!("{name}.service"),
        ]),
    )
    .map(|s| s.success())
    .unwrap_or(false)
}

/// Check whether a unit is in the failed state.
pub fn is_unit_failed(name: &str) -> bool {
    if !is_available() {
        return false;
    }
    crate::process::run_piped(
        "systemctl",
        &crate::process::args(&["--user", "is-failed", &format!("{name}.service")]),
    )
    .ok()
    .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "failed")
    .unwrap_or(false)
}
