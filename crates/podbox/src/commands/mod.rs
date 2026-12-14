use anyhow::Result;

use podbox::podman::query_state;

pub mod cache;
pub mod clone;
pub mod config;
pub mod context;
pub mod create;
pub mod create_init;
pub mod debug;
pub mod definition;
pub mod diff;
pub mod dotfiles;
pub mod events;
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
pub mod trust;
pub mod up;
pub mod watch;

pub const DEFAULT_START_TIMEOUT_SECS: u64 = 30;

/// Start a container if it isn't already running.
///
/// Delegates the runtime choice to [`runner::Runtime`]: systemd only when the
/// box is Quadlet-managed (a standalone `quadlet = false` container has no
/// `<name>.service`), plain `podman start` plus a wait loop otherwise.
///
/// `ctx_cfg` is the config dispatch already loaded, when the caller has one:
/// passing it avoids re-discovering and re-parsing every definition just to
/// read `lifecycle.quadlet`. Callers without a config pass `None` and keep
/// the by-name lookup. That lookup propagates a load failure (a syntax or
/// read error must not silently pick systemd via `Runtime::for_system`, or a
/// `quadlet = false` box could be started through units it does not have);
/// the `for_system` fallback applies only when no config file exists at all.
pub fn ensure_running(
    ctx_cfg: Option<&podbox::config::Config>,
    name: &str,
    timeout_secs: u64,
) -> Result<()> {
    let mut state = query_state(name)?;
    // A stop killed before podman could finish leaves a handle in `removing`
    // or `dead`. Removing it is safe: only the ephemeral container goes, and
    // the persistent home/config stay untouched. Re-query afterwards so a
    // handle that is still stuck produces the normal actionable error.
    if matches!(
        state,
        podbox::podman::ContainerState::Removing | podbox::podman::ContainerState::Dead
    ) {
        // Diagnostic, not data: stderr via ui::step, never stdout.
        podbox::ui::step(&format!(
            "Clearing stale Podman container state for '{name}'..."
        ));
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
    let runtime = match ctx_cfg {
        Some(cfg) => runner::Runtime::for_config(cfg),
        None => match podbox::config::find_by_runtime_name(name) {
            None => runner::Runtime::for_system(),
            Some(path) => match podbox::config::Config::load(&path) {
                Ok(cfg) => runner::Runtime::for_config(&cfg),
                Err(err) if config_is_absent(&err) => runner::Runtime::for_system(),
                Err(err) => return Err(err),
            },
        },
    };
    // Every caller handles `--dry-run` before calling, so this is never a
    // dry run; the literal keeps `start_and_wait` on its real-start path.
    let ctx = crate::ctx::Ctx {
        dry_run: false,
        project_origin: false,
    };
    runtime.start_and_wait(&ctx, name, timeout_secs)
}

/// Whether a [`podbox::config::Config::load`] failure means the definition
/// file simply is not there, as opposed to unreadable or unparseable: only
/// the former may fall back to [`runner::Runtime::for_system`].
fn config_is_absent(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<podbox::error::PodboxError>()
            .is_some_and(|e| matches!(e, podbox::error::PodboxError::DefinitionNotFound { .. }))
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    })
}
