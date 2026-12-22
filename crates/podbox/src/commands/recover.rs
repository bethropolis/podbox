//! Guided, idempotent repair for a container that won't start.
//!
//! `podbox recover` walks four safe steps (systemd reload, Quadlet
//! reinstall, image rebuild if missing, restart), confirming each on a TTY
//! unless `--yes`. It never deletes container data — `remove --all` remains
//! the only destructive path.

use anyhow::Result;

use crate::config::Config;
use crate::env::HostEnv;
use crate::xdg::ResolvedXdgDirs;

use crate::ui;

#[derive(Clone, Copy)]
pub struct RecoverOpts {
    pub yes: bool,
    pub dry_run: bool,
}

/// A step is skipped, not fatal, when it cannot be confirmed: scripts
/// without `--yes` keep going with the steps they can run safely, and a
/// declined prompt does the same (recover never deletes anything).
fn confirmed(opts: &RecoverOpts, step: &str) -> bool {
    if opts.dry_run {
        return true;
    }
    let ctx = ui::Ctx::new(opts.yes, false, opts.dry_run);
    match ui::confirm(&ctx, &format!("Step: {step}"), true) {
        Ok(()) => true,
        Err(crate::error::PodboxError::ConfirmationRequired) => {
            eprintln!("Skipping '{step}' (non-interactive; use --yes to allow).");
            false
        }
        Err(_) => false,
    }
}

/// Walk the recovery plan. Every step is safe to re-run.
pub fn run_recover(
    config: &Config,
    env: &HostEnv,
    xdg: &ResolvedXdgDirs,
    name: &str,
    opts: RecoverOpts,
) -> Result<()> {
    let dry = opts.dry_run;
    println!("Recovery plan for '{name}':");
    println!("  1. systemctl --user daemon-reload + reset-failed");
    println!("  2. reinstall Quadlet files (podbox enable)");
    println!("  3. rebuild image if missing or corrupt");
    println!("  4. clear any stale Podman handle, then stop and start the container");
    if dry {
        return Ok(());
    }
    println!();
    // Nothing here deletes home or config; that stays with `remove`.
    let _ = name; // best effort: the name is only carried by the printed plan steps above

    // 1 — systemd bookkeeping.
    if confirmed(&opts, "Reload systemd and reset failed units?") {
        ui::step("Reloading systemd user manager...");
        crate::systemd::daemon_reload()?;
        crate::systemd::reset_failed(name)?;
        ui::ok("Systemd state reset");
    }

    // 2 — reinstall Quadlet so stale/partial unit files are regenerated.
    if confirmed(&opts, "Reinstall Quadlet systemd files?") {
        ui::step("Installing Quadlet files...");
        crate::quadlet_install::install(config, env, xdg, false)?;
        ui::ok("Quadlet files installed");
    }

    // 3 — rebuild only when the image is actually absent.
    let tag = config.local_image_tag();
    let image_ok = crate::podman::image_exists(&tag).unwrap_or(false);
    if !image_ok && confirmed(&opts, "Image is missing - build it now?") {
        crate::build::run(
            config,
            env,
            xdg,
            false,
            false,
            crate::cli::OutputFormat::Text,
        )?;
    } else if image_ok {
        ui::ok(&format!("Image {tag} present"));
    }

    // 4 — clear a stuck `removing`/`dead` handle, then fresh start.
    if confirmed(&opts, "Clear stale Podman state and restart the container?") {
        if matches!(
            crate::podman::query_state(name),
            Ok(crate::podman::ContainerState::Removing | crate::podman::ContainerState::Dead)
        ) {
            ui::step("Clearing stale Podman container state...");
            crate::podman::force_remove_container(name)?;
            ui::ok("Stale container handle removed");
        }
        ui::step("Stopping...");
        // Best-effort: the start below is the step that must succeed, and
        // its error names the unit if the stop left it running — but say
        // so here too, since recovery is exactly when the user is watching.
        if let Err(e) = crate::systemd::stop_unit(name) {
            eprintln!("Warning: failed to stop '{name}' before restart: {e:#}");
        }
        ui::step("Starting...");
        crate::systemd::start_unit(name)?;
        ui::ok(&format!("Container '{name}' started"));
    }

    ui::ok("Recovery complete. If problems persist: podbox doctor / podbox logs");
    drop(crate::history::record(name, "recover", "")); // best effort: history is telemetry; a failed write must not fail the operation it records
    Ok(())
}
