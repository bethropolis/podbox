//! Host→container git identity bridge.
//!
//! Bridges the host's git identity into the container for repository
//! paths podbox shares, without baking credentials in: one exec probes
//! the container's git state, missing `safe.directory` entries are added
//! in a second batch exec, and unset `user.name`/`user.email` come across
//! as `--env=GIT_*` entries pushed onto the session's `PodmanExec` builder
//! (rendered before the container name, after every env pushed earlier).
//!
//! Extracted from `runtime.rs`'s enter/exec paths, which are the only users.

use std::ffi::OsString;
use std::path::PathBuf;

use podbox::config::Config;
use podbox::process::PodmanExec;
use podbox::xdg::ResolvedXdgDirs;

use super::context::RunContext;

/// Container-side git state, gathered in a single `podman exec`.
///
/// Every field used to cost its own round-trip: `git config --get-all
/// safe.directory`, `git config --get user.name`, `git config --get
/// user.email`, and a `printenv` per GIT_* key. At ~0.45s per podman call
/// that made a plain `podbox exec true` spend most of its time asking git
/// questions it already knew the answer to.
struct GitBridgeState {
    /// Whether the image actually has `git` on `PATH`.
    ///
    /// `git_identity` bridges host identity into a container that already
    /// bakes git; podbox never installs it. Without this flag a git-less image
    /// still answers the probe (the marker sections come back empty, `sh` is
    /// present), so the bridge would collect identity env for a tool that
    /// isn't installed and pay for a `safe.directory` write that cannot land.
    has_git: bool,
    safe_directories: Vec<String>,
    has_name: bool,
    has_email: bool,
    env_set: std::collections::HashSet<String>,
}

/// One exec that prints the container's whole git identity state.
///
/// Sections are delimited by `@@key` markers so values containing newlines
/// stay unambiguous. `sh` is present in every base image podbox builds for.
const GIT_PROBE: &str = r#"printf '@@git\n'; command -v git >/dev/null 2>&1 && echo yes || echo no; printf '@@safe\n'; git config --global --get-all safe.directory 2>/dev/null; printf '@@name\n'; git config --global --get user.name 2>/dev/null; printf '@@email\n'; git config --global --get user.email 2>/dev/null; printf '@@env\n'; env | grep -E '^GIT_(AUTHOR|COMMITTER)_(NAME|EMAIL)='"#;

