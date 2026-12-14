use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::PodboxError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodmanVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl PodmanVersion {
    pub fn at_least(&self, major: u32, minor: u32) -> bool {
        (self.major, self.minor) >= (major, minor)
    }
}

static PODMAN_VERSION: Mutex<Option<PodmanVersion>> = Mutex::new(None);

fn parse_version_string(s: &str) -> PodmanVersion {
    let s = s.trim();
    // Strip anything after a space (e.g. "5.3.0 (ok)" -> "5.3.0")
    let s = s.split_whitespace().next().unwrap_or(s);
    // Strip Debian-style epoch prefix (e.g. "100:5.3.0" -> "5.3.0")
    let s = s.rsplit_once(':').map(|(_, after)| after).unwrap_or(s);
    let mut parts = s.splitn(3, '.');
    PodmanVersion {
        major: parts.next().and_then(|p| p.parse().ok()).unwrap_or(0),
        minor: parts.next().and_then(|p| p.parse().ok()).unwrap_or(0),
        patch: parts.next().and_then(|p| p.parse().ok()).unwrap_or(0),
    }
}

pub fn podman_version() -> anyhow::Result<PodmanVersion> {
    let mut cache = PODMAN_VERSION.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref ver) = *cache {
        return Ok(ver.clone());
    }

    // Prefer structured output from `podman version -f` (more reliable
    // across distro packaging, e.g. Debian epoch suffixes).
    let structured = crate::process::run_piped(
        "podman",
        &crate::process::args(&["version", "-f", "{{.Client.Version}}"]),
    )
    .ok()
    .filter(|o| o.status.success());
    let version_str = match structured {
        Some(ref output) => String::from_utf8_lossy(&output.stdout).trim().to_string(),
        None => {
            // Fallback: parse `podman --version` (e.g. "podman version 5.3.0")
            let output =
                crate::process::run_piped("podman", &crate::process::args(&["--version"]))?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            stdout.split_whitespace().last().unwrap_or("").to_string()
        }
    };
    let ver = parse_version_string(&version_str);
    *cache = Some(ver.clone());
    Ok(ver)
}

