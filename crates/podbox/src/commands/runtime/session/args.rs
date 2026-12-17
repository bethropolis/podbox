//! `podman exec` argv and environment construction for runtime sessions.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;

use podbox::config::Config;
use podbox::process::PodmanExec;

/// Host-side cache of the container PATH.
///
/// The guest daemon writes `/run/podbox/path` once per container start
/// and the value cannot change for that run, so re-`cat`ing it costs a
/// podman fork (~0.1–0.45 s) on every warm `enter` for nothing. Mirrors
/// the git-bridge stamp: a recreate changes the container id and a
/// restart re-runs the daemon (possibly resolving a new PATH), so both
/// the id and `StartedAt` from this run's `query_state` must match
/// before the stamp is trusted.
#[derive(serde::Deserialize, serde::Serialize, Default)]
struct PathStamp {
    /// Container id the PATH was read from; a recreate invalidates it.
    container_id: String,
    /// `StartedAt` of that container run; a restart invalidates it.
    /// `None` in the JSON when the inspect carried no start time — such
    /// a stamp never validates (see [`path_stamp_is_current`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    /// The `PATH` value read from `/run/podbox/path`.
    path: String,
}

/// `$XDG_STATE_HOME/podbox/<name>/path.json`
fn path_stamp_path(name: &str) -> PathBuf {
    path_stamp_path_from(dirs::state_dir(), dirs::home_dir(), name)
}

/// Pure fallback derivation for [`path_stamp_path`], factored out so
/// tests need no environment mutation.
///
/// `dirs::state_dir()` is `None` on macOS and when neither
/// `$XDG_STATE_HOME` nor `$HOME` is set; fall back to the `$HOME`-based
/// path, then to `/root` (mirroring `git_bridge_stamp_path_from`). The
/// result is always absolute — never a literal `~`, which would be
/// relative to the CWD and create a `./~/.local/state/...` directory.
fn path_stamp_path_from(state: Option<PathBuf>, home: Option<PathBuf>, name: &str) -> PathBuf {
    state
        .unwrap_or_else(|| {
            home.unwrap_or_else(|| PathBuf::from("/root"))
                .join(".local")
                .join("state")
        })
        .join("podbox")
        .join(name)
        .join("path.json")
}

/// True when `stamp` was recorded for exactly this container run.
///
/// Both facts must be present and equal: an unknown id or start time
/// (inspect not run, or an older inspect format without `StartedAt`)
/// proves nothing about the stamp, so it must re-read via exec even if
/// the stamp's own fields happen to match the unknowns.
fn path_stamp_is_current(
    stamp: &PathStamp,
    container_id: Option<&str>,
    started_at: Option<&str>,
) -> bool {
    let (Some(id), Some(started)) = (container_id, started_at) else {
        return false;
    };
    !id.is_empty()
        && !started.is_empty()
        && !stamp.path.trim().is_empty()
        && stamp.container_id == id
        && stamp.started_at.as_deref() == Some(started)
}

