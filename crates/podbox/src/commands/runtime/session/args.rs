//! `podman exec` argv and environment construction for runtime sessions.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;

use crate::config::Config;
use crate::process::PodmanExec;
use crate::protocol::sysutil::{
    extract_probed_path, is_fish_shell, is_valid_path, path_env_fingerprint, path_probe_command,
};

const GUEST_PATH_CACHE_MAX_BYTES: u64 = 64 * 1024;
const REFRESH_PATH_TIMEOUT: Duration = Duration::from_secs(20);
const SHELL_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const GUEST_BIN_PATH: &str = "/usr/local/bin/podbox-guest";

/// Host-side cache of the container PATH.
///
/// Keyed to the exact container run and to the shell/tool-manager state
/// that produced the PATH: a restart/recreate changes `container_id` /
/// `StartedAt`, while a `mise use`, shell rc edit, or dotfiles sync
/// changes the home fingerprint. Any mismatch forces a refresh.
#[derive(serde::Deserialize, serde::Serialize, Default)]
struct PathStamp {
    /// Container id the PATH was read from; a recreate invalidates it.
    container_id: String,
    /// `StartedAt` of that container run; a restart invalidates it.
    /// `None` in the JSON when the inspect carried no start time — such
    /// a stamp never validates (see [`path_stamp_is_current`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    /// Configured shell that produced this stamp.
    #[serde(default)]
    shell: String,
    /// [`path_env_fingerprint`] of the container home when stamped.
    #[serde(default)]
    fingerprint: String,
    /// The resolved container PATH.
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

/// True when `stamp` was recorded for exactly this container run, shell,
/// and shell/tool-manager fingerprint.
fn path_stamp_is_current(
    stamp: &PathStamp,
    container_id: Option<&str>,
    started_at: Option<&str>,
    shell: &str,
    fingerprint: &str,
) -> bool {
    let (Some(id), Some(started)) = (container_id, started_at) else {
        return false;
    };
    !id.is_empty()
        && !started.is_empty()
        && is_valid_path(&stamp.path)
        && stamp.container_id == id
        && stamp.started_at.as_deref() == Some(started)
        && stamp.shell == shell
        && stamp.fingerprint == fingerprint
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
        drop(crate::fsutil::write_atomic(&path, json.as_bytes())); // best effort: PATH cache stamp; a failed write only means the next warm start re-reads via exec
    }
}

/// Shell identity the guest sees in `$SHELL` (effective config env), used
/// to validate both the host stamp and the guest's v3 cache.
fn expected_user_shell(config: &Config) -> String {
    config
        .container
        .effective_env()
        .get("SHELL")
        .cloned()
        .unwrap_or_else(|| config.container.shell.clone())
}

fn write_stamp_if_known(
    name: &str,
    facts: &Option<(String, Option<String>)>,
    shell: &str,
    fingerprint: &str,
    path: &str,
) {
    if let Some((id, Some(started))) = facts {
        write_path_stamp(
            name,
            &PathStamp {
                container_id: id.clone(),
                started_at: Some(started.clone()),
                shell: shell.to_string(),
                fingerprint: fingerprint.to_string(),
                path: path.to_string(),
            },
        );
    }
}

fn guest_path_cache_file(home: &Path) -> PathBuf {
    home.join(".cache/podbox/path")
}

/// Parse and validate a guest v3 cache file on the host side. The cache
/// lives in a container-writable home, so every payload is bounded and
/// checked with the shared [`is_valid_path`] before it can reach argv.
fn parse_guest_path_cache(content: &str, shell: &str, fingerprint: &str) -> Option<String> {
    let mut lines = content.lines();
    let (
        Some(format),
        Some(version),
        Some(cached_shell),
        Some(cached_fp),
        Some(timestamp),
        Some(path),
    ) = (
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
    )
    else {
        return None;
    };
    if lines.next().is_some()
        || format != "3"
        || version.is_empty()
        || version.chars().any(char::is_control)
        || cached_shell != shell
        || cached_fp != fingerprint
        || timestamp.parse::<u64>().is_err()
        || !is_valid_path(path)
    {
        return None;
    }
    Some(path.to_string())
}

