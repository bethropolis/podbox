use anyhow::Result;

use podbox::podman::query_state;

pub mod cache;
pub mod clone;
pub mod config;
pub mod context;
pub mod create;
pub mod create_init;
pub mod definition;
pub mod diff;
pub mod dotfiles;
pub mod export;
pub mod history;
pub mod info;
pub mod inspect;
pub mod lifecycle;
pub mod list;
pub mod migrate;
pub mod provision;
pub mod pull;
pub mod recover;
pub mod runner;
pub mod runtime;
pub mod serve;
pub mod stats;
pub mod translate;
pub mod watch;

pub const DEFAULT_START_TIMEOUT_SECS: u64 = 30;

/// Start a container if it isn't already running.
///
/// Delegates the runtime choice to [`runner::Runtime`]: systemd only when the
/// box is Quadlet-managed (a standalone `quadlet = false` container has no
/// `<name>.service`), plain `podman start` plus a wait loop otherwise.
pub fn ensure_running(name: &str, dry_run: bool, timeout_secs: u64) -> Result<()> {
    let mut state = query_state(name)?;
    // A stop killed before podman could finish leaves a handle in `removing`
    // or `dead`. Removing it is safe: only the ephemeral container goes, and
    // the persistent home/config stay untouched. Re-query afterwards so a
    // handle that is still stuck produces the normal actionable error.
    if matches!(
        state,
        podbox::podman::ContainerState::Removing | podbox::podman::ContainerState::Dead
    ) {
        if dry_run {
            println!("podman rm -f --ignore {name}");
            return Ok(());
        }
        println!("Clearing stale Podman container state for '{name}'...");
        podbox::podman::force_remove_container(name)?;
        state = query_state(name)?;
    }
    if state.is_running() {
        return Ok(());
    }
    if !state.can_start() {
        anyhow::bail!(
            "container '{name}' is in state '{}'; wait for the current transition to finish before starting it",
            state.label()
        );
    }
    let runtime = podbox::config::find_by_runtime_name(name)
        .and_then(|path| podbox::config::Config::load(&path).ok())
        .map_or_else(runner::Runtime::for_system, |cfg| {
            runner::Runtime::for_config(&cfg)
        });
    let ctx = crate::ctx::Ctx { dry_run };
    runtime.start_and_wait(&ctx, name, timeout_secs)
}
