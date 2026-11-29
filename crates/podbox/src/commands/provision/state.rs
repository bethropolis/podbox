use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use podbox::config::{Config, ProvisionStep};

pub(super) const STAMP_VERSION: &str = "v2";
const HASH_DOMAIN: &str = "podbox-provision-v1";

/// Provisioning state of a single step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionState {
    Pending,
    Running,
    Applied,
    Failed,
    Stale,
    Orphaned,
    Unknown,
}

/// Events that move a provision step through its persisted lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProvisionEvent {
    Start,
    Succeed,
    Fail,
}

impl ProvisionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Applied => "applied",
            Self::Failed => "failed",
            Self::Stale => "stale",
            Self::Orphaned => "orphaned",
            Self::Unknown => "unknown",
        }
    }

    /// Apply the single transition table used by the runner and stamps.
    pub(super) fn transition(self, event: ProvisionEvent) -> Self {
        match (self, event) {
            (_, ProvisionEvent::Start) => Self::Running,
            (_, ProvisionEvent::Succeed) => Self::Applied,
            (_, ProvisionEvent::Fail) => Self::Failed,
        }
    }

    /// Whether this state needs another execution attempt.
    pub fn needs_run(self) -> bool {
        !matches!(self, Self::Applied)
    }

    /// Whether `provision status --check` can consider the step complete.
    pub fn is_complete(self) -> bool {
        matches!(self, Self::Applied | Self::Orphaned)
    }
}

/// One classified step, with separate application and update timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionClassification {
    pub name: String,
    pub state: ProvisionState,
    /// When the current recipe last succeeded; absent for pending/running/failed.
    pub applied_at: Option<u64>,
    /// When the stamp was last written, regardless of outcome.
    pub updated_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StampState {
    Applied,
    Running,
    Failed,
}

impl StampState {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "applied" => Some(Self::Applied),
            "running" => Some(Self::Running),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    fn runtime_state(self) -> ProvisionState {
        match self {
            Self::Applied => ProvisionState::Applied,
            Self::Running => ProvisionState::Running,
            Self::Failed => ProvisionState::Failed,
        }
    }
}

struct ProvisionStamp {
    hash: String,
    state: StampState,
    updated_at: u64,
}

pub fn provision_dir(config: &Config) -> PathBuf {
    config.container.home.join(".local/state/podbox/provision")
}

pub(super) fn stamp_path(config: &Config, name: &str) -> PathBuf {
    provision_dir(config).join(format!("{name}.stamp"))
}

/// Hash covering what changes the provisioned result.
///
/// `timeout` and `on_failure` are excluded (they change how, not what).
/// `run` is hashed raw; env is sorted by key for determinism. `verify` is
/// part of the result: a tightened postcondition must re-run the step.
pub fn step_hash(step: &ProvisionStep) -> String {
    let mut input = String::new();
    input.push_str(HASH_DOMAIN);
    input.push('\n');
    input.push_str(&step.name);
    input.push('\n');
    input.push_str(&step.run);
    input.push('\n');
    input.push_str(step.verify.as_deref().unwrap_or(""));
    input.push('\n');
    input.push_str(if step.root { "1" } else { "0" });
    input.push('\n');
    let sorted: BTreeMap<&String, &String> = step.env.iter().collect();
    for (k, v) in sorted {
        input.push_str(k);
        input.push('=');
        input.push_str(v);
        input.push('\n');
    }
    podbox::build::checksum(&input)
}

