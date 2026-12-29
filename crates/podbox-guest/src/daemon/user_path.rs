use std::collections::HashSet;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use podbox_protocol::sysutil::{
    PATH_VALUE_MAX_LEN, is_fish_shell, path_env_fingerprint, path_probe_command,
};

const RUN_PATH_FILE: &str = "/run/podbox/path";
/// Cache format version; bumped from v2 with shell + fingerprint fields.
const PATH_CACHE_FORMAT: &str = "3";
const PATH_CACHE_TTL_SECS: u64 = 24 * 3600;
const PATH_CACHE_FILE_MAX_LEN: u64 = (PATH_VALUE_MAX_LEN + 1024) as u64;
const PRIMARY_INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(6);
const PRIMARY_LOGIN_TIMEOUT: Duration = Duration::from_secs(3);
const FALLBACK_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn is_valid_path(path: &str) -> bool {
    podbox_protocol::sysutil::is_valid_path(path)
}

fn extract_probed_path(output: &str) -> Option<&str> {
    podbox_protocol::sysutil::extract_probed_path(output)
}

fn path_probe(shell: &Path) -> String {
    path_probe_command(is_fish_shell(shell))
}

fn run_command_with_timeout(mut cmd: Command, timeout: Duration) -> Option<std::process::Output> {
    let child = cmd.spawn().ok()?;
    podbox_protocol::sysutil::wait_child_timeout(child, timeout).ok()
}

/// System directories that must always be reachable even if a probe missed them.
const SYSTEM_PATH_DEFAULTS: &[&str] = &[
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
];

/// Merge probed PATH entries with the system defaults, deduplicating while
/// preserving order (probed entries first, defaults appended).
fn merge_system_path(probed: &str) -> String {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: Vec<&str> = Vec::new();
    for entry in probed
        .split(':')
        .chain(SYSTEM_PATH_DEFAULTS.iter().copied())
    {
        if entry.is_empty() {
            continue;
        }
        if seen.insert(entry) {
            out.push(entry);
        }
    }
    out.join(":")
}

/// Fast stat-only baseline PATH used to seed `/run/podbox/path` while a
/// background probe runs (and when no shell probe succeeds).
fn baseline_path(user: &str) -> String {
    let home = format!("/home/{user}");
    merge_system_path(&format!(
        "{home}/.local/bin:{home}/.cargo/bin:{home}/.local/share/mise/shims:{home}/go/bin:/run/podbox/bin"
    ))
}

fn unix_now_secs() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn path_cache_file(home: &Path) -> PathBuf {
    home.join(".cache/podbox/path")
}

/// Atomic same-directory write (temp file + rename), leaving no temp file
/// behind on failure. Concurrent readers never observe a partial payload.
fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory")
    })?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    std::fs::create_dir_all(parent)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp.{}.{seq}", std::process::id()));
    let result = std::fs::write(&tmp, content).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp); // best effort: temp-file cleanup after a failed atomic write
    }
    result
}

/// Cache outcome: fresh entries answer with zero work, stale entries seed
/// `/run` immediately while a background probe refreshes, misses probe.
#[derive(Debug, PartialEq, Eq)]
enum CacheState {
    Fresh(String),
    Stale(String),
    Miss,
}

fn classify_cache(content: &str, now_secs: u64, shell: &str, live_fp: &str) -> CacheState {
    let mut lines = content.lines();
    let (Some(format), Some(version), Some(cached_shell), Some(cached_fp), Some(stamp), Some(path)) = (
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
        lines.next(),
    ) else {
        return CacheState::Miss;
    };
    if lines.next().is_some()
        || format != PATH_CACHE_FORMAT
        || version != crate::VERSION
        || cached_shell != shell
        || !is_valid_path(path)
    {
        return CacheState::Miss;
    }
    let Ok(stamp) = stamp.parse::<u64>() else {
        return CacheState::Miss;
    };
    if cached_fp == live_fp && now_secs.saturating_sub(stamp) <= PATH_CACHE_TTL_SECS {
        CacheState::Fresh(path.to_string())
    } else {
        CacheState::Stale(path.to_string())
    }
}

