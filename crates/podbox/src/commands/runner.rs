//! Which layer of the host starts and stops a container.
//!
//! Quadlet containers are systemd user units: lifecycle verbs go through
//! `systemctl --user` so systemd tracks the transitions. Standalone
//! containers are driven with plain `podman`. That decision — "systemctl
//! if Quadlet is enabled and systemd is available, else podman" — used to
//! sit next to every verb with slightly different dry-run text and unit
//! naming at each site; [`Runtime`] owns it once.

use anyhow::Result;

use podbox::config::Config;
use podbox::process;
use podbox::systemd;

use crate::ctx::Ctx;

/// Check whether a container is managed by systemd (Quadlet).
pub(crate) fn is_systemd_managed(name: &str) -> bool {
    systemd::is_unit_enabled(name)
}

/// The layer that actually performs a start/stop/restart.
pub enum Runtime {
    /// The box is Quadlet-managed and systemctl exists: verbs run against
    /// `<name>.service` in the user session.
    Systemd,
    /// Standalone box: verbs call `podman` directly.
    Podman,
}

/// Which layer performs lifecycle verbs, decided purely from facts
/// (spec 13/SM2; 05/06's supervisor/backends split is held, so this is
/// deliberately just the podman/systemd choice, not a trait).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeKind {
    /// Verbs go through `systemctl --user` against `<name>.service`.
    Systemd,
    /// Verbs call `podman` directly.
    PlainPodman,
}

/// The one supervisor-choice rule behind the three [`Runtime`]
/// constructors, as a pure function of the facts each consults:
///
/// - With a config: systemd when the box enables Quadlet *and* systemctl
///   exists (`installed` is not consulted).
/// - Without one: systemd when systemctl exists (`for_system`) or when
///   Quadlet files are installed (`for_installed`); plain podman when
///   neither holds.
///
/// The constructors keep their exact legacy behaviour by passing
/// `false` for the fact their rule never consulted (see each
/// constructor), so this table is the whole decision in one place.
pub(crate) fn resolve_runtime_kind(
    cfg: Option<&Config>,
    installed: bool,
    systemd_available: bool,
) -> RuntimeKind {
    let use_systemd = match cfg {
        Some(cfg) => cfg.lifecycle.quadlet && systemd_available,
        None => systemd_available || installed,
    };
    if use_systemd {
        RuntimeKind::Systemd
    } else {
        RuntimeKind::PlainPodman
    }
}

impl RuntimeKind {
    fn into_runtime(self) -> Runtime {
        match self {
            Self::Systemd => Runtime::Systemd,
            Self::PlainPodman => Runtime::Podman,
        }
    }
}

impl Runtime {
    /// Decide for a loaded config: through systemd when Quadlet is enabled
    /// for the box and systemctl exists, plain podman otherwise.
    pub fn for_config(cfg: &Config) -> Self {
        // `installed` is never consulted on the with-config rung.
        resolve_runtime_kind(Some(cfg), false, systemd::is_available()).into_runtime()
    }

    /// Decide without a Quadlet config in play (`create` just staged the
    /// unit; whether systemd owns it depends only on systemctl being there).
    pub fn for_system() -> Self {
        // `installed` is never consulted here (legacy rule: availability
        // alone), so it is passed as `false`.
        resolve_runtime_kind(None, false, systemd::is_available()).into_runtime()
    }

    /// Decide for a container whose config is gone: by what is installed.
    pub fn for_installed(name: &str) -> Self {
        // Availability is never consulted here (legacy rule: installed
        // files alone), so it is passed as `false`.
        resolve_runtime_kind(None, podbox::quadlet_install::is_installed(name), false)
            .into_runtime()
    }

    /// Start the container of a freshly installed unit (the `create`
    /// finish-up; podbox just installed the unit, no wait loop needed).
    /// Like [`start_and_wait`](Self::start_and_wait), the legacy dry-run
    /// line is `podman start` even on the systemd side; under `--dry-run`
    /// `create` prints its own staged-flow lines and returns earlier.
    pub fn start(&self, ctx: &Ctx, cfg: &Config) -> Result<()> {
        if ctx.dry_run {
            println!("podman start {}", cfg.runtime_name());
            return Ok(());
        }
        match self {
            Self::Systemd => systemd::start_unit(cfg.runtime_name().as_str()),
            Self::Podman => Self::podman_verb("start", cfg.runtime_name().as_str()),
        }
    }

    /// Start a stopping/missing container and wait until it reports running.
    ///
    /// Systemd gets the friendly variant: its failure diagnostics name the
    /// journal, podman's come from the caller's own wait loop below.
    /// The legacy dry-run line stays `podman start` — the callers that can
    /// reach it with `ctx.dry_run` already print more context.
    pub fn start_and_wait(&self, ctx: &Ctx, name: &str, timeout_secs: u64) -> Result<()> {
        if ctx.dry_run {
            println!("podman start {name}");
            return Ok(());
        }
        match self {
            Self::Systemd => systemd::start_unit_friendly(name, timeout_secs),
            Self::Podman => {
                Self::podman_verb("start", name)?;
                wait_for_running(name, timeout_secs)
            }
        }
    }