#[cfg(test)]
#[expect(
    dead_code,
    reason = "test-only stub for unit tests that need a fixed podman version"
)]
pub(crate) fn set_test_version(ver: PodmanVersion) {
    let mut cache = PODMAN_VERSION.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some(ver);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_version() {
        let v = parse_version_string("5.3.0");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 3,
                patch: 0
            }
        );
    }

    #[test]
    fn parses_version_with_epoch() {
        let v = parse_version_string("100:5.3.0");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 3,
                patch: 0
            }
        );
    }

    #[test]
    fn parses_version_with_parenthetical() {
        let v = parse_version_string("5.3.0 (ok)");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 3,
                patch: 0
            }
        );
    }

    #[test]
    fn parses_version_with_leading_trailing_whitespace() {
        let v = parse_version_string("  5.3.0  ");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 3,
                patch: 0
            }
        );
    }

    #[test]
    fn handles_single_component() {
        let v = parse_version_string("5");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 0,
                patch: 0
            }
        );
    }

    #[test]
    fn handles_two_components() {
        let v = parse_version_string("5.3");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 3,
                patch: 0
            }
        );
    }

    #[test]
    fn handles_empty_string() {
        let v = parse_version_string("");
        assert_eq!(
            v,
            PodmanVersion {
                major: 0,
                minor: 0,
                patch: 0
            }
        );
    }

    #[test]
    fn handles_non_numeric() {
        let v = parse_version_string("abc");
        assert_eq!(
            v,
            PodmanVersion {
                major: 0,
                minor: 0,
                patch: 0
            }
        );
    }

    #[test]
    fn handles_partial_numeric() {
        let v = parse_version_string("5.abc.0");
        assert_eq!(
            v,
            PodmanVersion {
                major: 5,
                minor: 0,
                patch: 0
            }
        );
    }

    #[test]
    fn version_at_least_works() {
        let v = PodmanVersion {
            major: 5,
            minor: 6,
            patch: 0,
        };
        assert!(v.at_least(5, 6));
        assert!(v.at_least(4, 0));
        assert!(v.at_least(5, 5));
        assert!(!v.at_least(5, 7));
        assert!(!v.at_least(6, 0));
    }

    #[test]
    fn podman_states_preserve_transient_runtime_states() {
        assert_eq!(
            ContainerState::from_podman_status("created"),
            ContainerState::Created
        );
        assert_eq!(
            ContainerState::from_podman_status("running"),
            ContainerState::Running
        );
        assert_eq!(
            ContainerState::from_podman_status("paused"),
            ContainerState::Paused
        );
        assert_eq!(
            ContainerState::from_podman_status("restarting"),
            ContainerState::Starting
        );
        assert_eq!(
            ContainerState::from_podman_status("stopping"),
            ContainerState::Stopping
        );
        assert_eq!(
            ContainerState::from_podman_status("exited"),
            ContainerState::Stopped
        );
        assert_eq!(
            ContainerState::from_podman_status("removing"),
            ContainerState::Removing
        );
        assert_eq!(
            ContainerState::from_podman_status("dead"),
            ContainerState::Dead
        );
        assert_eq!(
            ContainerState::from_podman_status("new-state"),
            ContainerState::Unknown
        );
    }

    #[test]
    fn ps_state_from_str_covers_podman_and_docker_vocabularies() {
        assert_eq!(ps_state_from_str("running"), ContainerState::Running);
        assert_eq!(ps_state_from_str("Exited"), ContainerState::Stopped);
        assert_eq!(ps_state_from_str("Up 2 hours"), ContainerState::Running);
        assert_eq!(
            ps_state_from_str("Exited (1) 3 days ago"),
            ContainerState::Stopped
        );
        assert_eq!(
            ps_state_from_str("Removal in progress"),
            ContainerState::Unknown
        );
        assert_eq!(ps_state_from_str(""), ContainerState::Unknown);
    }

    #[test]
    fn parse_ps_output_reads_arrays_and_ndjson_by_name() {
        let by_name = parse_ps_output(
            r#"[{"Names":["dev"],"State":"running"},{"Names":["/old"],"State":"exited"}]"#,
        )
        .expect("array form must parse");
        assert_eq!(by_name.get("dev"), Some(&ContainerState::Running));
        assert_eq!(by_name.get("old"), Some(&ContainerState::Stopped));

        let by_name = parse_ps_output("{\"Name\":\"dev\",\"Status\":\"Up 2 hours\"}\n")
            .expect("ndjson form must parse");
        assert_eq!(by_name.get("dev"), Some(&ContainerState::Running));
    }

    #[test]
    fn parse_ps_output_rejects_empty_and_garbage_so_callers_fall_back() {
        // An empty-but-successful `ps` is what test stubs emit; trusting
        // it would mark every box absent, so it must signal fallback.
        assert!(parse_ps_output("").is_none());
        assert!(parse_ps_output("not json").is_none());
        // A genuine empty result is a valid array: every name absent.
        assert!(
            parse_ps_output("[]").is_some_and(|m| m.is_empty()),
            "an empty array is a real answer, not a failure"
        );
    }

    #[test]
    fn systemd_states_preserve_transitions_and_failure() {
        assert_eq!(
            ContainerState::from_systemd_active("activating", true),
            ContainerState::Starting
        );
        assert_eq!(
            ContainerState::from_systemd_active("reloading", true),
            ContainerState::Starting
        );
        assert_eq!(
            ContainerState::from_systemd_active("deactivating", true),
            ContainerState::Stopping
        );
        assert_eq!(
            ContainerState::from_systemd_active("failed", true),
            ContainerState::Failed
        );
        assert_eq!(
            ContainerState::from_systemd_active("inactive", true),
            ContainerState::Stopped
        );
        assert_eq!(
            ContainerState::from_systemd_active("unknown", true),
            ContainerState::Stopped
        );
        assert_eq!(
            ContainerState::from_systemd_active("unknown", false),
            ContainerState::Missing
        );
    }

    #[test]
    fn status_projection_keeps_the_documented_vocabulary() {
        assert_eq!(ContainerState::Running.label(), "running");
        assert_eq!(ContainerState::Failed.label(), "failed");
        assert_eq!(ContainerState::Missing.label(), "unbuilt");
        assert_eq!(ContainerState::Unknown.label(), "unknown");
        for state in [
            ContainerState::Created,
            ContainerState::Starting,
            ContainerState::Paused,
            ContainerState::Stopping,
            ContainerState::Stopped,
            ContainerState::Removing,
            ContainerState::Dead,
        ] {
            assert_eq!(state.label(), "stopped", "{state:?}");
        }
    }

    #[test]
    fn only_settled_startable_states_allow_start() {
        for state in [
            ContainerState::Missing,
            ContainerState::Created,
            ContainerState::Stopped,
            ContainerState::Failed,
        ] {
            assert!(state.can_start(), "{state:?}");
        }
        for state in [
            ContainerState::Starting,
            ContainerState::Running,
            ContainerState::Paused,
            ContainerState::Stopping,
            ContainerState::Removing,
            ContainerState::Dead,
            ContainerState::Unknown,
        ] {
            assert!(!state.can_start(), "{state:?}");
        }
    }

    /// SM1: one row per fallback source, in chain order. Every row also
    /// pins that higher-priority facts shadow lower ones (the last rows
    /// set several facts at once).
    #[test]
    fn derive_state_follows_the_fallback_chain() {
        fn facts() -> StateFacts {
            StateFacts::new("dev")
        }
        let cases: Vec<(StateFacts, ContainerState, StateSource)> = vec![
            // inspect answers directly.
            (
                StateFacts {
                    inspect: InspectFact::Ok("running".into()),
                    ..facts()
                },
                ContainerState::Running,
                StateSource::Inspect,
            ),
            // inspect `Stopped` + failed unit upgrades to Failed.
            (
                StateFacts {
                    inspect: InspectFact::Ok("exited".into()),
                    unit_failed: true,
                    ..facts()
                },
                ContainerState::Failed,
                StateSource::InspectUnitFailed,
            ),
            // inspect `Stopped` without a failed unit stays Stopped;
            // the upgrade fact must not leak into other states.
            (
                StateFacts {
                    inspect: InspectFact::Ok("exited".into()),
                    ..facts()
                },
                ContainerState::Stopped,
                StateSource::Inspect,
            ),
            (
                StateFacts {
                    inspect: InspectFact::Ok("running".into()),
                    unit_failed: true,
                    ..facts()
                },
                ContainerState::Running,
                StateSource::Inspect,
            ),
            // ps listing answers when inspect cannot load the container.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    ps_state: Some(ContainerState::Removing),
                    ..facts()
                },
                ContainerState::Removing,
                StateSource::Ps,
            ),
            // systemd `active` + a container found by `ps -q` is Running.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    systemd_active: Some("active".into()),
                    ps_quiet_nonempty: true,
                    ..facts()
                },
                ContainerState::Running,
                StateSource::SystemdActivePsQuiet,
            ),
            // systemd `active` but the container is truly gone: Stopped.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    systemd_active: Some("active".into()),
                    ps_quiet_nonempty: false,
                    ..facts()
                },
                ContainerState::Stopped,
                StateSource::SystemdActiveNoContainer,
            ),
            // Non-active systemd states map through `from_systemd_active`.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    systemd_active: Some("failed".into()),
                    ..facts()
                },
                ContainerState::Failed,
                StateSource::SystemdActive,
            ),
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    systemd_active: Some("inactive".into()),
                    quadlet_installed: true,
                    ..facts()
                },
                ContainerState::Stopped,
                StateSource::SystemdActive,
            ),
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    systemd_active: Some("unknown".into()),
                    quadlet_installed: false,
                    ..facts()
                },
                ContainerState::Missing,
                StateSource::SystemdActive,
            ),
            // systemctl unavailable: Quadlet files are the last resort.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    quadlet_installed: true,
                    ..facts()
                },
                ContainerState::Stopped,
                StateSource::QuadletFiles,
            ),
            (facts(), ContainerState::Missing, StateSource::Missing),
            // Shadowing: inspect beats every fallback fact set at once.
            (
                StateFacts {
                    inspect: InspectFact::Ok("paused".into()),
                    ps_state: Some(ContainerState::Running),
                    systemd_active: Some("active".into()),
                    ps_quiet_nonempty: true,
                    quadlet_installed: true,
                    ..facts()
                },
                ContainerState::Paused,
                StateSource::Inspect,
            ),
            // Shadowing: the ps listing beats the systemd facts.
            (
                StateFacts {
                    inspect: InspectFact::UnknownContainer,
                    ps_state: Some(ContainerState::Dead),
                    systemd_active: Some("active".into()),
                    ps_quiet_nonempty: true,
                    ..facts()
                },
                ContainerState::Dead,
                StateSource::Ps,
            ),
        ];
        for (facts, want_state, want_source) in cases {
            assert_eq!(
                derive_state(&facts).expect("derivation must succeed"),
                (want_state, want_source),
                "{facts:?}"
            );
        }
        // A non-"unknown" inspect failure is the one hard error, typed.
        let failed = StateFacts {
            inspect: InspectFact::Failed("boom".into()),
            ..facts()
        };
        let err = derive_state(&failed).expect_err("failed inspect must error");
        assert!(
            matches!(
                err,
                PodboxError::PodmanInspectFailed { ref name, ref stderr }
                if name == "dev" && stderr == "boom"
            ),
            "unexpected derivation error: {err:?}"
        );
    }

    #[test]
    fn parse_size_bytes_handles_podman_units() {
        assert_eq!(super::parse_size_bytes("12B"), Some(12));
        assert_eq!(super::parse_size_bytes("1.5KiB"), Some(1536));
        assert_eq!(super::parse_size_bytes("12.3MiB"), Some(12_897_484));
        assert_eq!(super::parse_size_bytes("2GiB"), Some(2_147_483_648));
        assert_eq!(super::parse_size_bytes("16.61GB"), Some(16_610_000_000));
        assert_eq!(super::parse_size_bytes("65.54kB"), Some(65540));
        assert_eq!(super::parse_size_bytes("512"), Some(512));
        assert_eq!(super::parse_size_bytes("bogus"), None);
        assert_eq!(super::parse_size_bytes("10XB"), None);
    }

    #[test]
    fn split_mem_usage_splits_used_and_limit() {
        assert_eq!(
            super::split_mem_usage("12.3MiB / 2GiB"),
            Some((12_897_484, 2_147_483_648))
        );
        assert_eq!(super::split_mem_usage("n/a"), None);
    }
}