fn read_path_cache(home: &Path, now_secs: u64, shell: &str, live_fp: &str) -> CacheState {
    let file = path_cache_file(home);
    let Ok(meta) = std::fs::metadata(&file) else {
        return CacheState::Miss;
    };
    if !meta.is_file() || meta.len() > PATH_CACHE_FILE_MAX_LEN {
        return CacheState::Miss;
    }
    let Ok(content) = std::fs::read_to_string(&file) else {
        return CacheState::Miss;
    };
    classify_cache(&content, now_secs, shell, live_fp)
}

/// Persist a v3 cache entry. Best-effort: failures are silent (worst case
/// is re-probing next boot), and ownership is fixed up because the daemon
/// runs as root while the home volume belongs to the user.
fn write_path_cache(
    home: &Path,
    uid: u32,
    gid: u32,
    shell: &str,
    fingerprint: &str,
    path: &str,
    now_secs: u64,
) {
    if !is_valid_path(path)
        || shell.is_empty()
        || shell.chars().any(char::is_control)
        || fingerprint.is_empty()
        || fingerprint.chars().any(char::is_control)
    {
        return;
    }
    let file = path_cache_file(home);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent); // best effort: pre-create the cache dir; the write below is best-effort too
        let _ = std::os::unix::fs::chown(parent, Some(uid), Some(gid)); // best effort: cache ownership fix; a miss only disables the PATH cache
        if let Some(cache_dir) = parent.parent() {
            let _ = std::os::unix::fs::chown(cache_dir, Some(uid), Some(gid)); // best effort: cache ownership fix; a miss only disables the PATH cache
        }
    }
    let content = format!(
        "{PATH_CACHE_FORMAT}\n{}\n{shell}\n{fingerprint}\n{now_secs}\n{path}\n",
        crate::VERSION
    );
    if write_atomic(&file, &content).is_ok() {
        let _ = std::os::unix::fs::chown(&file, Some(uid), Some(gid)); // best effort: cache ownership fix; a miss only disables the PATH cache
    }
}

/// Everything the probe needs, resolved once from the guest environment.
#[derive(Debug, Clone)]
struct ProbeContext {
    user: String,
    uid: u32,
    gid: u32,
    home: PathBuf,
    shell: String,
    run_path: PathBuf,
}

fn passwd_shell(user: &str) -> Option<String> {
    let content = std::fs::read_to_string("/etc/passwd").ok()?;
    content.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next()? == user)
            .then(|| fields.nth(5).map(str::to_string))
            .flatten()
    })
}

