//! Container removal and stale runtime cleanup.

use anyhow::{Context, Result};

use crate::config::Config;
use crate::systemd;

/// Remove a container and optionally its home directory.
pub fn run_remove(
    config: &Config,
    name: &str,
    dry_run: bool,
    home: bool,
    force: bool,
    remove_config: bool,
) -> Result<()> {
    if dry_run {
        println!("podman stop {name}");
        println!("podman rm -f {name}");
        if config.lifecycle.quadlet {
            println!("quadlet_install::uninstall({name})");
            println!("systemctl --user reset-failed {name}.service");
        }
        if remove_config {
            let p = crate::config::find_config_path(name)
                .unwrap_or_else(|| crate::config::profiles_dir().join(format!("{name}.toml")));
            println!("rm {}", p.display());
        }
        if home {
            println!("rm -rf {}", config.container.home.display());
        }
        crate::ui::would(&format!("remove project registry entry for '{name}'"));
        return Ok(());
    }

    if !force {
        let ctx = crate::ui::Ctx::new(false, force, dry_run);
        if let Err(e) = crate::ui::confirm(&ctx, &format!("Remove container '{name}'?"), false) {
            return Err(e.into());
        }
    }

    // 1. Stop and remove the podman container (best-effort)
    // `--ignore`: a container that was never created (or already gone) is
    // not a failure here — removal proceeds to rm, which is also --ignore.
    if let Err(e) =
        crate::process::run_checked("podman", &crate::process::args(&["stop", "--ignore", name]))
    {
        eprintln!("Warning: failed to stop container '{name}': {e}");
    }
    // `--ignore`: a container that was never created is not an error here.
    if let Err(e) = crate::process::run_checked(
        "podman",
        &crate::process::args(&["rm", "-f", "--ignore", name]),
    ) {
        eprintln!("Warning: failed to remove container '{name}': {e}");
    }

    // 2. Clean up Quadlet files and systemd units
    if config.lifecycle.quadlet {
        if let Err(e) = systemd::stop_unit(name) {
            eprintln!("Warning: failed to stop systemd unit '{name}': {e}");
        }
        if let Err(e) = crate::quadlet_install::uninstall(name) {
            eprintln!("Warning: failed to uninstall Quadlet files for '{name}': {e}");
        }
        if let Err(e) = systemd::reset_failed(name) {
            eprintln!("Warning: failed to reset failed state for '{name}': {e}");
        }
    }

    // 3. Optionally delete the TOML definition
    if remove_config {
        if let Some(config_path) = crate::config::find_config_path(name) {
            std::fs::remove_file(&config_path)?;
            println!("Config '{}' removed.", config_path.display());
        }
    }

    println!("Container '{name}' removed.");
    // Project boxes forget their registry entry with the container; a
    // stale record would resurface as an orphaned list row forever.
    if let Err(e) = crate::config::project::remove_project(name) {
        eprintln!("Warning: failed to remove project registry entry for '{name}': {e}");
    }
    drop(crate::history::record(name, "remove", "container removed")); // best effort: history is telemetry; a failed write must not fail the operation it records

    // 4. Optionally remove the home directory
    if home {
        let home = &config.container.home;
        if home.exists() {
            if !force {
                let ctx = crate::ui::Ctx::new(false, force, dry_run);
                if crate::ui::confirm(
                    &ctx,
                    &format!("Remove home directory '{}'?", home.display()),
                    false,
                )
                .is_err()
                {
                    println!("Home directory kept.");
                    return Ok(());
                }
            }
            let mut argv = crate::process::args(&["unshare", "rm", "-rf"]);
            argv.push(home.as_os_str().to_owned());
            let status = crate::process::spawn_interactive("podman", &argv)
                .context("failed to run podman unshare")?;
            if !status.success() {
                anyhow::bail!(
                    "Failed to delete home directory '{}' via podman unshare (sub-UID files need rootless namespace)",
                    home.display()
                );
            }
            println!("Home directory '{}' removed.", home.display());
        }
    }

    Ok(())
}

/// Find orphaned Quadlet files that have no matching TOML config.
///
/// A container is stale only when its `.container` Quadlet file exists on
/// disk but the corresponding `~/.config/podbox/profiles/<name>.toml` has
/// been deleted. Stopped or failed containers with a config are never stale.
fn find_stale_containers() -> Vec<String> {
    let mut stale = Vec::new();

    for name in crate::quadlet_install::list_installed_names() {
        if crate::config::find_by_runtime_name(&name).is_none() {
            stale.push(name);
        }
    }

    stale
}

/// Remove orphaned Quadlet files (those whose TOML config has been deleted).
///
/// Only containers with no matching TOML config are considered stale.
/// Stopped or failed containers with an existing config are never touched.
pub fn run_remove_stale(dry_run: bool, force: bool) -> Result<()> {
    let stale = find_stale_containers();
    if stale.is_empty() {
        println!("No stale containers found.");
        return Ok(());
    }

    println!("Orphaned Quadlet runtimes found:");
    for name in &stale {
        println!("  {name}  (no config TOML)");
    }

    if !force {
        let ctx = crate::ui::Ctx::new(false, force, dry_run);
        if let Err(e) = crate::ui::confirm(&ctx, "Remove these?", false) {
            return Err(e.into());
        }
    }

    for name in &stale {
        if dry_run {
            println!("Would remove: {name}");
            continue;
        }

        if let Err(e) = crate::quadlet_install::uninstall(name) {
            eprintln!("Warning: failed to uninstall '{name}': {e}");
        }

        // `--ignore`: the stale runtime may have no container left to remove.
        if let Err(e) = crate::process::run_checked(
            "podman",
            &crate::process::args(&["rm", "-f", "--ignore", name]),
        ) {
            eprintln!("Warning: failed to remove container '{name}': {e}");
        }

        if let Err(e) = systemd::reset_failed(name) {
            eprintln!("Warning: failed to reset failed state for '{name}': {e}");
        }
        // A stale registry entry would resurrect a ghost box in `list`;
        // warn like the sibling cleanup steps above instead of hiding it.
        if let Err(e) = crate::config::project::remove_project(name) {
            eprintln!("Warning: failed to remove project registry entry for '{name}': {e}");
        }

        println!("✓ Stale runtime files for '{name}' removed");
    }

    Ok(())
}