/// Runtime state of a container across podman and systemd.
///
/// Podman reports transient states such as `paused`, `restarting`, and
/// `removing`; collapsing them into [`Stopped`](Self::Stopped) made callers
/// treat a live transition as a safe point to start or remove the box.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ContainerState {
    /// No podman container and no installed Quadlet unit.
    Missing,
    /// The container exists but has never been started.
    Created,
    /// systemd is activating/reloading the unit, or podman is restarting.
    Starting,
    Running,
    Paused,
    /// systemd is deactivating the unit, or podman is stopping it.
    Stopping,
    /// The container exited normally or its unit is inactive.
    Stopped,
    /// The systemd unit is failed.
    Failed,
    Removing,
    Dead,
    /// podman returned a state this version does not recognize.
    Unknown,
}

impl ContainerState {
    /// Whether the container is currently running.
    pub fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Whether starting the container is a valid recovery action.
    pub fn can_start(self) -> bool {
        matches!(
            self,
            Self::Missing | Self::Created | Self::Stopped | Self::Failed
        )
    }

    /// Project the detailed runtime state onto the stable CLI vocabulary.
    ///
    /// `docs/clients.md` promises only `running | stopped | failed | unbuilt`
    /// (plus `unknown` when podman cannot be queried). Transient states are
    /// therefore reported as `stopped` to clients while remaining distinct
    /// internally for lifecycle decisions.
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Missing => "unbuilt",
            Self::Unknown => "unknown",
            Self::Created
            | Self::Starting
            | Self::Paused
            | Self::Stopping
            | Self::Stopped
            | Self::Removing
            | Self::Dead => "stopped",
        }
    }

    fn from_podman_status(status: &str) -> Self {
        match status {
            "configured" | "created" => Self::Created,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "restarting" => Self::Starting,
            "stopping" => Self::Stopping,
            "stopped" | "exited" => Self::Stopped,
            "removing" => Self::Removing,
            "dead" => Self::Dead,
            _ => Self::Unknown,
        }
    }

    fn from_systemd_active(state: &str, quadlet_installed: bool) -> Self {
        match state {
            "activating" | "reloading" => Self::Starting,
            "deactivating" => Self::Stopping,
            "failed" => Self::Failed,
            "inactive" => Self::Stopped,
            _ if quadlet_installed => Self::Stopped,
            _ => Self::Missing,
        }
    }
}