fn primary_shell(user: &str) -> String {
    if let Ok(shell) = std::env::var("SHELL") {
        let trimmed = shell.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    passwd_shell(user).unwrap_or_else(|| "/bin/sh".to_string())
}

impl ProbeContext {
    fn from_env() -> Option<Self> {
        let user = std::env::var("HOST_USER").ok().filter(|u| !u.is_empty())?;
        let uid = std::env::var("HOST_UID").ok()?.parse::<u32>().ok()?;
        let gid = std::env::var("HOST_GID").ok()?.parse::<u32>().ok()?;
        let shell = primary_shell(&user);
        Some(Self {
            home: PathBuf::from(format!("/home/{user}")),
            user,
            uid,
            gid,
            shell,
            run_path: PathBuf::from(RUN_PATH_FILE),
        })
    }
}

/// Where a successful PATH value came from; only a primary interactive
/// probe may be persisted to the 24h cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeSource {
    PrimaryInteractive,
    PrimaryLogin,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeOutcome {
    path: String,
    source: ProbeSource,
}

fn run_probe(ctx: &ProbeContext, shell: &Path, flag: &str, timeout: Duration) -> Option<String> {
    if !shell.exists() {
        return None;
    }
    let probe = path_probe(shell);
    let mut cmd = Command::new(shell);
    cmd.args([flag, &probe])
        .uid(ctx.uid)
        .gid(ctx.gid)
        .env("HOME", ctx.home.as_os_str())
        .env("USER", &ctx.user)
        .env("LOGNAME", &ctx.user)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = run_command_with_timeout(cmd, timeout)?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    extract_probed_path(&stdout).map(str::to_string)
}

fn probe_user_path(ctx: &ProbeContext) -> ProbeOutcome {
    let primary = Path::new(&ctx.shell);
    if let Some(path) = run_probe(ctx, primary, "-ic", PRIMARY_INTERACTIVE_TIMEOUT) {
        return ProbeOutcome {
            path,
            source: ProbeSource::PrimaryInteractive,
        };
    }
    if let Some(path) = run_probe(ctx, primary, "-lc", PRIMARY_LOGIN_TIMEOUT) {
        return ProbeOutcome {
            path,
            source: ProbeSource::PrimaryLogin,
        };
    }
    tracing::warn!(
        shell = %ctx.shell,
        "guest: primary shell PATH probe failed (interactive 6s, login 3s); using fallback"
    );
    for candidate in ["/bin/bash", "/bin/sh"] {
        let candidate_path = Path::new(candidate);
        if candidate_path == primary {
            continue;
        }
        if let Some(path) = run_probe(ctx, candidate_path, "-ic", FALLBACK_PROBE_TIMEOUT)
            .or_else(|| run_probe(ctx, candidate_path, "-lc", FALLBACK_PROBE_TIMEOUT))
        {
            return ProbeOutcome {
                path,
                source: ProbeSource::Fallback,
            };
        }
    }
    ProbeOutcome {
        path: baseline_path(&ctx.user),
        source: ProbeSource::Fallback,
    }
}

/// Publish a probe result: `/run/podbox/path` always gets the merged PATH;
/// only a primary interactive probe is persisted to the cache.
fn publish_outcome(
    ctx: &ProbeContext,
    live_fp: &str,
    now_secs: u64,
    outcome: &ProbeOutcome,
) -> String {
    let merged = merge_system_path(&outcome.path);
    if let Err(e) = write_atomic(&ctx.run_path, &merged) {
        tracing::warn!("guest: failed to write {}: {e}", ctx.run_path.display());
    }
    match outcome.source {
        ProbeSource::PrimaryInteractive => {
            write_path_cache(
                &ctx.home, ctx.uid, ctx.gid, &ctx.shell, live_fp, &merged, now_secs,
            );
        }
        ProbeSource::PrimaryLogin => {
            tracing::debug!("guest: primary login probe succeeded; not persisting cache");
        }
        ProbeSource::Fallback => {
            tracing::warn!(
                shell = %ctx.shell,
                "guest: PATH probe used a fallback shell; result not cached"
            );
        }
    }
    merged
}

fn spawn_refresh(ctx: ProbeContext) {
    let _ = std::thread::Builder::new()
        .name("podbox-path-refresh".to_string())
        .spawn(move || {
            let live_fp = path_env_fingerprint(&ctx.home);
            let outcome = probe_user_path(&ctx);
            let now = unix_now_secs().unwrap_or(0);
            let _ = publish_outcome(&ctx, &live_fp, now, &outcome);
        });
}

/// Resolve the user's full PATH at daemon startup.
///
/// Fresh cache: one `stat()` pass and an atomic `/run` write, no shell.
/// Stale cache or miss: seed `/run` immediately (old value or a fast
/// baseline) and refresh in the background so container boot never blocks
/// on shell startup. Writes `/run/podbox/path` for the host side.
pub(super) fn resolve_user_path() {
    let Some(ctx) = ProbeContext::from_env() else {
        return;
    };
    let now = unix_now_secs().unwrap_or(0);
    let live_fp = path_env_fingerprint(&ctx.home);
    match read_path_cache(&ctx.home, now, &ctx.shell, &live_fp) {
        CacheState::Fresh(path) => {
            let merged = merge_system_path(&path);
            if let Err(e) = write_atomic(&ctx.run_path, &merged) {
                tracing::warn!("guest: failed to write {}: {e}", ctx.run_path.display());
            }
        }
        CacheState::Stale(old_path) => {
            let merged = merge_system_path(&old_path);
            if let Err(e) = write_atomic(&ctx.run_path, &merged) {
                tracing::warn!("guest: failed to write {}: {e}", ctx.run_path.display());
            }
            spawn_refresh(ctx);
        }
        CacheState::Miss => {
            let baseline = baseline_path(&ctx.user);
            if let Err(e) = write_atomic(&ctx.run_path, &baseline) {
                tracing::warn!("guest: failed to write {}: {e}", ctx.run_path.display());
            }
            spawn_refresh(ctx);
        }
    }
}

/// `podbox-guest --refresh-path`: synchronous primary probe ignoring the
/// cache. Updates `/run/podbox/path` (and the cache for a primary
/// interactive probe) and prints the resolved PATH on stdout for the host.
/// Fails when only a fallback probe succeeded so the host can try its own
/// shell probe instead of caching a degraded value.
pub(super) fn refresh_user_path() -> Result<(), String> {
    let ctx = ProbeContext::from_env()
        .ok_or_else(|| "HOST_USER/HOST_UID/HOST_GID not available".to_string())?;
    let live_fp = path_env_fingerprint(&ctx.home);
    let outcome = probe_user_path(&ctx);
    if outcome.source == ProbeSource::Fallback {
        return Err(format!("primary shell '{}' PATH probe failed", ctx.shell));
    }
    let now = unix_now_secs().unwrap_or(0);
    let resolved = publish_outcome(&ctx, &live_fp, now, &outcome);
    println!("{resolved}");
    Ok(())
}

/// Extra diagnostic lines for `podbox-guest --diagnose`.
pub(super) fn diagnostic_lines() -> Vec<String> {
    let Some(ctx) = ProbeContext::from_env() else {
        return vec!["primary shell: unavailable (HOST_* env missing)".to_string()];
    };
    let live_fp = path_env_fingerprint(&ctx.home);
    let now = unix_now_secs().unwrap_or(0);
    let mut lines = vec![
        format!("primary shell: {}", ctx.shell),
        format!("PATH fingerprint (live): {live_fp}"),
    ];
    match std::fs::read_to_string(path_cache_file(&ctx.home)) {
        Ok(content) => {
            let state = classify_cache(&content, now, &ctx.shell, &live_fp);
            let mut parts = content.lines();
            let format = parts.next().unwrap_or("?");
            let version = parts.next().unwrap_or("?");
            let _shell = parts.next();
            let cached_fp = parts.next().unwrap_or("none");
            let stamp = parts.next().and_then(|s| s.parse::<u64>().ok());
            let age = stamp.map_or_else(
                || "unknown age".to_string(),
                |s| format!("{}s ago", now.saturating_sub(s)),
            );
            let state = match state {
                CacheState::Fresh(_) => "fresh",
                CacheState::Stale(_) => "stale",
                CacheState::Miss => "miss",
            };
            lines.push(format!(
                "PATH cache: format v{format}, guest {version}, {state}, cached fingerprint {cached_fp}, {age}"
            ));
        }
        Err(_) => lines.push("PATH cache: missing".to_string()),
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_probed_path_strips_motd_noise() {
        let noisy = "\x1b[100m   \x1b[m\nfastfetch art here\n__podbox_path__/usr/bin:/bin__podbox_path_end__\n";
        assert_eq!(extract_probed_path(noisy), Some("/usr/bin:/bin"));
    }

    #[test]
    fn extract_probed_path_rejects_missing_markers() {
        assert_eq!(extract_probed_path("  /usr/bin:/bin\n"), None);
    }

    #[test]
    fn extract_probed_path_empty_when_markers_empty() {
        assert_eq!(
            extract_probed_path("noise__podbox_path____podbox_path_end__tail"),
            None
        );
    }

    #[test]
    fn path_probe_fish_contains_string_join() {
        let p = path_probe(Path::new("/usr/bin/fish"));
        assert!(p.contains("string join :"));
        assert!(!p.contains("$PATH__podbox"));
        assert!(!p.contains("$PATH_"));
    }

    #[test]
    fn path_probe_bash_uses_quoted_path() {
        let p = path_probe(Path::new("/bin/bash"));
        assert!(p.contains("\"$PATH\""));
        assert!(!p.contains("$PATH__podbox"));
        assert!(!p.contains("$PATH_"));
    }

    #[test]
    fn is_valid_path_accepts_and_rejects() {
        assert!(is_valid_path("/usr/bin:/bin"));
        assert!(!is_valid_path("/a::/b"));
        assert!(!is_valid_path("/usr/bin:/bin with space"));
        assert!(!is_valid_path("/usr/bin\n:/bin"));
        assert!(!is_valid_path("relative:/bin"));
        assert!(!is_valid_path("fastfetch banner"));
    }

    fn cache_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("podbox-pathcache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_context(name: &str) -> (ProbeContext, PathBuf) {
        let root = cache_root(name);
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let ctx = ProbeContext {
            user: "bet".to_string(),
            uid: 1000,
            gid: 1000,
            home,
            shell: "/usr/bin/fish".to_string(),
            run_path: root.join("run-path"),
        };
        (ctx, root)
    }

    #[test]
    fn path_cache_roundtrip_when_fresh() {
        let (ctx, root) = test_context("fresh");
        write_path_cache(
            &ctx.home,
            1000,
            1000,
            &ctx.shell,
            "fingerprint-a",
            "/usr/bin:/bin",
            1_700_000_000,
        );
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_000 + 3600, &ctx.shell, "fingerprint-a"),
            CacheState::Fresh("/usr/bin:/bin".to_string())
        );
        let _ = std::fs::remove_dir_all(root); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }

    #[test]
    fn path_cache_rejects_bad_format_version_shell_fingerprint_and_age() {
        let (ctx, root) = test_context("invalid");
        let file = path_cache_file(&ctx.home);
        let write = |content: &str| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, content).unwrap();
        };
        let ver = crate::VERSION;
        // v2 cache is a clean miss for migration.
        write(&format!("2\n{ver}\n1700000000\n/usr/bin:/bin\n"));
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        // Invalid PATH value.
        write(&format!(
            "3\n{ver}\n/usr/bin/fish\nfp\n1700000000\nfastfetch banner\n"
        ));
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        // Wrong shell / wrong version are misses.
        write(&format!(
            "3\n{ver}\n/bin/bash\nfp\n1700000000\n/usr/bin:/bin\n"
        ));
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        write("3\nv0.0.0\n/usr/bin/fish\nfp\n1700000000\n/usr/bin:/bin\n");
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        // Changed fingerprint or expired age is stale, keeping the old path
        // as a seed for the background refresh.
        write(&format!(
            "3\n{ver}\n/usr/bin/fish\nfp\n1700000000\n/usr/bin:/bin\n"
        ));
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "other-fp"),
            CacheState::Stale("/usr/bin:/bin".to_string())
        );
        assert_eq!(
            read_path_cache(
                &ctx.home,
                1_700_000_000 + PATH_CACHE_TTL_SECS + 1,
                &ctx.shell,
                "fp"
            ),
            CacheState::Stale("/usr/bin:/bin".to_string())
        );
        // Missing and empty files are misses.
        let _ = std::fs::remove_file(&file);
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        write("");
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_001, &ctx.shell, "fp"),
            CacheState::Miss
        );
        let _ = std::fs::remove_dir_all(root); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }

    #[test]
    fn fallback_and_login_probes_are_never_cached() {
        let (ctx, root) = test_context("sources");
        let cache = path_cache_file(&ctx.home);
        let fallback = ProbeOutcome {
            path: "/usr/bin:/bin".to_string(),
            source: ProbeSource::Fallback,
        };
        let run = publish_outcome(&ctx, "fp", 1_700_000_000, &fallback);
        assert!(run.contains("/usr/bin"));
        assert!(ctx.run_path.is_file());
        assert!(!cache.exists(), "fallback result must not be cached");

        let login = ProbeOutcome {
            path: "/usr/local/bin:/usr/bin".to_string(),
            source: ProbeSource::PrimaryLogin,
        };
        publish_outcome(&ctx, "fp", 1_700_000_000, &login);
        assert!(!cache.exists(), "login-only result must not be cached");

        let primary = ProbeOutcome {
            path: "/usr/local/bin:/usr/bin".to_string(),
            source: ProbeSource::PrimaryInteractive,
        };
        let resolved = publish_outcome(&ctx, "fp", 1_700_000_000, &primary);
        assert_eq!(
            read_path_cache(&ctx.home, 1_700_000_000, &ctx.shell, "fp"),
            CacheState::Fresh(resolved)
        );
        let _ = std::fs::remove_dir_all(root); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }

    #[test]
    fn atomic_writes_leave_no_temp_files() {
        let (ctx, root) = test_context("atomic");
        write_path_cache(
            &ctx.home,
            1000,
            1000,
            &ctx.shell,
            "fp",
            "/usr/bin:/bin",
            1_700_000_000,
        );
        write_atomic(&ctx.run_path, "/usr/bin:/bin").unwrap();
        let cache_dir = path_cache_file(&ctx.home);
        let names: Vec<String> = std::fs::read_dir(cache_dir.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["path".to_string()]);
        let run_dir = ctx.run_path.parent().unwrap();
        let run_names: Vec<String> = std::fs::read_dir(run_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".run-path.tmp"))
            .collect();
        assert!(run_names.is_empty(), "temp file left behind: {run_names:?}");
        let _ = std::fs::remove_dir_all(root); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }
}