    /// Stop the container (`podbox stop`).
    ///
    /// Uses `systemctl --user stop` when systemd manages the box so systemd
    /// tracks the transition (a plain podman stop would leave systemd
    /// reporting a stale state), `podman stop` otherwise.
    pub fn stop(&self, ctx: &Ctx, cfg: &Config) -> Result<()> {
        self.stop_named(ctx, cfg.runtime_name().as_str())
    }

    /// The body of [`stop`](Self::stop) for a box known only by name (its
    /// config failed to load, `stop --all` falls back).
    pub fn stop_named(&self, ctx: &Ctx, name: &str) -> Result<()> {
        if ctx.dry_run {
            println!("{}", self.describe("stop", name));
            return Ok(());
        }
        match self {
            Self::Systemd => systemd::stop_unit(name),
            Self::Podman => Self::podman_verb("stop", name),
        }
    }

    /// Restart the container (`podbox restart`, and the restart step of
    /// `update`).
    pub fn restart(&self, ctx: &Ctx, cfg: &Config) -> Result<()> {
        let name = cfg.runtime_name();
        let name = name.as_str();
        if ctx.dry_run {
            println!("{}", self.describe_restart(name));
            return Ok(());
        }
        match self {
            Self::Systemd => {
                // reset-failed first so a previously failed unit actually
                // restarts instead of systemd refusing to start it again.
                systemd::reset_failed(name)?;
                systemd::restart_unit(name)
            }
            Self::Podman => Self::podman_verb("restart", name),
        }
    }

    /// The dry-run line for [`describe`-style verbs](Self::describe):
    /// `systemctl --user <action> <name>` or `podman <action> <name>`.
    pub fn describe(&self, action: &str, name: &str) -> String {
        match self {
            Self::Systemd => format!("systemctl --user {action} {name}"),
            Self::Podman => format!("podman {action} {name}"),
        }
    }

    fn describe_restart(&self, name: &str) -> String {
        // systemd restarts the unit, podman the container, so only one side
        // carries the `.service` suffix.
        match self {
            Self::Systemd => format!("systemctl --user restart {name}.service"),
            Self::Podman => format!("podman restart {name}"),
        }
    }

    /// Run a checked mutating `podman <verb> <name>`.
    fn podman_verb(verb: &str, name: &str) -> Result<()> {
        let args = process::args(&[verb, name]);
        process::spawn_interactive_checked("podman", &args)
    }
}

/// Poll until the container reaches `Running` state or the timeout expires.
fn wait_for_running(name: &str, timeout_secs: u64) -> Result<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        match podbox::podman::query_state(name)? {
            podbox::podman::ContainerState::Running => return Ok(()),
            _ if Instant::now() >= deadline => {
                let state = podbox::podman::query_state(name)?;
                anyhow::bail!(
                    "Container '{name}' did not become ready within {timeout_secs}s \
                     (final state: {state:?})",
                );
            }
            _ => {
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_config_never_selects_systemd() {
        let cfg = podbox::config::Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [lifecycle]\nquadlet = false\n",
        )
        .unwrap();
        assert!(matches!(Runtime::for_config(&cfg), Runtime::Podman));
    }

    fn config_with_quadlet(quadlet: bool) -> podbox::config::Config {
        podbox::config::Config::parse(&format!(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [lifecycle]\nquadlet = {quadlet}\n"
        ))
        .expect("test config parses")
    }

    /// SM2 table: every (config × installed × available) combination the
    /// three legacy constructors could distinguish, pinned against the
    /// rules they had before delegating to `resolve_runtime_kind`.
    #[test]
    fn resolve_runtime_kind_table_covers_all_three_constructors() {
        let quadlet_on = config_with_quadlet(true);
        let quadlet_off = config_with_quadlet(false);
        let cases: Vec<(Option<&Config>, bool, bool, RuntimeKind)> = vec![
            // for_config rung: quadlet && available; installed ignored.
            (Some(&quadlet_on), false, true, RuntimeKind::Systemd),
            (Some(&quadlet_on), false, false, RuntimeKind::PlainPodman),
            (Some(&quadlet_on), true, false, RuntimeKind::PlainPodman),
            (Some(&quadlet_off), true, true, RuntimeKind::PlainPodman),
            (Some(&quadlet_off), false, false, RuntimeKind::PlainPodman),
            // No-config rung: available (`for_system`) or installed
            // (`for_installed`) each alone select systemd.
            (None, false, true, RuntimeKind::Systemd),
            (None, true, false, RuntimeKind::Systemd),
            (None, true, true, RuntimeKind::Systemd),
            (None, false, false, RuntimeKind::PlainPodman),
        ];
        for (cfg, installed, available, want) in cases {
            assert_eq!(
                resolve_runtime_kind(cfg, installed, available),
                want,
                "cfg={:?} installed={installed} available={available}",
                cfg.map(|c| c.lifecycle.quadlet)
            );
        }
    }

    #[test]
    fn runtime_kind_maps_onto_legacy_variants() {
        assert!(matches!(
            RuntimeKind::Systemd.into_runtime(),
            Runtime::Systemd
        ));
        assert!(matches!(
            RuntimeKind::PlainPodman.into_runtime(),
            Runtime::Podman
        ));
    }
}