/// Container facts seen by the most recent [`query_state`] call, keyed by name.
///
/// `query_state` already runs `podman inspect`, so widening its format to
/// also return `.Id` and `.State.StartedAt` costs nothing while giving
/// callers a cheap way to tell "same container run" from "recreated or
/// restarted since last time" without another round-trip. The git bridge
/// keys its stamp on the id; the PATH stamp is invalidated by either the
/// id (recreate) or the start time (restart re-runs the guest daemon,
/// which may resolve a different PATH).
type SeenContainerFacts =
    std::sync::Mutex<std::collections::HashMap<String, (String, Option<String>)>>;

static SEEN_CONTAINER_FACTS: std::sync::OnceLock<SeenContainerFacts> = std::sync::OnceLock::new();

fn seen_container_facts_map() -> &'static SeenContainerFacts {
    SEEN_CONTAINER_FACTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Container id recorded by the last successful [`query_state`] for `name`.
///
/// `None` when `query_state` has not run for this container in this process
/// (or podman could not be queried), so callers must treat it as "unknown"
/// rather than "unchanged".
pub fn seen_container_id(name: &str) -> Option<String> {
    seen_container_facts(name).map(|(id, _)| id)
}

/// `(container id, started_at)` recorded by the last successful
/// [`query_state`] for `name`.
///
/// `started_at` is `None` when the inspect output carried no usable third
/// field (older test stubs emit only status + id, and a never-started
/// container reports the zero time). `None` overall when `query_state`
/// has not run for this container in this process, so callers must treat
/// either missing piece as "unknown" rather than "unchanged" — in
/// particular a cache stamp cannot be trusted off an id alone, because a
/// restart keeps the id while re-running the guest daemon.
pub fn seen_container_facts(name: &str) -> Option<(String, Option<String>)> {
    seen_container_facts_map().lock().ok()?.get(name).cloned()
}

fn record_container_facts(name: &str, id: &str, started_at: Option<String>) {
    if let Ok(mut map) = seen_container_facts_map().lock() {
        map.insert(name.to_string(), (id.to_string(), started_at));
    }
}

/// Check whether a local image tag exists.
pub fn image_exists(tag: &str) -> anyhow::Result<bool> {
    let output =
        crate::process::run_piped("podman", &crate::process::args(&["image", "exists", tag]))?;
    Ok(output.status.success())
}

/// Fetch OCI labels for a local image.
pub fn image_labels(tag: &str) -> anyhow::Result<std::collections::HashMap<String, String>> {
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&[
            "inspect",
            "--type",
            "image",
            "--format",
            "{{json .Labels}}",
            tag,
        ]),
    )?;
    if !output.status.success() {
        return Ok(std::collections::HashMap::new());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let map: std::collections::HashMap<String, String> =
        serde_json::from_str(stdout.trim()).unwrap_or_default();
    Ok(map)
}

/// Canonical status vocabulary shared by `list`, `status` and `watch`:
/// `running | stopped | failed | unbuilt`, with `unknown` when podman
/// cannot be queried at all.
pub fn state_label(name: &str) -> &'static str {
    query_state(name).map_or("unknown", ContainerState::label)
}

/// Errors that mean podman cannot inspect a container but does not prove the
/// container is absent. A container stuck in `removing` can be listed while
/// inspect returns `container not known`.
const UNKNOWN_CONTAINER_MARKERS: &[&str] =
    &["no such container", "no such object", "container not known"];

fn is_unknown_container_error(stderr: &str) -> bool {
    let stderr = stderr.to_ascii_lowercase();
    UNKNOWN_CONTAINER_MARKERS
        .iter()
        .any(|marker| stderr.contains(marker))
}

/// Read the state from `podman ps -a`, which can still see a container whose
/// libpod metadata is too damaged for `podman inspect`.
fn listed_container_state(name: &str) -> Option<ContainerState> {
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&[
            "ps",
            "-a",
            "--filter",
            &format!("name=^{name}$"),
            "--format",
            "{{.State}}",
        ]),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|state| ContainerState::from_podman_status(&state.to_ascii_lowercase()))
}

/// Force-remove a container handle Podman can no longer inspect.
///
/// Used only for transient `removing`/`dead` states. The container is
/// ephemeral; the home and definition are not touched.
pub fn force_remove_container(name: &str) -> anyhow::Result<()> {
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["rm", "-f", "--ignore", name]),
    )?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    anyhow::bail!(
        "failed to clear stale Podman container '{name}': {}",
        stderr.trim()
    )
}