fn parse_stamp(content: &str) -> Option<ProvisionStamp> {
    let mut parts = content.split_whitespace();
    let version = parts.next()?;
    let hash = parts.next()?;
    let updated_at = parts.next()?.parse::<u64>().ok()?;
    if hash.is_empty() {
        return None;
    }
    let state = match version {
        // v1 stamps recorded only successful application.
        "v1" => {
            if parts.next().is_some() {
                return None;
            }
            StampState::Applied
        }
        STAMP_VERSION => StampState::parse(parts.next()?)?,
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(ProvisionStamp {
        hash: hash.to_string(),
        state,
        updated_at,
    })
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Compute the state of every declared step plus orphaned stamps.
///
/// Reads stamps read-only from the host so status works with the container
/// stopped. The home directory is a host path, so no `podman exec` fallback
/// is needed: a missing home simply means every step is pending.
pub fn classify(config: &Config) -> Vec<ProvisionClassification> {
    let dir = provision_dir(config);
    let mut rows: Vec<ProvisionClassification> = Vec::new();

    // If the home/provision dir is missing, everything is pending.
    let entries: Option<Vec<(String, String)>> = std::fs::read_dir(&dir).ok().map(|rd| {
        rd.filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".stamp")
                    .map(|s| (s.to_string(), e.path()))
            })
            .filter_map(|(step_name, path)| {
                std::fs::read_to_string(&path)
                    .ok()
                    .map(|content| (step_name, content))
            })
            .collect()
    });
    // IO error on an existing home (permissions, etc.) -> unknown.
    let stamps: BTreeMap<String, ProvisionStamp> = match entries {
        Some(list) => list
            .into_iter()
            .filter_map(|(name, content)| parse_stamp(&content).map(|stamp| (name, stamp)))
            .collect(),
        None => {
            if dir.exists() {
                // Exists but unreadable: unknown for every declared step.
                return config
                    .provision
                    .iter()
                    .map(|s| ProvisionClassification {
                        name: s.name.clone(),
                        state: ProvisionState::Unknown,
                        applied_at: None,
                        updated_at: None,
                    })
                    .collect();
            }
            BTreeMap::new()
        }
    };
    // Unparseable stamps are absent from `stamps` and therefore already
    // reported as Pending below — no second directory scan is needed.

    for step in &config.provision {
        let current = step_hash(step);
        let row = match stamps.get(&step.name) {
            None => ProvisionClassification {
                name: step.name.clone(),
                state: ProvisionState::Pending,
                applied_at: None,
                updated_at: None,
            },
            Some(stamp) => {
                let state = if stamp.hash == current {
                    stamp.state.runtime_state()
                } else {
                    ProvisionState::Stale
                };
                let applied_at = (stamp.state == StampState::Applied).then_some(stamp.updated_at);
                ProvisionClassification {
                    name: step.name.clone(),
                    state,
                    applied_at,
                    updated_at: Some(stamp.updated_at),
                }
            }
        };
        rows.push(row);
    }
    // Orphaned stamps: on disk but no declared step.
    let declared: HashSet<&str> = config.provision.iter().map(|s| s.name.as_str()).collect();
    let mut orphans: Vec<&String> = stamps
        .keys()
        .filter(|n| !declared.contains(n.as_str()))
        .collect();
    orphans.sort();
    for name in orphans {
        let stamp = &stamps[name];
        rows.push(ProvisionClassification {
            name: name.clone(),
            state: ProvisionState::Orphaned,
            applied_at: (stamp.state == StampState::Applied).then_some(stamp.updated_at),
            updated_at: Some(stamp.updated_at),
        });
    }
    rows
}