fn read_path_stamp(name: &str) -> Option<PathStamp> {
    let raw = std::fs::read_to_string(path_stamp_path(name)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Best-effort stamp write: a cache that cannot be written must never
/// fail the session it was meant to speed up.
fn write_path_stamp(name: &str, stamp: &PathStamp) {
    let path = path_stamp_path(name);
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_string(stamp) {
        drop(podbox::fsutil::write_atomic(&path, json.as_bytes())); // best effort: PATH cache stamp; a failed write only means the next warm start re-reads via exec
    }
}

/// Read the user's resolved PATH from the container's `/run/podbox/path`.
///
/// A stamp for this exact container run (see [`PathStamp`]) answers
/// without a podman exec; on a miss the file is exec-read as before and
/// the result is stamped for the next warm run when both container
/// facts are known.
///
/// Returns `None` if the container is not running or the daemon hasn't
/// written the file yet (graceful fallback to Quadlet default PATH).
fn read_user_path(name: &str) -> Option<String> {
    let facts = podbox::podman::seen_container_facts(name);
    let (stamp_id, stamp_started) = match &facts {
        Some((id, started)) => (Some(id.as_str()), started.as_deref()),
        None => (None, None),
    };
    if let Some(stamp) = read_path_stamp(name)
        && path_stamp_is_current(&stamp, stamp_id, stamp_started)
    {
        return Some(stamp.path.trim().to_string());
    }

    let args = podbox::process::args(&["exec", name, "cat", "/run/podbox/path"]);
    // Every failure below still falls back to the Quadlet default PATH
    // (unchanged semantics); the debug line just stops the fallback from
    // being silent when a session mysteriously loses the user's PATH.
    let output = match podbox::process::run_piped_timeout("podman", &args, Duration::from_secs(10))
    {
        Ok(output) => output,
        Err(e) => {
            tracing::debug!("user PATH: exec cat for '{name}' failed ({e}); using default PATH");
            return None;
        }
    };
    if !output.status.success() {
        tracing::debug!(
            "user PATH: cat /run/podbox/path in '{name}' exited {}; using default PATH",
            output.status
        );
        return None;
    }
    let resolved = match String::from_utf8(output.stdout) {
        Ok(resolved) => resolved,
        Err(e) => {
            tracing::debug!("user PATH: non-UTF-8 PATH from '{name}' ({e}); using default PATH");
            return None;
        }
    };
    let trimmed = resolved.trim().to_string();
    if trimmed.is_empty() {
        tracing::debug!("user PATH: empty PATH file in '{name}'; using default PATH");
        return None;
    }
    // Stamp only when the run is fully identified: a stamp recorded
    // against an unknown start time could never be trusted later, so
    // writing one would be dead weight on disk.
    if let Some((id, Some(started))) = &facts {
        write_path_stamp(
            name,
            &PathStamp {
                container_id: id.clone(),
                started_at: Some(started.clone()),
                path: trimmed.clone(),
            },
        );
    }
    Some(trimmed)
}

/// Push `--env=PATH=<container path>` onto the session exec.
///
/// Read after the box is running: the guest daemon only writes
/// `/run/podbox/path` once it is up, so reading before `ensure_running`
/// misses it on every cold start and the session falls back to the Quadlet
/// default PATH. The builder renders env entries after every earlier push
/// and before the container name, so this lands exactly where the old
/// splice-at-name put it.
pub(super) fn apply_user_path(name: &str, exec: &mut PodmanExec) {
    if let Some(path) = read_user_path(name) {
        exec.env("PATH", path);
    }
}

pub(super) fn append_env_args(exec: &mut PodmanExec, env: &[String]) -> Result<()> {
    for entry in env {
        let (key, value) = entry.split_once('=').ok_or_else(|| {
            anyhow::anyhow!("invalid environment override '{entry}': expected KEY=VALUE")
        })?;
        if key.is_empty()
            || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || key.as_bytes()[0].is_ascii_digit()
            || value.chars().any(|c| matches!(c, '\0' | '\n' | '\r'))
        {
            anyhow::bail!("invalid environment override '{entry}': invalid key or value");
        }
        exec.env(key, value);
    }
    Ok(())
}

pub(super) fn append_forwarded_env(exec: &mut PodmanExec, config: &Config, explicit: &[String]) {
    let explicit_keys: std::collections::HashSet<&str> = explicit
        .iter()
        .filter_map(|entry| entry.split_once('=').map(|(key, _)| key))
        .collect();
    for (key, value) in std::env::vars() {
        if config.container.env.values.contains_key(&key)
            || explicit_keys.contains(key.as_str())
            || podbox::protocol::TERMINAL_ENV_KEYS.contains(&key.as_str())
        {
            continue;
        }
        let forwarded = config.container.env.forward.iter().any(|pattern| {
            if let Some(prefix) = pattern.strip_suffix('*') {
                key.starts_with(prefix)
            } else {
                key == *pattern
            }
        });
        if forwarded {
            exec.env(key, value);
        }
    }
}

/// Whether an explicit `-e` override or a `[container.env]` value already
/// sets `key`, so derived terminal values never shadow the user's.
fn env_key_taken(config: &Config, explicit: &[String], key: &str) -> bool {
    config.container.env.values.contains_key(key)
        || explicit
            .iter()
            .any(|entry| entry.split_once('=').is_some_and(|(k, _)| k == key))
}

/// A hostname safe to hand to a guest shell snippet: plain labels only, so
/// a crafted `/proc/sys/kernel/hostname` can never smuggle `;`/controls
/// into an OSC payload.
fn valid_hostname(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The host's real hostname (for guest OSC 7 hostnames), read the way the
/// kernel publishes it — no `hostname` binary required.
fn host_hostname() -> Option<String> {
    let raw = std::fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
    let name = raw.trim();
    valid_hostname(name).then(|| name.to_string())
}

/// Render `mount_map` pairs as `PODBOX_PATH_MAP` (`cont=host;…`). Pairs
/// whose paths contain a separator or control character are skipped: the
/// guest parser splits on `;`/`=`, and a path that cannot be represented
/// safely simply stays unmapped (OSC 7 then reports the container path).
fn format_podbox_path_map(mounts: &[(PathBuf, PathBuf)]) -> String {
    fn representable(s: &str) -> bool {
        !s.is_empty()
            && !s
                .chars()
                .any(|c| matches!(c, ';' | '=' | '\n' | '\r' | '\0'))
    }
    mounts
        .iter()
        .filter_map(|(host, container)| {
            let host = host.to_string_lossy();
            let container = container.to_string_lossy();
            if representable(&host) && representable(&container) {
                Some(format!("{container}={host}"))
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Forward the invoking terminal's identity into a `podman exec` session.
///
/// Podman's `-t` otherwise supplies `TERM=xterm`, which silently downgrades
/// colour and hides vendor-specific capabilities. Explicit `-e` values and
/// `[container.env]` entries win; socket-bearing variables stay on the host.
///
/// Spec 09 additions (pure env data, no pty interposition): when
/// `[integration.terminal].osc` is non-empty, `PODBOX_TERMINAL_OSC` names
/// the guest snippet features plus `PODBOX_HOST_NAME` (the real host
/// hostname for OSC 7); when `path_map` is `auto`, `PODBOX_PATH_MAP`
/// carries the shared `mount_map` pairs. Old guests ignore both.
pub(super) fn append_terminal_env(exec: &mut PodmanExec, config: &Config, explicit: &[String]) {
    for key in podbox::protocol::TERMINAL_ENV_KEYS {
        if env_key_taken(config, explicit, key) {
            continue;
        }
        let Ok(value) = std::env::var(key) else {
            continue;
        };
        if value.is_empty() || value.chars().any(|c| matches!(c, '\0' | '\n' | '\r')) {
            continue;
        }
        exec.env(*key, value);
    }

    let terminal = &config.integration.terminal;
    if !terminal.osc.is_empty() && !env_key_taken(config, explicit, "PODBOX_TERMINAL_OSC") {
        exec.env("PODBOX_TERMINAL_OSC", terminal.env_tokens().join(","));
        if !env_key_taken(config, explicit, "PODBOX_HOST_NAME")
            && let Some(host) = host_hostname()
        {
            exec.env("PODBOX_HOST_NAME", host);
        }
    }
    if !matches!(terminal.path_map, podbox::config::TerminalPathMap::Off)
        && !env_key_taken(config, explicit, "PODBOX_PATH_MAP")
        && let Ok(host_env) = podbox::env::resolve()
    {
        let home_in_container = if host_env.username == "root" {
            "/root".to_string()
        } else {
            format!("/home/{}", host_env.username)
        };
        let xdg = podbox::xdg::resolve(&config.integration.xdg_dirs).ok();
        let mounts = super::super::context::mount_map(config, &home_in_container, xdg.as_ref());
        let path_map = format_podbox_path_map(&mounts);
        if !path_map.is_empty() {
            exec.env("PODBOX_PATH_MAP", path_map);
        }
    }
}

/// Render a `podman`/`journalctl` argv for dry-run output.
pub(in crate::commands) fn args_to_string(args: &[OsString]) -> String {
    args.iter()
        .map(|a| a.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{
        PathStamp, append_env_args, format_podbox_path_map, path_stamp_is_current,
        path_stamp_path_from, valid_hostname,
    };
    use std::path::PathBuf;

    #[test]
    fn podbox_path_map_joins_pairs_and_skips_unrepresentable_paths() {
        let mounts = vec![
            (
                PathBuf::from("/home/user/containers/dev"),
                PathBuf::from("/home/user"),
            ),
            (PathBuf::from("/srv/work"), PathBuf::from("/work")),
            // A `;` in a host path would corrupt the guest-side split.
            (PathBuf::from("/srv/a;b"), PathBuf::from("/evil")),
            (PathBuf::from("/srv/eq"), PathBuf::from("/a=b")),
        ];
        assert_eq!(
            format_podbox_path_map(&mounts),
            "/home/user=/home/user/containers/dev;/work=/srv/work"
        );
        assert_eq!(format_podbox_path_map(&[]), "");
    }

    #[test]
    fn hostnames_must_be_plain_labels() {
        assert!(valid_hostname("my-host"));
        assert!(valid_hostname("host.example.com"));
        assert!(!valid_hostname(""));
        assert!(!valid_hostname("a;b"));
        assert!(!valid_hostname("a b"));
        assert!(!valid_hostname("a\nb"));
        assert!(!valid_hostname(&"x".repeat(254)));
    }

    #[test]
    fn validates_explicit_environment_overrides() {
        let mut exec = podbox::process::PodmanExec::new("dev");
        assert!(append_env_args(&mut exec, &["TOKEN=a=b".into()]).is_ok());
        assert_eq!(
            exec.to_argv()[2].to_string_lossy(),
            "--env=TOKEN=a=b",
            "explicit env renders in place, value '=' intact"
        );
        let mut exec = podbox::process::PodmanExec::new("dev");
        assert!(append_env_args(&mut exec, &["BAD-NAME=x".into()]).is_err());
        assert!(append_env_args(&mut exec, &["MISSING_VALUE".into()]).is_err());
    }

    fn stamp(id: &str, started: Option<&str>) -> PathStamp {
        PathStamp {
            container_id: id.to_string(),
            started_at: started.map(str::to_string),
            path: "/usr/bin:/bin".to_string(),
        }
    }

    #[test]
    fn path_stamp_is_reused_only_for_the_same_container_run() {
        let s = stamp("abc123", Some("2026-01-01T00:00:00Z"));
        assert!(path_stamp_is_current(
            &s,
            Some("abc123"),
            Some("2026-01-01T00:00:00Z")
        ));
        // Recreated container: same name, new id.
        assert!(!path_stamp_is_current(
            &s,
            Some("def456"),
            Some("2026-01-01T00:00:00Z")
        ));
        // Restarted container: same id, new start time — the daemon
        // re-ran and may have resolved a different PATH.
        assert!(!path_stamp_is_current(
            &s,
            Some("abc123"),
            Some("2026-01-02T00:00:00Z")
        ));
        // Unknown facts prove nothing, even when they "match" a stamp
        // recorded without a start time.
        assert!(!path_stamp_is_current(
            &s,
            None,
            Some("2026-01-01T00:00:00Z")
        ));
        assert!(!path_stamp_is_current(&s, Some("abc123"), None));
        assert!(!path_stamp_is_current(
            &stamp("abc123", None),
            Some("abc123"),
            None
        ));
        assert!(!path_stamp_is_current(
            &s,
            Some(""),
            Some("2026-01-01T00:00:00Z")
        ));
    }

    #[test]
    fn path_stamp_path_fallbacks_are_absolute_never_literal_tilde() {
        assert_eq!(
            path_stamp_path_from(
                Some(PathBuf::from("/run/user/1000/state")),
                Some(PathBuf::from("/home/user")),
                "work",
            ),
            PathBuf::from("/run/user/1000/state/podbox/work/path.json")
        );
        // `state_dir()` is None on macOS / with $HOME unset: derive from
        // $HOME rather than a literal `~` relative to the CWD.
        assert_eq!(
            path_stamp_path_from(None, Some(PathBuf::from("/home/user")), "work"),
            PathBuf::from("/home/user/.local/state/podbox/work/path.json")
        );
        let neither = path_stamp_path_from(None, None, "work");
        assert_eq!(
            neither,
            PathBuf::from("/root/.local/state/podbox/work/path.json")
        );
        assert!(neither.is_absolute());
    }
}