/// Which source answered [`derive_state`] (spec 13/SM1): the debug trail
/// that says *why* a box got its state, alongside the state itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateSource {
    /// `podman inspect` succeeded and reported the state directly.
    Inspect,
    /// `podman inspect` said `Stopped` but the systemd unit is failed.
    InspectUnitFailed,
    /// `podman ps -a` listed the container when inspect could not load it.
    Ps,
    /// `systemctl is-active` said `active` and `podman ps -q` found the
    /// container, so it is running.
    SystemdActivePsQuiet,
    /// `systemctl is-active` said `active` but no container exists (e.g.
    /// Quadlet removed it mid-restart): reported `Stopped` so a later
    /// start can recreate it.
    SystemdActiveNoContainer,
    /// `systemctl is-active` reported a non-active state, mapped through
    /// [`ContainerState::from_systemd_active`].
    SystemdActive,
    /// systemctl could not be run at all; Quadlet unit files exist.
    QuadletFiles,
    /// No source knew the container: never built.
    Missing,
}

/// Facts [`query_state`] gathers for [`derive_state`], in fallback order.
///
/// Gathering stays in [`query_state`] (the only place that forks); the
/// derivation over these facts is pure and table-tested. Fields are
/// filled lazily in the same short-circuit order the derivation used
/// inline before SM1 — a field left at its default means "this source
/// was never consulted", not "this source answered negatively", which
/// is why [`StateFacts::inspect`] distinguishes the three inspect
/// outcomes instead of a bare `Option`.
#[derive(Debug)]
struct StateFacts {
    name: String,
    inspect: InspectFact,
    /// `podman ps -a` state when inspect could not load the container.
    ps_state: Option<ContainerState>,
    /// Trimmed `systemctl --user is-active` output; `None` when systemctl
    /// itself could not be run (spawn failure), the last-resort branch.
    systemd_active: Option<String>,
    /// `podman ps -q` found the container (consulted only when systemd
    /// reports `active`).
    ps_quiet_nonempty: bool,
    /// Quadlet unit files are installed for this name.
    quadlet_installed: bool,
    /// The systemd unit is in failed state (consulted only when inspect
    /// reported `Stopped`).
    unit_failed: bool,
}

/// Outcome of the `podman inspect` probe, kept three-way because only
/// [`InspectFact::UnknownContainer`] may fall through to the fallbacks;
/// any other failure is a hard error.
#[derive(Debug)]
enum InspectFact {
    Ok(String),
    UnknownContainer,
    Failed(String),
}

impl StateFacts {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            inspect: InspectFact::UnknownContainer,
            ps_state: None,
            systemd_active: None,
            ps_quiet_nonempty: false,
            quadlet_installed: false,
            unit_failed: false,
        }
    }
}

/// Derive a container's state from gathered facts (spec 13/SM1).
///
/// The fallback order is the one `query_state` always had, now as a
/// pure table: inspect (with the failed-unit upgrade for `Stopped`) →
/// `ps -a` listing → `systemctl is-active` (with the `ps -q` existence
/// check for `active`) → Quadlet files → `Missing`. A non-"unknown"
/// inspect failure is the only `Err`, carrying the same
/// [`PodboxError::PodmanInspectFailed`] the inline chain returned.
fn derive_state(facts: &StateFacts) -> Result<(ContainerState, StateSource), PodboxError> {
    match &facts.inspect {
        InspectFact::Failed(stderr) => {
            return Err(PodboxError::PodmanInspectFailed {
                name: facts.name.clone(),
                stderr: stderr.clone(),
            });
        }
        InspectFact::Ok(status) => {
            let state = ContainerState::from_podman_status(status);
            if state == ContainerState::Stopped && facts.unit_failed {
                return Ok((ContainerState::Failed, StateSource::InspectUnitFailed));
            }
            return Ok((state, StateSource::Inspect));
        }
        InspectFact::UnknownContainer => {}
    }
    if let Some(state) = facts.ps_state {
        return Ok((state, StateSource::Ps));
    }
    if let Some(active) = &facts.systemd_active {
        if active == "active" {
            // Systemd says active, but verify the podman container
            // actually exists. Quadlet's OnStop=remove can delete the
            // container while the unit is restarting. If the container
            // is truly gone, report Stopped so a later start can
            // recreate it.
            if facts.ps_quiet_nonempty {
                return Ok((ContainerState::Running, StateSource::SystemdActivePsQuiet));
            }
            return Ok((
                ContainerState::Stopped,
                StateSource::SystemdActiveNoContainer,
            ));
        }
        return Ok((
            ContainerState::from_systemd_active(active, facts.quadlet_installed),
            StateSource::SystemdActive,
        ));
    }
    if facts.quadlet_installed {
        return Ok((ContainerState::Stopped, StateSource::QuadletFiles));
    }
    Ok((ContainerState::Missing, StateSource::Missing))
}