/// Compute which declared steps to run.
///
/// - `--step X` restricts to named steps (errors on unknown names).
/// - Otherwise pending + stale run; applied steps are skipped unless
///   `--force` (which re-runs everything, including applied).
/// - Orphaned stamps never run.
pub fn plan(
    config: &Config,
    states: &[ProvisionClassification],
    only: &[String],
    force: bool,
) -> Result<Vec<ProvisionStep>> {
    if !only.is_empty() {
        let declared: HashSet<&str> = config.provision.iter().map(|s| s.name.as_str()).collect();
        for name in only {
            if !declared.contains(name.as_str()) {
                anyhow::bail!("unknown provision step '{name}'");
            }
        }
        let wanted: HashSet<&str> = only.iter().map(|s| s.as_str()).collect();
        return Ok(config
            .provision
            .iter()
            .filter(|s| wanted.contains(s.name.as_str()))
            .cloned()
            .collect());
    }
    let state_by_name: BTreeMap<&str, ProvisionState> = states
        .iter()
        .map(|row| (row.name.as_str(), row.state))
        .collect();
    Ok(config
        .provision
        .iter()
        .filter(|s| match state_by_name.get(s.name.as_str()) {
            Some(state) if !state.needs_run() => force,
            // Pending, running, failed, stale, and unknown all need a run.
            // Unknown means we couldn't read stamps, so attempt rather than skip.
            _ => true,
        })
        .cloned()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn step(name: &str, run: &str) -> ProvisionStep {
        ProvisionStep {
            name: name.into(),
            run: run.into(),
            verify: None,
            timeout: "5m".into(),
            on_failure: podbox::config::types::ProvisionOnFailure::Warn,
            env: BTreeMap::new(),
            root: false,
        }
    }

    #[test]
    fn hash_stable_and_sensitive() {
        let first = step("a", "echo hi");
        let same = step("a", "echo hi");
        assert_eq!(step_hash(&first), step_hash(&same));
        // `run` changes the hash.
        let mut changed_run = first.clone();
        changed_run.run = "echo bye".into();
        assert_ne!(step_hash(&first), step_hash(&changed_run));
        // timeout excluded
        let mut changed_timeout = first.clone();
        changed_timeout.timeout = "10m".into();
        assert_eq!(step_hash(&first), step_hash(&changed_timeout));
        // env order-independent
        let mut env_forward = first.clone();
        env_forward.env.insert("B".into(), "2".into());
        env_forward.env.insert("A".into(), "1".into());
        let mut env_reverse = first.clone();
        env_reverse.env.insert("A".into(), "1".into());
        env_reverse.env.insert("B".into(), "2".into());
        assert_eq!(step_hash(&env_forward), step_hash(&env_reverse));
        // root matters
        let mut changed_root = first.clone();
        changed_root.root = true;
        assert_ne!(step_hash(&first), step_hash(&changed_root));
        // verify is part of the result: tightening the postcondition must
        // re-run the step, not keep a stamp for the weaker check.
        let mut with_verify = first.clone();
        with_verify.verify = Some("adb --version".into());
        assert_ne!(step_hash(&first), step_hash(&with_verify));
        let mut verify_again = with_verify.clone();
        verify_again.verify = Some("fastboot --version".into());
        assert_ne!(step_hash(&with_verify), step_hash(&verify_again));
    }

    /// An empty `verify` is refused: `sh -c ""` exits 0, so a blank
    /// postcondition would read as a check that always agrees.
    #[test]
    fn empty_verify_is_refused() {
        // Parsing validates eagerly, so the blank postcondition refuses.
        let err = Config::parse(
            r#"
[image]
base = "fedora:44"
name = "x"
[container]
name = "x"
home = "~/x"
[[provision]]
name = "a"
run = "echo a"
verify = "   "
"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("verify"), "{err}");
    }

    /// The postcondition rides the same argv shape as the step: one
    /// `podman exec -c` line, same user, workdir and environment.
    #[test]
    fn stamp_round_trips_and_rejects_bad() {
        let v1 = parse_stamp("v1 abc 123").expect("v1 applied stamp");
        assert_eq!(v1.state, StampState::Applied);
        assert_eq!(v1.updated_at, 123);

        let running = parse_stamp("v2 abc 123 running").expect("v2 running stamp");
        assert_eq!(running.state, StampState::Running);
        let failed = parse_stamp("v2 abc 123 failed").expect("v2 failed stamp");
        assert_eq!(failed.state, StampState::Failed);

        assert!(parse_stamp("v2 abc 123").is_none());
        assert!(parse_stamp("v2 abc 123 unknown").is_none());
        assert!(parse_stamp("v2 abc 123 applied extra").is_none());
        assert!(parse_stamp("v1 123").is_none());
        assert!(parse_stamp("garbage").is_none());
    }

    #[test]
    fn transition_table_records_each_outcome() {
        assert_eq!(
            ProvisionState::Pending.transition(ProvisionEvent::Start),
            ProvisionState::Running
        );
        assert_eq!(
            ProvisionState::Running.transition(ProvisionEvent::Succeed),
            ProvisionState::Applied
        );
        assert_eq!(
            ProvisionState::Running.transition(ProvisionEvent::Fail),
            ProvisionState::Failed
        );
        assert!(ProvisionState::Failed.needs_run());
        assert!(ProvisionState::Running.needs_run());
        assert!(!ProvisionState::Applied.needs_run());
        assert!(!ProvisionState::Failed.is_complete());
        assert!(ProvisionState::Applied.is_complete());
    }

    #[test]
    fn classify_distinguishes_running_failed_stale_and_legacy_applied() {
        let home = tempfile::tempdir().expect("temp home");
        let mut cfg = Config::parse(
            r#"
[image]
base = "fedora:44"
name = "x"
[container]
name = "x"
home = "~/x"
[[provision]]
name = "running"
run = "echo running"
[[provision]]
name = "failed"
run = "echo failed"
[[provision]]
name = "stale"
run = "echo stale"
[[provision]]
name = "legacy"
run = "echo legacy"
"#,
        )
        .unwrap();
        cfg.container.home = home.path().to_path_buf();
        let dir = provision_dir(&cfg);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("running.stamp"),
            format!("v2 {} 10 running\n", step_hash(&cfg.provision[0])),
        )
        .unwrap();
        std::fs::write(
            dir.join("failed.stamp"),
            format!("v2 {} 20 failed\n", step_hash(&cfg.provision[1])),
        )
        .unwrap();
        std::fs::write(dir.join("stale.stamp"), "v2 old-hash 30 applied\n").unwrap();
        std::fs::write(
            dir.join("legacy.stamp"),
            format!("v1 {} 40\n", step_hash(&cfg.provision[3])),
        )
        .unwrap();

        let rows = classify(&cfg);
        let state = |name: &str| rows.iter().find(|row| row.name == name).unwrap().state;
        assert_eq!(state("running"), ProvisionState::Running);
        assert_eq!(state("failed"), ProvisionState::Failed);
        assert_eq!(state("stale"), ProvisionState::Stale);
        assert_eq!(state("legacy"), ProvisionState::Applied);
        assert_eq!(
            rows.iter()
                .find(|row| row.name == "running")
                .unwrap()
                .applied_at,
            None
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.name == "failed")
                .unwrap()
                .applied_at,
            None
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.name == "legacy")
                .unwrap()
                .applied_at,
            Some(40)
        );

        let planned = plan(&cfg, &rows, &[], false).unwrap();
        assert_eq!(
            planned
                .iter()
                .map(|step| step.name.as_str())
                .collect::<Vec<_>>(),
            vec!["running", "failed", "stale"]
        );
    }

    #[test]
    fn plan_skips_applied_unless_forced() {
        let cfg_toml = r#"
[image]
base = "fedora:44"
name = "x"
[container]
name = "x"
home = "~/x"
[[provision]]
name = "a"
run = "echo a"
[[provision]]
name = "b"
run = "echo b"
"#;
        let cfg = Config::parse(cfg_toml).unwrap();
        let states = vec![
            ProvisionClassification {
                name: "a".to_string(),
                state: ProvisionState::Applied,
                applied_at: Some(1),
                updated_at: Some(1),
            },
            ProvisionClassification {
                name: "b".to_string(),
                state: ProvisionState::Pending,
                applied_at: None,
                updated_at: None,
            },
        ];
        let p = plan(&cfg, &states, &[], false).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].name, "b");
        let p2 = plan(&cfg, &states, &[], true).unwrap();
        assert_eq!(p2.len(), 2);
        let p3 = plan(&cfg, &states, &["a".to_string()], false).unwrap();
        assert_eq!(p3.len(), 1);
        assert!(plan(&cfg, &states, &["nope".to_string()], false).is_err());
    }
}
