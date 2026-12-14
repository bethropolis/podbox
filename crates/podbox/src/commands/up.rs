//! `podbox up` / `podbox down`: the two-verb project workflow.
//!
//! `up` composes the existing lifecycle entry points instead of
//! duplicating them: `build::run` (whose lock-file cache check already
//! skips a fresh image and rebuilds a stale one), the auto-healing
//! `run_start` (build-if-missing, install-if-missing, start), then the
//! interactive shell. Trust is enforced by the dispatch gate
//! (`ConfigNeed::Trusted`) before this code runs; a project box is
//! recorded in the registry as soon as it is brought up.

use anyhow::Result;

use podbox::config::Config;
use podbox::config::project::{ConfigOrigin, record_project};
use podbox::env::HostEnv;
use podbox::xdg::ResolvedXdgDirs;

/// `podbox up [NAME] [--no-enter]`.
pub fn run_up(
    config: &Config,
    env: &HostEnv,
    xdg: &ResolvedXdgDirs,
    name: &str,
    origin: &ConfigOrigin,
    dry_run: bool,
    no_enter: bool,
) -> Result<()> {
    // Build first when stale: `build::run` with `rebuild = false` is the
    // cache-aware entry point (lock-file fingerprint + image digest), so
    // a fresh image is a fast no-op here rather than a forced rebuild.
    podbox::build::run(
        config,
        env,
        xdg,
        dry_run,
        false,
        podbox::cli::OutputFormat::Text,
    )?;
    // `run_start` covers the remaining auto-healing: image missing →
    // build (now present), Quadlet missing → install, then start.
    crate::commands::lifecycle::run_start(
        config,
        env,
        xdg,
        name,
        dry_run,
        crate::commands::DEFAULT_START_TIMEOUT_SECS,
    )?;

    if let Some(project) = origin.project_file() {
        if dry_run {
            podbox::ui::would(&format!(
                "record project '{name}' in the registry ({} bytes)",
                project.path.display().to_string().len()
            ));
        } else {
            record_project(name, &project.root, &project.path)?;
        }
    }

    if no_enter {
        return Ok(());
    }
    let ctx = crate::commands::runtime::RunContext {
        env,
        config,
        xdg,
        name,
        env_overrides: &[],
        dry_run,
    };
    crate::commands::runtime::run_shell_enter(ctx, false)
}

/// `podbox down [NAME] [--rm]`.
///
/// Stopping (and removing) is cleanup, so `down` deliberately runs
/// untrusted: a user must always be able to stop a box whose project
/// file they no longer trust.
pub fn run_down(config: &Config, name: &str, dry_run: bool, rm: bool) -> Result<()> {
    crate::commands::lifecycle::run_stop(config, name, dry_run)?;
    if rm {
        crate::commands::lifecycle::run_remove(config, name, dry_run, false, true, false)?;
        if dry_run {
            podbox::ui::would(&format!("remove project registry entry for '{name}'"));
        }
    }
    Ok(())
}