/// Query the state of a container.
///
/// Checks `podman inspect` first.  If the container is unknown to podman,
/// falls back to `podman ps`, then `systemctl --user is-active`
/// (quadlet-managed containers), and finally the Quadlet files. The
/// derivation itself is [`derive_state`]; this function only gathers
/// the facts, in the same short-circuit order, and logs which source
/// answered at debug.
pub fn query_state(name: &str) -> anyhow::Result<ContainerState> {
    // The `json` form of StartedAt is a quoted RFC 3339 timestamp with no
    // spaces, so it stays a single whitespace-delimited field. The plain
    // Go time string (`2006-01-02 15:04:05 -0700 MST`) would shred into
    // several fields and silently lose the tail that distinguishes
    // restarts seconds apart.
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&[
            "inspect",
            "--type",
            "container",
            "--format",
            "{{.State.Status}} {{.Id}} {{json .State.StartedAt}}",
            name,
        ]),
    )?;

    // Gather facts in the fallback order `derive_state` encodes; each
    // source is consulted only when every earlier one failed to answer,
    // exactly as the inline chain behaved before SM1.
    let mut facts = StateFacts::new(name);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_unknown_container_error(&stderr) {
            // A stuck removal can be listed by `ps` even when `inspect`
            // cannot load its metadata. Prefer that actionable state.
            facts.ps_state = listed_container_state(name);
            if facts.ps_state.is_none() {
                // Fallback: check systemd for Quadlet-managed containers
                if let Ok(sys) = crate::process::run_piped(
                    "systemctl",
                    &crate::process::args(&["--user", "is-active", &format!("{name}.service")]),
                ) {
                    let active = String::from_utf8_lossy(&sys.stdout).trim().to_string();
                    if active == "active" {
                        // Systemd says active, but verify the podman
                        // container actually exists (see `derive_state`).
                        facts.ps_quiet_nonempty = crate::process::run_piped(
                            "podman",
                            &crate::process::args(&[
                                "ps",
                                "-q",
                                "--filter",
                                &format!("name=^{name}$"),
                            ]),
                        )
                        .is_ok_and(|out| {
                            out.status.success()
                                && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
                        });
                    } else {
                        facts.quadlet_installed = crate::quadlet_install::is_installed(name);
                    }
                    facts.systemd_active = Some(active);
                } else {
                    // systemctl not available — quadlet files are the last
                    // resort (gathered here, decided in `derive_state`).
                    facts.quadlet_installed = crate::quadlet_install::is_installed(name);
                }
            }
        } else {
            facts.inspect = InspectFact::Failed(stderr);
        }
        let (state, source) = derive_state(&facts)?;
        tracing::debug!("podman: state for '{name}' is {state:?} (source: {source:?})");
        return Ok(state);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    // `{{.State.Status}} {{.Id}} {{json .State.StartedAt}}` — keep the id
    // and start time for `seen_container_facts`. Only the status is
    // lowercased: lowercasing the whole line would also mangle the
    // timestamp's `T`/`Z` separators. The third field is optional —
    // stubs written against the older two-field format emit no
    // StartedAt, and a never-started container reports the zero time;
    // both record `started_at: None` ("unknown", never "unchanged").
    let mut fields = stdout.split_whitespace();
    let status = fields.next().unwrap_or_default().to_ascii_lowercase();
    let id = fields.next().unwrap_or_default();
    if !id.is_empty() && id != "unknown" {
        let started_at = fields
            .next()
            .map(|f| f.trim_matches('"'))
            .filter(|f| !f.is_empty() && !f.starts_with("0001-01-01"))
            .map(str::to_string);
        record_container_facts(name, id, started_at);
    }
    facts.inspect = InspectFact::Ok(status.clone());
    if ContainerState::from_podman_status(&status) == ContainerState::Stopped {
        facts.unit_failed = crate::systemd::is_unit_failed(name);
    }
    let (state, source) = derive_state(&facts)?;
    tracing::debug!("podman: state for '{name}' is {state:?} (source: {source:?})");
    Ok(state)
}

/// Read the states of many containers with one `podman ps -a` call.
///
/// Returns one entry per requested name (duplicates collapse). This is
/// the batch behind `list`/`watch`, which used to pay one
/// [`query_state`] (inspect, plus systemd fallbacks) per box — N boxes
/// cost N round-trips on every poll.
///
/// Semantics are `query_state`'s, batched:
///
/// - A name present in `ps` output maps through
///   `ContainerState::from_podman_status`, and a `Stopped` result is
///   upgraded to `Failed` when the unit is failed — by one batched
///   `systemctl show` for all stopped candidates, not one call each.
/// - A name absent from `ps` output has no container: `Stopped` when a
///   Quadlet unit is installed (the common case is a stopped box whose
///   container was removed on stop — still "stopped", not "unbuilt"),
///   `Missing` otherwise.
/// - Any failure of the batch itself (podman missing, non-zero exit,
///   unparseable output) falls back to per-name [`query_state`], with a
///   failed query reported as [`ContainerState::Unknown`] — exactly the
///   degradation [`state_label`] applies today. Stubs that exit 0 with
///   no output take this path, so their behaviour is unchanged.
pub fn states_for(names: &[&str]) -> HashMap<String, ContainerState> {
    let Some(mut states) = batched_states(names) else {
        // Batch unavailable: degrade to today's per-name queries.
        let mut fallback = HashMap::with_capacity(names.len());
        for name in names {
            fallback.insert(
                (*name).to_string(),
                query_state(name).unwrap_or(ContainerState::Unknown),
            );
        }
        return fallback;
    };
    upgrade_failed_states(&mut states);
    states
}

/// The one-`podman ps` fast path of [`states_for`], or `None` when the
/// call failed or its output could not be parsed.
fn batched_states(names: &[&str]) -> Option<HashMap<String, ContainerState>> {
    if names.is_empty() {
        return Some(HashMap::new());
    }
    // No label filter: codegen sets no podbox label on containers, so
    // the whole list is parsed and matched by name in memory.
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["ps", "-a", "--format", "json"]),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let by_name = parse_ps_output(stdout.trim())?;
    let mut states = HashMap::with_capacity(names.len());
    for name in names {
        let state = by_name.get(*name).copied().unwrap_or_else(|| {
            // Absent from `ps`: no container exists. Preserve
            // `query_state`'s systemd fallback without a fork per box —
            // an installed-but-inactive unit reads as Stopped, no unit
            // at all as Missing.
            if crate::quadlet_install::is_installed(name) {
                ContainerState::Stopped
            } else {
                ContainerState::Missing
            }
        });
        states.insert((*name).to_string(), state);
    }
    Some(states)
}