fn read_guest_path_cache(home: &Path, shell: &str, fingerprint: &str) -> Option<String> {
    let file = guest_path_cache_file(home);
    let meta = std::fs::metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > GUEST_PATH_CACHE_MAX_BYTES {
        return None;
    }
    let content = std::fs::read_to_string(file).ok()?;
    parse_guest_path_cache(&content, shell, fingerprint)
}

/// Ask the guest for a synchronous primary-shell refresh (updates its
/// `/run/podbox/path` and v3 cache, prints the PATH on stdout).
fn refresh_path_via_guest(name: &str) -> Option<String> {
    let mut exec = PodmanExec::new(name);
    exec.user("0").arg(GUEST_BIN_PATH).arg("--refresh-path");
    let output =
        crate::process::run_piped_timeout("podman", &exec.to_argv(), REFRESH_PATH_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    let resolved = String::from_utf8(output.stdout).ok()?;
    let path = resolved.trim();
    is_valid_path(path).then(|| path.to_string())
}

/// Backward-compatible shell probe for guests that predate `--refresh-path`.
fn probe_path_via_shell(name: &str, user: &str, shell: &str) -> Option<String> {
    let probe = path_probe_command(is_fish_shell(Path::new(shell)));
    let mut exec = PodmanExec::new(name);
    exec.user(user).arg(shell).arg("-lc").arg(probe.as_str());
    let output =
        crate::process::run_piped_timeout("podman", &exec.to_argv(), SHELL_PROBE_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8(output.stdout).ok()?;
    extract_probed_path(&stdout).map(str::to_string)
}

/// Force a refresh for `name` and stamp it when the container facts are
/// known. Shared by session Tier 3 and `doctor --fix`.
pub(crate) fn refresh_user_path(config: &Config, name: &str, user: &str) -> Option<String> {
    let shell = expected_user_shell(config);
    let fingerprint = path_env_fingerprint(&config.container.home);
    let path = refresh_path_via_guest(name).or_else(|| probe_path_via_shell(name, user, &shell))?;
    let facts = crate::podman::seen_container_facts(name);
    write_stamp_if_known(name, &facts, &shell, &fingerprint, &path);
    Some(path)
}

/// Last-resort read of `/run/podbox/path` (old guests, probe failures).
/// Deliberately never stamped: a stale fallback value must not be trusted
/// for the rest of the fingerprint window.
fn read_runtime_path_file(name: &str) -> Option<String> {
    let args = crate::process::args(&["exec", name, "cat", "/run/podbox/path"]);
    let output =
        crate::process::run_piped_timeout("podman", &args, Duration::from_secs(10)).ok()?;
    if !output.status.success() {
        tracing::debug!(
            "user PATH: cat /run/podbox/path in '{name}' exited {}; using default PATH",
            output.status
        );
        return None;
    }
    let resolved = String::from_utf8(output.stdout).ok()?;
    let path = resolved.trim();
    if !is_valid_path(path) {
        tracing::debug!("user PATH: invalid PATH from '{name}'; using default PATH");
        return None;
    }
    Some(path.to_string())
}

/// Read the user's resolved PATH with three tiers:
/// 1. host stamp matching container run + shell + fingerprint (<0.3 ms),
/// 2. direct host read of the guest v3 cache validated locally (0 execs),
/// 3. one `podbox-guest --refresh-path` (with old-guest fallback).
///
/// Returns `None` when no valid cached value exists and probing fails,
/// leaving the Quadlet default PATH in place.
fn read_user_path(config: &Config, name: &str, user: &str) -> Option<String> {
    let shell = expected_user_shell(config);
    let fingerprint = path_env_fingerprint(&config.container.home);
    let facts = crate::podman::seen_container_facts(name);
    let (stamp_id, stamp_started) = match &facts {
        Some((id, started)) => (Some(id.as_str()), started.as_deref()),
        None => (None, None),
    };
    if let Some(stamp) = read_path_stamp(name)
        && path_stamp_is_current(&stamp, stamp_id, stamp_started, &shell, &fingerprint)
    {
        return Some(stamp.path);
    }
    if let Some(path) = read_guest_path_cache(&config.container.home, &shell, &fingerprint) {
        write_stamp_if_known(name, &facts, &shell, &fingerprint, &path);
        return Some(path);
    }
    if let Some(path) = refresh_user_path(config, name, user) {
        return Some(path);
    }
    read_runtime_path_file(name)
}

/// Remove the host PATH stamp for `name` (best effort; absent is fine).
fn remove_stamp_file(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::debug!("could not remove PATH stamp {}: {e}", path.display()),
    }
}

/// Invalidate the host PATH stamp after a host-side mutation that may have
/// changed the container PATH through a mechanism the fingerprint cannot
/// see (provision steps, dotfiles, export bin).
pub(crate) fn invalidate_path_stamp(name: &str) {
    remove_stamp_file(&path_stamp_path(name));
}

/// Push `--env=PATH=<container path>` onto the session exec.
///
/// Read after the box is running: the guest daemon only writes
/// `/run/podbox/path` once it is up, so reading before `ensure_running`
/// misses it on every cold start and the session falls back to the Quadlet
/// default PATH. The builder renders env entries after every earlier push
/// and before the container name, so this lands exactly where the old
/// splice-at-name put it. Dry-run sessions never call this.
pub(super) fn apply_user_path(config: &Config, name: &str, user: &str, exec: &mut PodmanExec) {
    if let Some(path) = read_user_path(config, name, user) {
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
            || crate::protocol::TERMINAL_ENV_KEYS.contains(&key.as_str())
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
    for key in crate::protocol::TERMINAL_ENV_KEYS {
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
    if !matches!(terminal.path_map, crate::config::TerminalPathMap::Off)
        && !env_key_taken(config, explicit, "PODBOX_PATH_MAP")
        && let Ok(host_env) = crate::env::resolve()
    {
        let home_in_container = if host_env.username == "root" {
            "/root".to_string()
        } else {
            format!("/home/{}", host_env.username)
        };
        let xdg = crate::xdg::resolve(&config.integration.xdg_dirs).ok();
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
        PathStamp, append_env_args, format_podbox_path_map, parse_guest_path_cache,
        path_stamp_is_current, path_stamp_path_from, read_guest_path_cache, remove_stamp_file,
        valid_hostname,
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
        let mut exec = crate::process::PodmanExec::new("dev");
        assert!(append_env_args(&mut exec, &["TOKEN=a=b".into()]).is_ok());
        assert_eq!(
            exec.to_argv()[2].to_string_lossy(),
            "--env=TOKEN=a=b",
            "explicit env renders in place, value '=' intact"
        );
        let mut exec = crate::process::PodmanExec::new("dev");
        assert!(append_env_args(&mut exec, &["BAD-NAME=x".into()]).is_err());
        assert!(append_env_args(&mut exec, &["MISSING_VALUE".into()]).is_err());
    }

    fn stamp(id: &str, started: Option<&str>) -> PathStamp {
        PathStamp {
            container_id: id.to_string(),
            started_at: started.map(str::to_string),
            shell: "/usr/bin/fish".to_string(),
            fingerprint: "fp-a".to_string(),
            path: "/usr/bin:/bin".to_string(),
        }
    }

    #[test]
    fn path_stamp_is_reused_only_for_the_same_container_run_shell_and_fingerprint() {
        let s = stamp("abc123", Some("2026-01-01T00:00:00Z"));
        let current = |stamp: &PathStamp, id, started, shell, fp| {
            path_stamp_is_current(stamp, id, started, shell, fp)
        };
        assert!(current(
            &s,
            Some("abc123"),
            Some("2026-01-01T00:00:00Z"),
            "/usr/bin/fish",
            "fp-a"
        ));
        // Recreated container: same name, new id.
        assert!(!current(
            &s,
            Some("def456"),
            Some("2026-01-01T00:00:00Z"),
            "/usr/bin/fish",
            "fp-a"
        ));
        // Restarted container: same id, new start time — the daemon
        // re-ran and may have resolved a different PATH.
        assert!(!current(
            &s,
            Some("abc123"),
            Some("2026-01-02T00:00:00Z"),
            "/usr/bin/fish",
            "fp-a"
        ));
        // Shell or home fingerprint changed (mise/shell config edit).
        assert!(!current(
            &s,
            Some("abc123"),
            Some("2026-01-01T00:00:00Z"),
            "/bin/bash",
            "fp-a"
        ));
        assert!(!current(
            &s,
            Some("abc123"),
            Some("2026-01-01T00:00:00Z"),
            "/usr/bin/fish",
            "fp-b"
        ));
        // Unknown facts prove nothing, even when they "match" a stamp
        // recorded without a start time.
        assert!(!current(
            &s,
            None,
            Some("2026-01-01T00:00:00Z"),
            "/usr/bin/fish",
            "fp-a"
        ));
        assert!(!current(&s, Some("abc123"), None, "/usr/bin/fish", "fp-a"));
        assert!(!current(
            &stamp("abc123", None),
            Some("abc123"),
            None,
            "/usr/bin/fish",
            "fp-a"
        ));
        assert!(!current(
            &s,
            Some(""),
            Some("2026-01-01T00:00:00Z"),
            "/usr/bin/fish",
            "fp-a"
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

    #[test]
    fn guest_path_cache_validation_rejects_malformed_or_unsafe_payloads() {
        let valid = "3\n0.10.0\n/usr/bin/fish\nfp-a\n1700000000\n/usr/bin:/bin\n";
        assert_eq!(
            parse_guest_path_cache(valid, "/usr/bin/fish", "fp-a"),
            Some("/usr/bin:/bin".to_string())
        );
        // Different fingerprint or shell must miss.
        assert_eq!(parse_guest_path_cache(valid, "/usr/bin/fish", "fp-b"), None);
        assert_eq!(parse_guest_path_cache(valid, "/bin/bash", "fp-a"), None);
        // Old format, extra lines, invalid/control-char PATH, bad timestamp.
        assert_eq!(
            parse_guest_path_cache(
                "2\n0.10.0\n1700000000\n/usr/bin:/bin\n",
                "/usr/bin/fish",
                "fp-a"
            ),
            None
        );
        assert_eq!(
            parse_guest_path_cache(
                "3\n0.10.0\n/usr/bin/fish\nfp-a\n1700000000\n/usr/bin:/bin\nextra\n",
                "/usr/bin/fish",
                "fp-a"
            ),
            None
        );
        assert_eq!(
            parse_guest_path_cache(
                "3\n0.10.0\n/usr/bin/fish\nfp-a\n1700000000\n/usr/bin:/bin\u{1b}\n",
                "/usr/bin/fish",
                "fp-a"
            ),
            None
        );
        assert_eq!(
            parse_guest_path_cache(
                "3\n0.10.0\n/usr/bin/fish\nfp-a\nnot-a-number\n/usr/bin:/bin\n",
                "/usr/bin/fish",
                "fp-a"
            ),
            None
        );
    }

    #[test]
    fn host_reads_v3_guest_cache_directly_and_ignores_mismatches() {
        let dir = tempfile::tempdir().unwrap();
        let file = super::guest_path_cache_file(dir.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            "3\n0.10.0\n/usr/bin/fish\nfp-a\n1700000000\n/usr/local/bin:/usr/bin\n",
        )
        .unwrap();
        assert_eq!(
            read_guest_path_cache(dir.path(), "/usr/bin/fish", "fp-a"),
            Some("/usr/local/bin:/usr/bin".to_string())
        );
        assert_eq!(
            read_guest_path_cache(dir.path(), "/usr/bin/fish", "fp-b"),
            None
        );
        // A symlink to a file works too, but directories are rejected.
        assert_eq!(
            read_guest_path_cache(&dir.path().join("missing"), "/usr/bin/fish", "fp-a"),
            None
        );
    }

    #[test]
    fn removing_a_stamp_is_best_effort_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("path.json");
        std::fs::write(&file, "{}").unwrap();
        remove_stamp_file(&file);
        assert!(!file.exists());
        remove_stamp_file(&file);
    }
}
