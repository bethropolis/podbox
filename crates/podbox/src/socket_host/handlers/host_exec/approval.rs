//! Host-exec approval prompts and remembered decisions.
//!
//! Fail-closed: a request that needs approval runs only when the user picks
//! the "allow" notification action. Deny, dismissal, timeout, or no
//! notification service all refuse the request.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::config::{Config, HostExecApproval, HostExecEntry};
use crate::protocol::NotifyAction;
use crate::socket_host::HostActions;

/// Serialises check-then-record for `approval = "first-use"` inside this
/// process (the host serves approvals from connection threads).
fn store_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Authorize one host-exec request against the configured approval policy.
/// `Err` is the guest-facing refusal message.
pub(in crate::socket_host) fn authorize_host_exec(
    config: &Config,
    actions: &dyn HostActions,
    container: &str,
    cmd: &str,
    entry: &HostExecEntry,
    args: &[String],
) -> Result<(), String> {
    match config.integration.host_exec.approval {
        HostExecApproval::Never => Ok(()),
        HostExecApproval::Always => prompt(actions, container, cmd, args),
        HostExecApproval::FirstUse => {
            let key = approval_key(container, cmd, entry);
            let _guard = store_lock()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(path) = store_path()
                && is_approved_at(&path, &key)
            {
                return Ok(());
            }
            prompt(actions, container, cmd, args)?;
            if let Some(path) = store_path()
                && let Err(e) = record_at(&path, &key, container, cmd)
            {
                tracing::warn!(
                    "host-exec approval for '{cmd}' was granted but could not be saved: {e}"
                );
            }
            Ok(())
        }
    }
}

fn sanitize(text: &str, max: usize) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() > max {
        let mut out: String = clean.chars().take(max).collect();
        out.push('…');
        out
    } else {
        clean
    }
}

fn prompt(
    actions: &dyn HostActions,
    container: &str,
    cmd: &str,
    args: &[String],
) -> Result<(), String> {
    let container = sanitize(container, 80);
    let cmd = sanitize(cmd, 80);
    let argline = if args.is_empty() {
        "(no arguments)".to_string()
    } else {
        sanitize(&args.join(" "), 240)
    };
    let summary = format!("Allow host command '{cmd}' from container '{container}'?");
    let body = format!("{cmd} {argline}");
    let choices = vec![
        NotifyAction {
            key: "allow".into(),
            label: "Allow".into(),
        },
        NotifyAction {
            key: "deny".into(),
            label: "Deny".into(),
        },
    ];
    match actions.notify(&summary, &body, "critical", "podbox", &choices) {
        Ok(key) if key == "allow" => Ok(()),
        Ok(key) if key == "deny" => Err(format!("host-exec: approval denied for '{cmd}'")),
        Ok(_) => Err(format!(
            "host-exec: approval for '{cmd}' timed out or was dismissed; refusing"
        )),
        Err(e) => Err(format!(
            "host-exec: approval notification unavailable ({e}); refusing '{cmd}'"
        )),
    }
}

/// Stable decision identity for `first-use`: container + alias + resolved
/// entry policy. Changing the path, argument policy, filter, timeout, or
/// home guard changes the key and prompts again.
fn approval_key(container: &str, cmd: &str, entry: &HostExecEntry) -> String {
    let policy = entry.args_policy().map_or_else(String::new, |p| {
        format!(
            "allow={}\x1fdeny={}",
            p.allow.join("\x1e"),
            p.deny.join("\x1e")
        )
    });
    let material = format!(
        "{container}\0{cmd}\0{}\0{}\0{}\0{}\0{}\0{policy}",
        entry.path(),
        entry.filter_enabled(),
        entry.shim_enabled(),
        entry.refuse_home_enabled(),
        entry
            .timeout_secs()
            .map_or_else(|| "-".to_string(), |s| s.to_string()),
    );
    hex::encode(Sha256::digest(material.as_bytes()))
}

fn store_path() -> Option<PathBuf> {
    let base = dirs::state_dir().or_else(|| {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
    })?;
    Some(base.join("podbox").join("host_exec_approvals"))
}

fn is_approved_at(path: &Path, key: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| {
        text.lines()
            .any(|line| line.split('\t').next() == Some(key))
    })
}

fn record_at(path: &Path, key: &str, container: &str, cmd: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    let container = sanitize(container, 80).replace('\t', " ");
    let cmd = sanitize(cmd, 80).replace('\t', " ");
    writeln!(file, "{key}\t{container}\t{cmd}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{HostExecArgsPolicy, HostExecEntry};

    struct FakeActions(Result<String, &'static str>);

    impl HostActions for FakeActions {
        fn notify(
            &self,
            _summary: &str,
            _body: &str,
            _urgency: &str,
            _app_name: &str,
            _actions: &[NotifyAction],
        ) -> anyhow::Result<String> {
            self.0.clone().map_err(anyhow::Error::msg)
        }
        fn open_uri(&self, _uri: &str) -> anyhow::Result<()> {
            unreachable!("not used")
        }
        fn clipboard_set(&self, _text: &str) -> anyhow::Result<()> {
            unreachable!("not used")
        }
        fn clipboard_get(&self) -> anyhow::Result<String> {
            unreachable!("not used")
        }
        fn stop_unit(&self, _name: &str) -> anyhow::Result<()> {
            unreachable!("not used")
        }
    }

    fn entry_with_policy() -> HostExecEntry {
        HostExecEntry::Detailed {
            path: "/usr/bin/git".into(),
            filter: false,
            shim: true,
            refuse_home: true,
            timeout: Some(30),
            args: Some(HostExecArgsPolicy {
                allow: vec!["status".into(), "log *".into()],
                deny: vec!["-c".into()],
            }),
        }
    }

    #[test]
    fn prompt_allows_only_the_allow_action_and_fails_closed() {
        let args = vec!["status".to_string()];
        assert!(prompt(&FakeActions(Ok("allow".into())), "box", "git", &args).is_ok());
        let err = prompt(&FakeActions(Ok("deny".into())), "box", "git", &args).unwrap_err();
        assert!(err.contains("denied"), "{err}");
        let err = prompt(&FakeActions(Ok(String::new())), "box", "git", &args).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        let err = prompt(&FakeActions(Err("no daemon")), "box", "git", &args).unwrap_err();
        assert!(err.contains("unavailable"), "{err}");
    }

    #[test]
    fn approval_key_tracks_policy_and_store_round_trips() {
        let entry = entry_with_policy();
        let key = approval_key("box", "git", &entry);
        let other_container = approval_key("other", "git", &entry);
        assert_ne!(key, other_container);

        let changed = HostExecEntry::Detailed {
            path: "/usr/bin/git".into(),
            filter: false,
            shim: true,
            refuse_home: true,
            timeout: Some(30),
            args: Some(HostExecArgsPolicy {
                allow: vec!["status".into(), "log *".into(), "diff *".into()],
                deny: vec!["-c".into()],
            }),
        };
        assert_ne!(key, approval_key("box", "git", &changed));

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state/podbox/approvals");
        assert!(!is_approved_at(&path, &key));
        record_at(&path, &key, "box", "git").unwrap();
        assert!(is_approved_at(&path, &key));
        assert!(!is_approved_at(&path, &other_container));
    }
}