/// Upgrade `Stopped` entries whose systemd unit is failed to `Failed`.
///
/// One `systemctl show` over all candidates. Best-effort like the rest
/// of the batch: any failure leaves the `Stopped` labels untouched
/// rather than failing the whole listing.
fn upgrade_failed_states(states: &mut HashMap<String, ContainerState>) {
    let candidates: Vec<&String> = states
        .iter()
        .filter(|(_, state)| **state == ContainerState::Stopped)
        .map(|(name, _)| name)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let mut args: Vec<String> = ["--user", "show", "--property=Id,ActiveState"]
        .iter()
        .map(ToString::to_string)
        .collect();
    args.extend(candidates.iter().map(|name| format!("{name}.service")));
    let Ok(output) = crate::process::run_piped("systemctl", &crate::process::args(&args)) else {
        return;
    };
    if !output.status.success() {
        return;
    }
    // `show` prints one `Id=`/`ActiveState=` block per unit.
    let mut current: Option<String> = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(id) = line.strip_prefix("Id=") {
            current = Some(id.trim().to_string());
        } else if line.trim() == "ActiveState=failed"
            && let Some(id) = &current
            && let Some(name) = id.strip_suffix(".service")
            && states.get(name) == Some(&ContainerState::Stopped)
        {
            states.insert(name.to_string(), ContainerState::Failed);
        }
    }
}

/// Parse `podman ps -a --format json` output into name → state.
///
/// Tolerates the two shapes podman versions emit: one JSON array, or
/// one JSON object per line. Returns `None` only when neither parses
/// (including empty output, which stubs produce), so [`states_for`]
/// falls back to per-name queries instead of trusting an empty parse.
fn parse_ps_output(stdout: &str) -> Option<HashMap<String, ContainerState>> {
    if stdout.trim().is_empty() {
        return None;
    }
    let rows: Vec<serde_json::Value> = match serde_json::from_str(stdout) {
        Ok(rows) => rows,
        Err(_) => stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<Result<_, _>>()
            .ok()?,
    };
    let mut by_name = HashMap::new();
    for row in &rows {
        let state = row
            .get("State")
            .or_else(|| row.get("Status"))
            .and_then(serde_json::Value::as_str)
            .map_or(ContainerState::Unknown, ps_state_from_str);
        for name in ps_row_names(row) {
            by_name.insert(name, state);
        }
    }
    Some(by_name)
}

/// Container names in one `ps --format json` row (`Names` array, or a
/// lone `Name`/`Names` string on other podman versions), leading `/`
/// stripped as docker-style output adds one.
fn ps_row_names(row: &serde_json::Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(list) = row.get("Names").and_then(serde_json::Value::as_array) {
        names.extend(
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .map(|n| n.trim_start_matches('/').to_string()),
        );
    }
    for key in ["Name", "Names"] {
        if let Some(name) = row.get(key).and_then(serde_json::Value::as_str) {
            names.push(name.trim_start_matches('/').to_string());
        }
    }
    names
}

/// Map a `ps` state string onto [`ContainerState`].
///
/// Podman's `State` field is the same vocabulary `inspect` reports, but
/// a `Status` fallback carries docker-style text (`Up 2 hours`,
/// `Exited (1) 3 days ago`); the prefix checks cover that shape.
fn ps_state_from_str(raw: &str) -> ContainerState {
    let lower = raw.trim().to_ascii_lowercase();
    let state = ContainerState::from_podman_status(&lower);
    if state != ContainerState::Unknown {
        return state;
    }
    if lower.starts_with("up") {
        ContainerState::Running
    } else if lower.starts_with("exited") {
        ContainerState::Stopped
    } else {
        ContainerState::Unknown
    }
}

/// Get the digest of a built image.
pub fn image_digest(tag: &str) -> anyhow::Result<String> {
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["inspect", "--format", "{{.Digest}}", tag]),
    )?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PodboxError::PodmanInspectFailed {
            name: tag.into(),
            stderr: stderr.to_string(),
        }
        .into());
    }

    let digest = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !digest.is_empty() {
        return Ok(digest);
    }

    // Locally built images often have no registry digest. Their content
    // address is the next best identity and still detects a replaced tag.
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["inspect", "--format", "{{.Id}}", tag]),
    )?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PodboxError::PodmanInspectFailed {
            name: tag.into(),
            stderr: stderr.to_string(),
        }
        .into());
    }
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if id.is_empty() {
        return Err(PodboxError::PodmanInspectFailed {
            name: tag.into(),
            stderr: "image has neither a digest nor an id".into(),
        }
        .into());
    }
    Ok(id)
}

/// Last-start timestamp for a container, as reported by podman.
///
/// `None` when the container is unknown or was never started (podman
/// reports the zero time). Best-effort: every failure maps to `None` so
/// `status --output json` simply omits the field.
pub fn started_at(name: &str) -> Option<String> {
    let args = crate::process::args(&[
        "inspect",
        "--type",
        "container",
        "--format",
        "{{json .State.StartedAt}}",
        name,
    ]);
    let output =
        crate::process::run_piped_timeout("podman", &args, std::time::Duration::from_secs(10))
            .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('"')
        .to_string();
    if text.is_empty() || text.starts_with("0001-01-01") {
        return None;
    }
    Some(text)
}