fn podman_exec_output(name: &str, user: &str, command: &[&str]) -> Option<String> {
    let mut args: Vec<OsString> = vec!["exec".into(), "-u".into(), user.into(), name.into()];
    args.extend(command.iter().map(OsString::from));
    let output = podbox::process::run_piped("podman", &args).ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Parse [`GIT_PROBE`] output.
fn parse_git_probe(stdout: &str) -> GitBridgeState {
    let mut has_git = false;
    let mut safe_directories = Vec::new();
    let mut has_name = false;
    let mut has_email = false;
    let mut env_set = std::collections::HashSet::new();
    let mut section = String::new();

    for line in stdout.lines() {
        match line.trim_end() {
            "@@git" => section = "git".into(),
            "@@safe" => section = "safe".into(),
            "@@name" => section = "name".into(),
            "@@email" => section = "email".into(),
            "@@env" => section = "env".into(),
            _ => match section.as_str() {
                "git" => has_git = line.trim() == "yes",
                "safe" => safe_directories.push(line.to_string()),
                "name" => has_name = !line.trim().is_empty(),
                "email" => has_email = !line.trim().is_empty(),
                "env" => {
                    if let Some((key, value)) = line.split_once('=') {
                        if !value.trim().is_empty() {
                            env_set.insert(key.to_string());
                        }
                    }
                }
                _ => {}
            },
        }
    }

    GitBridgeState {
        has_git,
        safe_directories,
        has_name,
        has_email,
        env_set,
    }
}

fn probe_git_bridge(name: &str, git_user: &str) -> Option<GitBridgeState> {
    let command = podman_exec_output(name, git_user, &["sh", "-c", GIT_PROBE])?;
    Some(parse_git_probe(&command))
}

/// Add every missing `safe.directory` in one exec rather than one per path.
///
/// `git config --add` runs in a loop inside the container, so a first-time
/// `podbox enter` in a project directory costs a single round-trip instead of
/// one per mount plus the working directory.
fn add_safe_directories(name: &str, git_user: &str, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let script = "for p in \"$@\"; do git config --global --add safe.directory \"$p\"; done";
    let mut command: Vec<&str> = vec!["sh", "-c", script, "podbox-safe"];
    command.extend(paths.iter().map(String::as_str));
    // F4: the exec failing to run at all used to vanish silently. (A
    // non-zero exit inside the container still yields `Some` — the
    // probe helper is status-blind by design, shared with the probe.)
    if podman_exec_output(name, git_user, &command).is_none() {
        tracing::debug!(
            "git bridge: safe.directory exec did not run for container '{name}' ({} path(s))",
            paths.len()
        );
    }
}

/// What the last bridge sync decided, so a repeat exec can reuse it.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize, Default)]
struct GitBridgeStamp {
    /// Container id the sync ran against; a recreate invalidates it.
    container_id: String,
    /// `git_mount_paths` the sync covered.
    paths: Vec<String>,
    /// `--env=KEY=VALUE` arguments the sync decided to inject.
    identity_env: Vec<String>,
}

/// `~/.local/state/podbox/<name>/git-bridge.json`
fn git_bridge_stamp_path(name: &str) -> PathBuf {
    git_bridge_stamp_path_from(dirs::state_dir(), dirs::home_dir(), name)
}

/// Pure fallback derivation for [`git_bridge_stamp_path`], factored out so
/// tests need no environment mutation.
///
/// `dirs::state_dir()` is `None` on macOS and when `$HOME` is unset; fall
/// back to the `$HOME`-based path, then to `/root` (mirroring
/// `config::config_dir` and `env::resolve`). The result is always
/// absolute — never a literal `~`, which would be relative to the CWD and
/// create a `./~/.local/state/...` directory.
fn git_bridge_stamp_path_from(
    state: Option<PathBuf>,
    home: Option<PathBuf>,
    name: &str,
) -> PathBuf {
    state
        .unwrap_or_else(|| {
            home.unwrap_or_else(|| PathBuf::from("/root"))
                .join(".local")
                .join("state")
        })
        .join("podbox")
        .join(name)
        .join("git-bridge.json")
}

/// True when a previous run already synced exactly this container and these
/// paths, so every probe would return the same answer.
fn git_bridge_is_current(
    stamp: &GitBridgeStamp,
    container_id: Option<&str>,
    paths: &[String],
) -> bool {
    let Some(id) = container_id else {
        return false;
    };
    !id.is_empty() && stamp.container_id == id && stamp.paths == paths
}

fn read_git_bridge_stamp(name: &str) -> Option<GitBridgeStamp> {
    let raw = std::fs::read_to_string(git_bridge_stamp_path(name)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Bridge-stamp lifecycle (spec 13/SM12): `Absent → Current → Stale`
/// (a recreate or a changed mount set makes the recorded decision
/// stale and forces a re-sync). Pure classification lives in
/// [`classify_stamp`]; [`stamp_state`] is the filesystem-reading front.
#[derive(Debug, PartialEq)]
enum GitBridgeStampState {
    /// No readable stamp on disk yet.
    Absent,
    /// Stamp matches this container id and mount set: reuse it.
    Current(GitBridgeStamp),
    /// A stamp exists but no longer describes this container/paths.
    Stale,
}

/// Classify a maybe-present stamp against the current container/paths.
fn classify_stamp(
    stamp: Option<GitBridgeStamp>,
    container_id: Option<&str>,
    paths: &[String],
) -> GitBridgeStampState {
    match stamp {
        None => GitBridgeStampState::Absent,
        Some(stamp) if git_bridge_is_current(&stamp, container_id, paths) => {
            GitBridgeStampState::Current(stamp)
        }
        Some(_) => GitBridgeStampState::Stale,
    }
}

/// The stamp state for `name` against the current container/paths.
fn stamp_state(name: &str, container_id: Option<&str>, paths: &[String]) -> GitBridgeStampState {
    classify_stamp(read_git_bridge_stamp(name), container_id, paths)
}

fn write_git_bridge_stamp(name: &str, stamp: &GitBridgeStamp) {
    let path = git_bridge_stamp_path(name);
    let Some(parent) = path.parent() else {
        tracing::debug!("git bridge: stamp path {} has no parent", path.display());
        return;
    };
    if let Err(err) = std::fs::create_dir_all(parent) {
        tracing::debug!(
            "git bridge: cannot create stamp dir {}: {err}",
            parent.display()
        );
        return;
    }
    match serde_json::to_string(stamp) {
        Ok(json) => {
            if let Err(err) = podbox::fsutil::write_atomic(&path, json.as_bytes()) {
                tracing::debug!(
                    "git bridge: stamp write to {} failed: {err}",
                    path.display()
                );
            }
        }
        Err(err) => {
            tracing::debug!("git bridge: stamp serialisation failed: {err}");
        }
    }
}

fn git_mount_paths(
    config: &Config,
    xdg: &ResolvedXdgDirs,
    here: Option<&str>,
    name: &str,
) -> Vec<String> {
    let home = format!("/home/{name}");
    let mut paths = Vec::new();
    for mount in &config.container.mounts.extra {
        if let Some(spec) = podbox::config::MountSpec::parse(mount) {
            paths.push(spec.container);
        }
    }
    for (dir, child) in [
        (&xdg.documents, "Documents"),
        (&xdg.downloads, "Downloads"),
        (&xdg.pictures, "Pictures"),
        (&xdg.music, "Music"),
        (&xdg.videos, "Videos"),
        (&xdg.desktop, "Desktop"),
        (&xdg.projects, "Projects"),
    ] {
        if dir.is_some() {
            paths.push(format!("{home}/{child}"));
        }
    }
    if let Some(path) = here {
        paths.push(path.to_string());
    }
    paths.sort();
    paths.dedup();
    paths
}

/// Push bridged identity env onto the session exec builder.
///
/// Entries are stored (in the stamp, and produced by
/// [`preview_identity_env`]/[`sync_git_bridge`]) as `--env=KEY=VALUE`
/// strings; parsing each back to its pair and pushing it through
/// [`PodmanExec::env`] renders the identical flag, in the identical
/// position — after every env pushed earlier, immediately before the
/// container-name slot the builder reserves structurally. No argv search
/// is involved, so a user or command argument equal to the container name
/// cannot misplace the flags (the two bugs the old splice guarded by
/// carrying a remembered index).
fn push_identity_env(exec: &mut PodmanExec, identity_env: &[String]) {
    for entry in identity_env {
        match entry
            .strip_prefix("--env=")
            .and_then(|rest| rest.split_once('='))
        {
            Some((key, value)) => {
                exec.env(key, value);
            }
            None => {
                // Machine-written entries always carry `KEY=VALUE`; a
                // malformed one is a hand-edited stamp. Skip it rather
                // than splice a bogus flag into the argv.
                tracing::debug!("git bridge: skipping malformed identity env entry '{entry}'");
            }
        }
    }
}

fn prepare_git_bridge(
    ctx: RunContext<'_>,
    git_user: &str,
    here: Option<&str>,
    exec: &mut PodmanExec,
) {
    let RunContext {
        config,
        env,
        name,
        xdg,
        env_overrides: explicit,
        dry_run,
    } = ctx;
    if !config.integration.git_identity {
        return;
    }
    if dry_run {
        // Preview the identity env from host git config only: no podman
        // probes, stamps or `safe.directory` writes.
        let identity_env = preview_identity_env(config, explicit);
        push_identity_env(exec, &identity_env);
        return;
    }
    let paths = git_mount_paths(config, xdg, here, &env.username);
    let container_id = podbox::podman::seen_container_id(name);

    // Fast path: the container has not been recreated and the mount set is
    // unchanged, so the recorded decision is still valid. This is what keeps a
    // warm `podbox exec` down to the exec itself.
    let identity_env: Vec<String> = match stamp_state(name, container_id.as_deref(), &paths) {
        GitBridgeStampState::Current(stamp) => stamp.identity_env,
        GitBridgeStampState::Absent | GitBridgeStampState::Stale => {
            let identity_env = sync_git_bridge(name, git_user, &paths, config, explicit);
            write_git_bridge_stamp(
                name,
                &GitBridgeStamp {
                    container_id: container_id.clone().unwrap_or_default(),
                    paths: paths.clone(),
                    identity_env: identity_env.clone(),
                },
            );
            identity_env
        }
    };

    if identity_env.is_empty() {
        return;
    }
    push_identity_env(exec, &identity_env);
}

/// Build the identity `--env` args a real run would push, reading only
/// host git config. Used for `--dry-run` previews, where no podman probes or
/// stamps are allowed.
fn preview_identity_env(config: &Config, explicit: &[String]) -> Vec<String> {
    let explicit_keys: std::collections::HashSet<&str> = explicit
        .iter()
        .filter_map(|entry| entry.split_once('=').map(|(key, _)| key))
        .collect();
    let mut identity_env = Vec::new();
    for (git_key, env_keys) in [
        ("user.name", ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"]),
        ("user.email", ["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"]),
    ] {
        let Ok(output) = podbox::process::run_piped(
            "git",
            &podbox::process::args(&["config", "--global", "--get", git_key]),
        ) else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if value.is_empty() {
            continue;
        }
        for env_key in env_keys {
            if explicit_keys.contains(env_key) || config.container.env.values.contains_key(env_key)
            {
                continue;
            }
            identity_env.push(format!("--env={env_key}={value}"));
        }
    }
    identity_env
}

/// The original per-exec logic, with the round-trips collapsed: one probe
/// exec, at most one exec to write the missing `safe.directory` entries.
fn sync_git_bridge(
    name: &str,
    git_user: &str,
    paths: &[String],
    config: &Config,
    explicit: &[String],
) -> Vec<String> {
    let mut identity_env = Vec::new();
    let Some(state) = probe_git_bridge(name, git_user) else {
        // F4: probe exec could not run (container down, podman missing…)
        // — no identity env is bridged, but say so at debug instead of
        // silently degrading every git command in the session.
        tracing::debug!("git bridge: probe exec did not run for container '{name}'");
        return identity_env;
    };
    // No git in the image: there is nothing to bridge. Bail before the
    // `safe.directory` write (which would fail silently) and before reading
    // the host identity, rather than injecting GIT_* env for a tool that
    // isn't installed.
    if !state.has_git {
        return identity_env;
    }

    let missing: Vec<String> = paths
        .iter()
        .filter(|path| !state.safe_directories.contains(path))
        .cloned()
        .collect();
    add_safe_directories(name, git_user, &missing);

    let explicit_keys: std::collections::HashSet<&str> = explicit
        .iter()
        .filter_map(|entry| entry.split_once('=').map(|(key, _)| key))
        .collect();
    for (configured, git_key, env_keys) in [
        (
            state.has_name,
            "user.name",
            ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"],
        ),
        (
            state.has_email,
            "user.email",
            ["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"],
        ),
    ] {
        if configured {
            continue;
        }
        let Ok(output) = podbox::process::run_piped(
            "git",
            &podbox::process::args(&["config", "--global", "--get", git_key]),
        ) else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if value.is_empty() {
            continue;
        }
        for env_key in env_keys {
            let configured_env = state.env_set.contains(env_key);
            let forwarded = std::env::var_os(env_key).is_some()
                && config.container.env.forward.iter().any(|pattern| {
                    pattern
                        .strip_suffix('*')
                        .map_or(pattern == env_key, |prefix| env_key.starts_with(prefix))
                });
            if forwarded
                || configured_env
                || explicit_keys.contains(env_key)
                || config.container.env.values.contains_key(env_key)
            {
                continue;
            }
            identity_env.push(format!("--env={env_key}={value}"));
        }
    }
    identity_env
}

/// Wire the bridge into the session exec for an enter/exec/run session.
pub(super) fn prepare(
    ctx: RunContext<'_>,
    git_user: &str,
    here: Option<&str>,
    exec: &mut PodmanExec,
) {
    prepare_git_bridge(ctx, git_user, here, exec);
}

#[cfg(test)]
mod tests {
    use super::{
        GitBridgeStamp, git_bridge_is_current, git_bridge_stamp_path_from, parse_git_probe,
        push_identity_env,
    };
    use podbox::process::PodmanExec;
    use std::path::PathBuf;
    #[test]
    fn stamp_path_fallbacks_are_absolute_never_literal_tilde() {
        assert_eq!(
            git_bridge_stamp_path_from(
                Some(PathBuf::from("/run/user/1000/state")),
                Some(PathBuf::from("/home/user")),
                "work",
            ),
            PathBuf::from("/run/user/1000/state/podbox/work/git-bridge.json")
        );
        // `state_dir()` is None on macOS / with $HOME unset: derive from
        // $HOME rather than a literal `~` relative to the CWD.
        assert_eq!(
            git_bridge_stamp_path_from(None, Some(PathBuf::from("/home/user")), "work"),
            PathBuf::from("/home/user/.local/state/podbox/work/git-bridge.json")
        );
        let neither = git_bridge_stamp_path_from(None, None, "work");
        assert_eq!(
            neither,
            PathBuf::from("/root/.local/state/podbox/work/git-bridge.json")
        );
        assert!(neither.is_absolute());
    }

    #[test]
    fn probe_reads_sections() {
        let state = parse_git_probe(
            "@@git\nyes\n@@safe\n/home/user\n/home/user/Projects\n@@name\nbet\n@@email\n\n@@env\n\
             GIT_AUTHOR_NAME=bet\nGIT_COMMITTER_NAME=\nGIT_AUTHOR_EMAIL=bet@host\n",
        );
        assert!(state.has_git);
        assert_eq!(
            state.safe_directories,
            ["/home/user", "/home/user/Projects"]
        );
        assert!(state.has_name);
        assert!(!state.has_email, "empty user.email counts as unset");
        assert!(state.env_set.contains("GIT_AUTHOR_NAME"));
        assert!(!state.env_set.contains("GIT_COMMITTER_NAME"));
        assert!(state.env_set.contains("GIT_AUTHOR_EMAIL"));
    }

    #[test]
    fn probe_reports_a_missing_git() {
        // An image without git still runs `sh`, so the probe succeeds and
        // comes back with empty sections. The bridge has to notice that the
        // absence of `@@git` / "no" means there is nothing to bridge.
        let state = parse_git_probe("@@git\nno\n@@safe\n@@name\n@@email\n@@env\n");
        assert!(!state.has_git);
        assert!(state.safe_directories.is_empty());
        assert!(!state.has_name);
        assert!(!state.has_email);
        assert!(state.env_set.is_empty());
    }

    #[test]
    fn probe_treats_a_missing_git_marker_as_no_git() {
        // Defensive: never collect identity env on the strength of a probe
        // that did not report git at all.
        let state = parse_git_probe("@@safe\n/home/user\n");
        assert!(!state.has_git);
    }

    #[test]
    fn probe_handles_empty_output() {
        // A container without git configured still has to parse.
        let state = parse_git_probe("");
        assert!(!state.has_git);
        assert!(state.safe_directories.is_empty());
        assert!(!state.has_name);
        assert!(!state.has_email);
        assert!(state.env_set.is_empty());
    }

    #[test]
    fn probe_keeps_paths_with_spaces() {
        let state = parse_git_probe("@@git\nyes\n@@safe\n/home/user/My Projects\n@@name\n");
        assert!(state.has_git);
        assert_eq!(state.safe_directories, ["/home/user/My Projects"]);
    }

    fn stamp(id: &str, paths: &[&str]) -> GitBridgeStamp {
        GitBridgeStamp {
            container_id: id.to_string(),
            paths: paths.iter().map(|p| (*p).to_string()).collect(),
            identity_env: vec!["--env=GIT_AUTHOR_NAME=bet".to_string()],
        }
    }

    #[test]
    fn stamp_is_reused_for_the_same_container_and_paths() {
        let s = stamp("abc123", &["/home/user"]);
        assert!(git_bridge_is_current(
            &s,
            Some("abc123"),
            &["/home/user".into()]
        ));
    }

    #[test]
    fn stamp_is_invalidated_by_recreate_and_new_paths() {
        let s = stamp("abc123", &["/home/user"]);
        // Recreated container: same name, new id.
        assert!(!git_bridge_is_current(
            &s,
            Some("def456"),
            &["/home/user".into()]
        ));
        // Entering a new working directory adds a safe.directory path.
        assert!(!git_bridge_is_current(
            &s,
            Some("abc123"),
            &["/home/user".into(), "/home/user/Projects".into()]
        ));
        // No id recorded (podman could not be queried): must re-probe.
        assert!(!git_bridge_is_current(&s, None, &["/home/user".into()]));
        assert!(!git_bridge_is_current(&s, Some(""), &["/home/user".into()]));
    }

    #[test]
    fn stamp_state_classifies_absent_current_and_stale() {
        use super::{GitBridgeStampState, classify_stamp};
        let paths = ["/home/user".to_string()];
        assert_eq!(
            classify_stamp(None, Some("abc123"), &paths),
            GitBridgeStampState::Absent
        );
        let current = stamp("abc123", &["/home/user"]);
        assert_eq!(
            classify_stamp(Some(current.clone()), Some("abc123"), &paths),
            GitBridgeStampState::Current(current)
        );
        // Recreated container: same stamp, new id ⇒ stale.
        assert_eq!(
            classify_stamp(
                Some(stamp("abc123", &["/home/user"])),
                Some("def456"),
                &paths
            ),
            GitBridgeStampState::Stale
        );
        // Changed mount set ⇒ stale; unknown id ⇒ stale (must re-probe).
        assert_eq!(
            classify_stamp(
                Some(stamp("abc123", &["/home/user"])),
                Some("abc123"),
                &["/home/user".to_string(), "/home/user/Projects".to_string()]
            ),
            GitBridgeStampState::Stale
        );
        assert_eq!(
            classify_stamp(Some(stamp("abc123", &["/home/user"])), None, &paths),
            GitBridgeStampState::Stale
        );
    }

    fn rendered(exec: &PodmanExec) -> Vec<String> {
        exec.to_argv()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn identity_injection_survives_user_equal_to_name() {
        // `podman exec -u dev dev sh` with user == container name: a
        // first-match search lands on the `-u` value and corrupts argv.
        // The builder's name slot is structural, so injection cannot move.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("dev").arg("sh");
        push_identity_env(&mut exec, &["--env=GIT_AUTHOR_NAME=x".to_string()]);
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "dev",
                "--env=GIT_AUTHOR_NAME=x",
                "dev",
                "sh"
            ]
        );
    }

    #[test]
    fn identity_injection_survives_command_equal_to_name() {
        // `podman exec -u user dev dev`: a last-match search lands on the
        // command and puts podman flags after the container name.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).user("user").arg("dev");
        push_identity_env(&mut exec, &["--env=GIT_AUTHOR_NAME=x".to_string()]);
        assert_eq!(
            rendered(&exec),
            [
                "exec",
                "-it",
                "-u",
                "user",
                "--env=GIT_AUTHOR_NAME=x",
                "dev",
                "dev"
            ]
        );
    }

    #[test]
    fn identity_injection_skips_malformed_entries() {
        // Stamp entries are machine-written `--env=KEY=VALUE`; a malformed
        // (hand-edited) one is skipped, never spliced in as a bogus flag.
        let mut exec = PodmanExec::new("dev");
        exec.tty(true).arg("sh");
        push_identity_env(
            &mut exec,
            &[
                "bogus".to_string(),
                "--env=NO_VALUE".to_string(),
                "--env=GIT_AUTHOR_NAME=x=y".to_string(),
            ],
        );
        assert_eq!(
            rendered(&exec),
            ["exec", "-it", "--env=GIT_AUTHOR_NAME=x=y", "dev", "sh"]
        );
    }
}