/// Point-in-time resource sample for a running container.
#[derive(Debug, PartialEq)]
pub struct ContainerStats {
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub memory_limit_bytes: u64,
    pub pids: u32,
}

/// One `podman stats --no-stream` sample.
///
/// `None` when the container is not running or stats cannot be parsed.
/// Best-effort by design: `status --output json` omits what it cannot read.
pub fn stats_sample(name: &str) -> Option<ContainerStats> {
    let args = crate::process::args(&["stats", "--no-stream", "--format", "json", name]);
    let output =
        crate::process::run_piped_timeout("podman", &args, std::time::Duration::from_secs(10))
            .ok()?;
    if !output.status.success() {
        return None;
    }
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).ok()?;
    let row = rows.into_iter().next()?;
    let cpu = row
        .get("CPU")
        .and_then(|v| v.as_str())
        .and_then(|s| s.trim().trim_end_matches('%').parse::<f64>().ok())?;
    let (used, limit) = row
        .get("MemUsage")
        .and_then(|v| v.as_str())
        .and_then(split_mem_usage)?;
    let pids = row.get("PIDs").and_then(|v| {
        v.as_str()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .or_else(|| v.as_u64().and_then(|n| u32::try_from(n).ok()))
    })?;
    Some(ContainerStats {
        cpu_percent: cpu,
        memory_bytes: used,
        memory_limit_bytes: limit,
        pids,
    })
}

/// Cache of container-id → cgroup path, keyed by runtime name (spec
/// 14/G5). The id is part of the value so a recreated container (new id,
/// possibly new cgroup) never reads through a stale path: the entry is
/// only trusted while `query_state`'s recorded id still matches.
type CgroupPathCache =
    std::sync::Mutex<std::collections::HashMap<String, (String, std::path::PathBuf)>>;

static CGROUP_PATHS: std::sync::OnceLock<CgroupPathCache> = std::sync::OnceLock::new();

fn cgroup_path_cache() -> &'static CgroupPathCache {
    CGROUP_PATHS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The container's cgroup v2 directory, from one `podman inspect` of
/// `.Id` + `.State.CgroupPath` (spec 14/G5).
///
/// Cached per process by (name, id): a later call returns the cached
/// path while the id recorded by [`query_state`] still matches, so
/// repeated samples in one command cost no extra forks. `None` when
/// podman cannot inspect the container or reports no path — callers fall
/// back to [`stats_sample`].
pub fn cgroup_path(name: &str) -> Option<std::path::PathBuf> {
    if let Some(seen_id) = seen_container_id(name)
        && let Ok(map) = cgroup_path_cache().lock()
        && let Some((id, path)) = map.get(name)
        && *id == seen_id
    {
        return Some(path.clone());
    }
    let args = crate::process::args(&[
        "inspect",
        "--type",
        "container",
        "--format",
        "{{.Id}} {{.State.CgroupPath}}",
        name,
    ]);
    let output =
        crate::process::run_piped_timeout("podman", &args, std::time::Duration::from_secs(10))
            .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut fields = stdout.split_whitespace();
    let id = fields.next().unwrap_or_default().to_string();
    let raw = fields.next().unwrap_or_default();
    if raw.is_empty() {
        return None;
    }
    let path = resolve_cgroup_path(raw);
    if !id.is_empty()
        && let Ok(mut map) = cgroup_path_cache().lock()
    {
        map.insert(name.to_string(), (id, path.clone()));
    }
    Some(path)
}

/// Make a podman-reported `CgroupPath` readable: the systemd cgroup
/// driver reports paths relative to `/sys/fs/cgroup` (or absolute
/// spellings of them), so prefer whichever spelling actually exists.
fn resolve_cgroup_path(raw: &str) -> std::path::PathBuf {
    let relative = raw.trim_start_matches('/');
    let joined = std::path::Path::new("/sys/fs/cgroup").join(relative);
    let absolute = std::path::PathBuf::from(raw);
    if absolute.is_absolute() && absolute.exists() {
        absolute
    } else if joined.exists() {
        joined
    } else if absolute.is_absolute() {
        absolute
    } else {
        joined
    }
}

/// Split podman's `MemUsage` (`"12.3MiB / 2GiB"`) into used/limit bytes.
fn split_mem_usage(s: &str) -> Option<(u64, u64)> {
    let (used, limit) = s.split_once('/')?;
    Some((parse_size_bytes(used)?, parse_size_bytes(limit)?))
}

/// Parse a human size (`"12.3MiB"`, `"2GB"`, `"512"`) into bytes.
/// SI units are 1000-based, IEC (`iB`) 1024-based, matching podman output.
fn parse_size_bytes(s: &str) -> Option<u64> {
    let s = s.trim();
    let cut = s.find(|c: char| c.is_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(cut);
    let num: f64 = num.trim().parse().ok()?;
    let mult = match unit.trim().to_uppercase().as_str() {
        "" | "B" => 1.0,
        "K" | "KB" => 1e3,
        "KIB" => 1024.0,
        "M" | "MB" => 1e6,
        "MIB" => 1024.0 * 1024.0,
        "G" | "GB" => 1e9,
        "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" => 1e12,
        "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    // Podman sizes are non-negative magnitudes; saturate the float fallbacks.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "podman sizes are non-negative magnitudes and the cast saturates; see comment above"
    )]
    Some((num * mult) as u64)
}
