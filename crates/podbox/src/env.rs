#[cfg(feature = "cli")]
use std::env;
use std::path::{Path, PathBuf};

#[cfg(feature = "cli")]
use anyhow::Result;
#[cfg(feature = "cli")]
use rustix::process::{getgid, getuid};

/// Resolved host environment for socket and path detection.
pub struct HostEnv {
    pub uid: u32,
    /// Primary group of the host user, paired with `uid` for ownership
    /// checks (the doctor's home-ownership check compares both).
    pub gid: u32,
    pub username: String,
    pub home_dir: PathBuf,
    /// Host XDG data dir, as probed by [`resolve`] (`dirs::data_dir()`).
    ///
    /// Codegen needs it for the build-context `.flatpak-info` mount
    /// ([`build_context_dir_for`]); carrying it here keeps codegen pure
    /// instead of re-reading `dirs` (and the process environment) at
    /// render time. `None` means "not probed" — the preview/tests —
    /// and the legacy `dirs` derivation applies, mirroring
    /// `host_cache_dirs`.
    pub data_dir: Option<PathBuf>,
    pub xdg_runtime_dir: PathBuf,
    pub wayland_display: Option<String>,
    pub wayland_socket: Option<PathBuf>,
    pub pipewire_socket: Option<PathBuf>,
    pub pulse_dir: Option<PathBuf>,
    pub dbus_socket: Option<PathBuf>,
    pub gpu_has_dri: bool,
    pub gpu_has_nvidia: bool,
    pub gpu_has_nvidia_uvm: bool,
    pub host_has_usb_bus: bool,
    /// An NVIDIA CDI spec exists on the host (`nvidia-ctk cdi generate`
    /// output under `/etc/cdi` or `/var/run/cdi`). Codegen then passes the
    /// GPU through by CDI device ID instead of enumerating device nodes,
    /// which also carries the matching user-space driver libraries.
    pub nvidia_cdi_present: bool,
    pub host_has_localtime: bool,
    pub host_has_timezone_file: bool,
    pub host_has_themes: bool,
    pub host_has_icons: bool,
    pub host_has_fonts: bool,
    pub host_has_local_share_themes: bool,
    pub host_has_local_share_icons: bool,
    pub host_has_local_share_fonts: bool,
    /// Host terminfo directory to expose read-only inside the container.
    ///
    /// Chosen from standard system directories and the user's terminfo
    /// directories, preferring one that defines the invoking `$TERM`.
    pub host_terminfo_dir: Option<PathBuf>,
    pub host_shell: Option<String>,
    pub host_locale: Option<String>,
    pub gpg_agent_socket: Option<PathBuf>,
    pub gpg_home: Option<PathBuf>,
    pub ssh_agent_socket: Option<PathBuf>,
    /// Host cache directories that exist on this host, as `~/`-prefixed
    /// container paths (e.g. `~/.cargo/git`).
    ///
    /// `None` means "not probed" — the Studio/wasm preview has no host to
    /// inspect, so every host cache is treated as present rather than
    /// silently dropped from the rendered unit. `Some(dirs)` on a real host
    /// is authoritative: a configured host cache whose directory is absent
    /// is skipped with a warning, because there is nothing on the host to
    /// reuse and podman would refuse to start the container.
    pub host_cache_dirs: Option<Vec<String>>,
    /// Custom host cache `host_path` values that exist on this host, as
    /// configured (e.g. `~/.cache/zig` or `/srv/cache`). Probed by
    /// [`resolve_for`] because only the config knows which custom paths to
    /// inspect. `None` means "not probed" (preview), like `host_cache_dirs`.
    pub host_cache_custom_dirs: Option<Vec<String>>,
}

impl HostEnv {
    /// Deterministic stand-in host for previews (Studio/wasm): a generic
    /// Linux desktop with everything present, so generated units show the
    /// full integration surface instead of an empty host.
    pub fn mock_preview() -> Self {
        Self {
            uid: 1000,
            gid: 1000,
            username: "user".into(),
            home_dir: PathBuf::from("/home/user"),
            data_dir: None,
            xdg_runtime_dir: PathBuf::from("/run/user/1000"),
            wayland_display: Some("wayland-0".into()),
            wayland_socket: Some(PathBuf::from("/run/user/1000/wayland-0")),
            pipewire_socket: Some(PathBuf::from("/run/user/1000/pipewire-0")),
            pulse_dir: Some(PathBuf::from("/run/user/1000/pulse")),
            dbus_socket: Some(PathBuf::from("/run/user/1000/bus")),
            gpu_has_dri: true,
            gpu_has_nvidia: false,
            gpu_has_nvidia_uvm: false,
            host_has_usb_bus: true,
            nvidia_cdi_present: false,
            host_has_localtime: true,
            host_has_timezone_file: false,
            host_has_themes: true,
            host_has_icons: true,
            host_has_fonts: true,
            host_has_local_share_themes: true,
            host_has_local_share_icons: true,
            host_has_local_share_fonts: true,
            host_terminfo_dir: Some(PathBuf::from("/usr/share/terminfo")),
            host_shell: Some("/usr/bin/fish".into()),
            host_locale: Some("en_US.UTF-8".into()),
            gpg_agent_socket: Some(PathBuf::from("/home/user/.gnupg/S.gpg-agent")),
            gpg_home: Some(PathBuf::from("/home/user/.gnupg")),
            ssh_agent_socket: Some(PathBuf::from("/run/user/1000/keyring/ssh")),
            // A preview has no host to probe, so nothing is skipped.
            host_cache_dirs: None,
            host_cache_custom_dirs: None,
        }
    }
}

/// Build context directory: ~/.local/share/podbox/<name>/
/// Pure path computation (no host probing), so it lives here rather than in
/// the `cli`-gated `build` module — `codegen` needs it for the
/// `.flatpak-info` marker mount.
pub fn build_context_dir(name: &str) -> PathBuf {
    build_context_dir_with(
        dirs::data_dir().as_deref(),
        dirs::home_dir().as_deref(),
        name,
    )
}

/// [`build_context_dir`] with the data/home dirs supplied by the caller.
/// Pure, so tests can pin the context dir without mutating the
/// environment; see [`data_dir_from`] for the fallback ladder.
pub fn build_context_dir_with(data_dir: Option<&Path>, home: Option<&Path>, name: &str) -> PathBuf {
    data_dir_from(data_dir.map(Path::to_path_buf), home.map(Path::to_path_buf))
        .join("podbox")
        .join(name)
}

/// Build context directory for a resolved [`HostEnv`]: the probed
/// `data_dir` when present, else the legacy `dirs` derivation (the
/// unprobed preview case). Production hosts go through [`resolve`], so
/// this is byte-identical to [`build_context_dir`] there.
pub fn build_context_dir_for(env: &HostEnv, name: &str) -> PathBuf {
    match &env.data_dir {
        Some(dir) => build_context_dir_with(Some(dir), Some(&env.home_dir), name),
        None => build_context_dir(name),
    }
}

/// Pure fallback derivation for [`build_context_dir`], factored out so
/// tests need no environment mutation.
///
/// A literal `~` would be a *relative* path (creating `./~/.local/share`
/// under the CWD), so when neither `$XDG_DATA_HOME`/`$HOME` resolves,
/// fall back to the home-based path and finally to absolute `/root`.
fn data_dir_from(data: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = data {
        return dir;
    }
    home.unwrap_or_else(|| PathBuf::from("/root"))
        .join(".local")
        .join("share")
}

/// Resolve the host environment.
///
/// Reads `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR` from the environment.
/// Detects presence of Wayland, PipeWire, PulseAudio, and D-Bus sockets.
/// Detects timezone files and modern XDG theme/icon/font directories.
///
/// Host-only (`cli` feature): probes uids, sockets, and device nodes that
/// don't exist on wasm. WASM callers use [`HostEnv::mock_preview`] instead.
#[cfg(feature = "cli")]
pub fn resolve() -> Result<HostEnv> {
    let uid = getuid().as_raw();
    let gid = getgid().as_raw();
    let username = env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| username_for_uid(uid).unwrap_or_else(|| "user".into()));

    let xdg_runtime_dir = crate::protocol::sysutil::xdg_runtime_dir();

    let wayland_display = env::var("WAYLAND_DISPLAY").ok();
    let wayland_socket = wayland_display
        .as_ref()
        .map(|d| xdg_runtime_dir.join(d))
        .filter(|p| p.exists());

    let pipewire_socket = Some(xdg_runtime_dir.join("pipewire-0")).filter(|p| p.exists());

    let pulse_dir = Some(xdg_runtime_dir.join("pulse")).filter(|p| p.join("native").exists());

    let dbus_socket = Some(xdg_runtime_dir.join("bus")).filter(|p| p.exists());

    let gpu_has_dri = Path::new("/dev/dri").exists();
    let gpu_has_nvidia = Path::new("/dev/nvidiactl").exists();
    let gpu_has_nvidia_uvm = Path::new("/dev/nvidia-uvm").exists();
    let host_has_usb_bus = Path::new("/dev/bus/usb").exists();
    let nvidia_cdi_present =
        cdi_specs_present_in(&[Path::new("/etc/cdi"), Path::new("/var/run/cdi")]);

    let host_has_localtime = Path::new("/etc/localtime").exists();
    let host_has_timezone_file = Path::new("/etc/timezone").exists();

    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"));
    let host_terminfo_dir = probe_host_terminfo(&home);
    let host_has_themes = home.join(".themes").exists();
    let host_has_icons = home.join(".icons").exists();
    let host_has_fonts = home.join(".fonts").exists();
    let host_has_local_share_themes = home.join(".local/share/themes").exists();
    let host_has_local_share_icons = home.join(".local/share/icons").exists();
    let host_has_local_share_fonts = home.join(".local/share/fonts").exists();

    let host_shell = env::var("SHELL").ok().filter(|s| !s.is_empty());
    let host_locale = env::var("LANG")
        .ok()
        .or_else(|| env::var("LC_ALL").ok())
        .or_else(|| env::var("LC_CTYPE").ok())
        .filter(|s| !s.is_empty());

    let gpg_home = env::var("GNUPGHOME").ok().map(PathBuf::from).or_else(|| {
        let fallback = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/root"))
            .join(".gnupg");
        if fallback.exists() {
            Some(fallback)
        } else {
            None
        }
    });
    let gpg_agent_socket = gpg_home.as_ref().and_then(|gpg| {
        let sock = gpg.join("S.gpg-agent");
        if sock.exists() { Some(sock) } else { None }
    });

    let ssh_agent_socket = env::var_os("SSH_AUTH_SOCK")
        .map(PathBuf::from)
        .filter(|p| p.exists());

    Ok(HostEnv {
        uid,
        gid,
        username,
        home_dir: home.clone(),
        data_dir: dirs::data_dir(),
        xdg_runtime_dir,
        wayland_display,
        wayland_socket,
        pipewire_socket,
        pulse_dir,
        dbus_socket,
        gpu_has_dri,
        gpu_has_nvidia,
        gpu_has_nvidia_uvm,
        host_has_usb_bus,
        nvidia_cdi_present,
        host_has_localtime,
        host_has_timezone_file,
        host_has_themes,
        host_has_icons,
        host_has_fonts,
        host_has_local_share_themes,
        host_has_local_share_icons,
        host_has_local_share_fonts,
        host_terminfo_dir,
        host_shell,
        host_locale,
        gpg_agent_socket,
        gpg_home,
        ssh_agent_socket,
        host_cache_dirs: Some(probe_host_cache_dirs(&home)),
        host_cache_custom_dirs: Some(Vec::new()),
    })
}

/// Resolve the host environment for `config`, also probing its custom host
/// cache paths. Plain [`resolve`] cannot know those paths; codegen paths
/// must use this so a present custom cache is mounted instead of skipped.
#[cfg(feature = "cli")]
pub fn resolve_for(config: &crate::config::Config) -> Result<HostEnv> {
    let mut env = resolve()?;
    env.host_cache_custom_dirs = Some(probe_custom_host_cache_dirs(
        &env.home_dir,
        &config.storage.host_caches.custom,
    ));
    Ok(env)
}

/// Username for `uid` from `/etc/passwd`, or `None`.
///
/// This is only the fallback for when neither `$USER` nor `$LOGNAME` is
/// set. rustix has no passwd-database lookup and the previous nix
/// `getpwuid` additionally consulted NSS (sssd/ldap): a local-only parse
/// misses NSS-only accounts, which then fall back to the literal `"user"`
/// at the call site — the same default used when no account was found at
/// all. Every interactive host session sets `$USER`/`$LOGNAME` first, so
/// this path is a corner case either way.
#[cfg(feature = "cli")]
fn username_for_uid(uid: u32) -> Option<String> {
    let content = std::fs::read_to_string("/etc/passwd").ok()?;
    username_for_uid_in(&content, uid)
}

/// Pure core of [`username_for_uid`]: the name field of the `/etc/passwd`
/// line whose uid field matches, if any.
#[cfg(feature = "cli")]
fn username_for_uid_in(passwd: &str, uid: u32) -> Option<String> {
    for line in passwd.lines() {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let _passwd = fields.next();
        let line_uid: u32 = fields.next()?.parse().ok()?;
        if line_uid == uid && !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
}

/// Pick a host terminfo directory to expose read-only in containers.
///
/// Standard system directories come first. User directories are considered
/// only when they resolve under the home directory (or a Nix store), so a
/// stray symlink cannot turn this into a bind mount of `/`.
#[cfg(feature = "cli")]
fn probe_host_terminfo(home: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = [
        "/usr/share/terminfo",
        "/usr/local/share/terminfo",
        "/usr/lib/terminfo",
        "/lib/terminfo",
        "/etc/terminfo",
        "/run/current-system/sw/share/terminfo",
        "/nix/var/nix/profiles/default/share/terminfo",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    candidates.push(home.join(".terminfo"));
    candidates.push(home.join(".local/share/terminfo"));
    candidates.push(home.join(".nix-profile/share/terminfo"));
    select_terminfo_dir(&candidates, env::var("TERM").ok().as_deref(), home)
}

/// Pick the first directory that defines `term`, falling back to the first
/// valid directory when the terminal is unknown or `TERM` is unset.
#[cfg(feature = "cli")]
fn select_terminfo_dir(candidates: &[PathBuf], term: Option<&str>, home: &Path) -> Option<PathBuf> {
    let canonical_home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let term = term.filter(|t| safe_term_name(t));
    let mut fallback = None;
    for candidate in candidates {
        if !candidate.is_dir() {
            continue;
        }
        let Ok(canonical) = std::fs::canonicalize(candidate) else {
            continue;
        };
        if canonical == Path::new("/") {
            continue;
        }
        if candidate.starts_with(home) || candidate.starts_with(&canonical_home) {
            let under_home = canonical.starts_with(&canonical_home);
            let in_store =
                canonical.starts_with("/nix/store") || canonical.starts_with("/run/current-system");
            if !under_home && !in_store {
                continue;
            }
        }
        if fallback.is_none() {
            fallback = Some(canonical.clone());
        }
        if term.is_some_and(|term| terminfo_has(&canonical, term)) {
            return Some(canonical);
        }
    }
    fallback
}

#[cfg(feature = "cli")]
fn safe_term_name(term: &str) -> bool {
    !term.is_empty()
        && term != "."
        && term != ".."
        && !term.contains('/')
        && !term.contains('\0')
        && !term.chars().any(char::is_control)
}

#[cfg(feature = "cli")]
fn terminfo_has(dir: &Path, term: &str) -> bool {
    let Some(first) = term.chars().next() else {
        return false;
    };
    let mut subdirs = vec![first.to_string()];
    if first.is_ascii() {
        subdirs.push(format!("{:x}", u32::from(first)));
    }
    subdirs
        .iter()
        .any(|subdir| dir.join(subdir).join(term).is_file())
}

/// True when an NVIDIA CDI spec exists under one of `dirs`.
///
/// `nvidia-ctk cdi generate` writes `*.yaml`/`*.json` specs into `/etc/cdi`;
/// the runtime also reads `/var/run/cdi`. Takes the directories as a
/// parameter so tests can point at temp dirs instead of the host. Shared
/// by host probing ([`HostEnv`]) and the doctor hardware check.
pub fn cdi_specs_present_in(dirs: &[&Path]) -> bool {
    dirs.iter().any(|dir| {
        std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                let is_spec = entry
                    .path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("yaml")
                            || ext.eq_ignore_ascii_case("yml")
                            || ext.eq_ignore_ascii_case("json")
                    });
                is_spec && entry.file_type().is_ok_and(|t| t.is_file())
            })
        })
    })
}

/// Host cache directories that exist on this host, as `~/`-prefixed
/// container paths. Probes every built-in so the answer does not depend on
/// what a particular config happens to enable; a missing directory is
/// simply absent from the list.
#[cfg(feature = "cli")]
fn probe_host_cache_dirs(home: &Path) -> Vec<String> {
    crate::config::all_builtin_cache_paths()
        .into_iter()
        .filter_map(|p| {
            let rest = p.container_path.strip_prefix("~/")?;
            home.join(rest).is_dir().then(|| format!("~/{rest}"))
        })
        .collect()
}

/// Custom host cache paths that exist on this host, keyed by the configured
/// `host_path` string so codegen can match entries without re-probing.
#[cfg(feature = "cli")]
fn probe_custom_host_cache_dirs(
    home: &Path,
    caches: &[crate::config::HostCacheConfig],
) -> Vec<String> {
    caches
        .iter()
        .filter(|cache| custom_host_path_exists(home, &cache.host_path))
        .map(|cache| cache.host_path.clone())
        .collect()
}

/// Expand a custom `host_path` (`~/…` against the host home, or absolute)
/// and test whether it is a directory.
#[cfg(feature = "cli")]
fn custom_host_path_exists(home: &Path, host_path: &str) -> bool {
    match host_path.strip_prefix("~/") {
        Some(rest) => home.join(rest).is_dir(),
        None if host_path == "~" => home.is_dir(),
        None => Path::new(host_path).is_dir(),
    }
}

/// Canonical XDG user-directory names, in the order the wizard lists them.
pub const XDG_DIR_NAMES: [&str; 7] = [
    "Documents",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "Desktop",
    "Projects",
];

/// A wizard prompt family whose applicability depends on host facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptTopic {
    Wayland,
    X11,
    Audio,
    Gpu,
    Dbus,
    SshAgent,
    GpgAgent,
    GitIdentity,
    XdgDirs,
}

/// Pure snapshot of host capabilities that decide which optional wizard
/// prompts even apply. Gathered once ([`HostFacts::gather`]); the decision
/// helpers are pure, so tests fabricate facts instead of touching the host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostFacts {
    pub wayland_display: Option<String>,
    pub x11_display: Option<String>,
    pub has_dri: bool,
    pub has_nvidia: bool,
    pub pipewire_socket: bool,
    pub pulse_socket: bool,
    pub has_dbus_proxy: bool,
    pub has_xwayland_satellite: bool,
    pub selinux_mode: Option<String>,
    pub podman_rootless: bool,
    pub ssh_agent_sock: Option<PathBuf>,
    pub gpg_agent_sock: Option<PathBuf>,
    pub git_identity_present: bool,
    /// Names from [`XDG_DIR_NAMES`] whose directory exists under `$HOME`.
    pub existing_xdg_dirs: Vec<&'static str>,
}

impl HostFacts {
    /// Whether the prompt for `topic` can possibly work on this host.
    pub fn prompt_applies(&self, topic: PromptTopic) -> bool {
        self.skip_reason(topic).is_none()
    }

    /// Why `topic` does not apply here, when it does not.
    pub fn skip_reason(&self, topic: PromptTopic) -> Option<&'static str> {
        match topic {
            PromptTopic::Wayland if self.wayland_display.is_none() => {
                Some("no Wayland session detected")
            }
            PromptTopic::X11 if self.x11_display.is_none() && self.wayland_display.is_none() => {
                Some("no X11 or Wayland session detected")
            }
            PromptTopic::Audio if !self.pipewire_socket && !self.pulse_socket => {
                Some("no PipeWire or PulseAudio socket detected")
            }
            PromptTopic::Gpu if !self.has_dri && !self.has_nvidia => {
                Some("no GPU device (/dev/dri) detected")
            }
            PromptTopic::Dbus if !self.has_dbus_proxy => Some("xdg-dbus-proxy not installed"),
            PromptTopic::SshAgent if self.ssh_agent_sock.is_none() => {
                Some("no SSH_AUTH_SOCK agent detected")
            }
            PromptTopic::GpgAgent if self.gpg_agent_sock.is_none() => {
                Some("no GPG agent socket detected")
            }
            PromptTopic::GitIdentity if !self.git_identity_present => {
                Some("no git user.name/user.email configured")
            }
            PromptTopic::XdgDirs if self.existing_xdg_dirs.is_empty() => {
                Some("no XDG user directories found")
            }
            _ => None,
        }
    }

    /// Probe the host once: session environment, sockets, device nodes,
    /// helper binaries, and agent sockets.
    #[cfg(feature = "cli")]
    pub fn gather() -> Self {
        let xdg_runtime = crate::protocol::sysutil::xdg_runtime_dir();
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/root"));
        let gpg_home = env::var_os("GNUPGHOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".gnupg"));
        Self {
            wayland_display: env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty()),
            x11_display: env::var("DISPLAY").ok().filter(|s| !s.is_empty()),
            has_dri: Path::new("/dev/dri").exists(),
            has_nvidia: Path::new("/dev/nvidiactl").exists() || which_cmd("nvidia-smi"),
            pipewire_socket: xdg_runtime.join("pipewire-0").exists(),
            pulse_socket: xdg_runtime.join("pulse/native").exists(),
            has_dbus_proxy: which_cmd("xdg-dbus-proxy"),
            has_xwayland_satellite: which_cmd("xwayland-satellite"),
            selinux_mode: selinux_mode(),
            podman_rootless: podman_rootless(),
            ssh_agent_sock: env::var_os("SSH_AUTH_SOCK")
                .map(PathBuf::from)
                .filter(|p| p.exists()),
            gpg_agent_sock: Some(gpg_home.join("S.gpg-agent")).filter(|p| p.exists()),
            git_identity_present: git_identity_present(),
            existing_xdg_dirs: XDG_DIR_NAMES
                .iter()
                .copied()
                .filter(|name| home.join(name).is_dir())
                .collect(),
        }
    }
}

#[cfg(feature = "cli")]
fn which_cmd(cmd: &str) -> bool {
    which::which(cmd).is_ok()
}

/// SELinux mode from `/sys/fs/selinux/enforce` (`1`/`0`), best-effort.
#[cfg(feature = "cli")]
fn selinux_mode() -> Option<String> {
    match std::fs::read_to_string("/sys/fs/selinux/enforce")
        .ok()?
        .trim()
    {
        "1" => Some("enforcing".to_string()),
        "0" => Some("permissive".to_string()),
        other => Some(other.to_string()),
    }
}

/// Whether podman runs rootless, via one `podman info` probe.
#[cfg(feature = "cli")]
fn podman_rootless() -> bool {
    crate::process::run_piped(
        "podman",
        &crate::process::args(&["info", "--format", "{{.Host.Security.Rootless}}"]),
    )
    .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "true")
}

/// Whether `git` has both a `user.name` and a `user.email` on this host.
#[cfg(feature = "cli")]
fn git_identity_present() -> bool {
    let configured = |key: &str| {
        crate::process::run_piped("git", &crate::process::args(&["config", "--get", key]))
            .is_ok_and(|out| {
                out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
            })
    };
    configured("user.name") && configured("user.email")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), "cdiVersion: 0.1.0\n").unwrap();
    }

    #[test]
    fn build_context_data_dir_fallback_uses_home_then_absolute_root() {
        assert_eq!(
            data_dir_from(
                Some(PathBuf::from("/xdg-data")),
                Some(PathBuf::from("/home/user"))
            ),
            PathBuf::from("/xdg-data")
        );
        assert_eq!(
            data_dir_from(None, Some(PathBuf::from("/home/user"))),
            PathBuf::from("/home/user/.local/share")
        );
        let neither = data_dir_from(None, None);
        assert_eq!(neither, PathBuf::from("/root/.local/share"));
        assert!(neither.is_absolute());
    }

    #[test]
    fn build_context_dir_with_injected_dirs() {
        assert_eq!(
            build_context_dir_with(
                Some(Path::new("/xdg-data")),
                Some(Path::new("/home/user")),
                "env"
            ),
            PathBuf::from("/xdg-data/podbox/env")
        );
        assert_eq!(
            build_context_dir_with(None, Some(Path::new("/home/user")), "env"),
            PathBuf::from("/home/user/.local/share/podbox/env")
        );
        assert_eq!(
            build_context_dir_with(None, None, "env"),
            PathBuf::from("/root/.local/share/podbox/env")
        );
        // A probed data_dir wins; home only feeds the fallback ladder.
        let mut env = HostEnv::mock_preview();
        env.data_dir = Some(PathBuf::from("/home/testuser/.local/share"));
        assert_eq!(
            build_context_dir_for(&env, "myenv"),
            PathBuf::from("/home/testuser/.local/share/podbox/myenv")
        );
    }

    #[test]
    #[cfg(feature = "cli")]
    fn username_lookup_reads_the_passwd_name_for_a_uid() {
        let passwd =
            "root:x:0:0:root:/root:/bin/bash\nbet:x:1000:1000:Bet:/home/bet:/usr/bin/fish\n";
        assert_eq!(
            username_for_uid_in(passwd, 1000).as_deref(),
            Some("bet"),
            "uid 1000 is the second line"
        );
        assert_eq!(
            username_for_uid_in(passwd, 4242),
            None,
            "unknown uid misses"
        );
    }

    #[test]
    fn cdi_probe_finds_yaml_and_json_specs() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "nvidia.yaml");
        assert!(cdi_specs_present_in(&[tmp.path()]));
        let tmp2 = tempfile::tempdir().unwrap();
        write(tmp2.path(), "nvidia.json");
        assert!(cdi_specs_present_in(&[tmp.path(), tmp2.path()]));
    }

    #[test]
    fn cdi_probe_ignores_non_spec_files_and_missing_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "README");
        write(tmp.path(), "nvidia.txt");
        assert!(!cdi_specs_present_in(&[tmp.path()]));
        assert!(!cdi_specs_present_in(&[Path::new("/nonexistent-cdi-dir")]));
    }

    #[test]
    fn terminfo_selection_prefers_a_directory_with_the_host_term() {
        let system = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(system.path().join("x")).unwrap();
        std::fs::write(system.path().join("x/xterm-ghostty"), b"").unwrap();
        std::fs::create_dir_all(home.path().join(".terminfo/x")).unwrap();
        std::fs::write(home.path().join(".terminfo/x/other"), b"").unwrap();

        let candidates = [system.path().to_path_buf(), home.path().join(".terminfo")];
        assert_eq!(
            select_terminfo_dir(&candidates, Some("xterm-ghostty"), home.path()).as_deref(),
            Some(system.path())
        );
    }

    #[test]
    fn terminfo_selection_can_use_a_user_entry_and_hex_layout() {
        let system = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".terminfo/78")).unwrap();
        std::fs::write(home.path().join(".terminfo/78/xterm-ghostty"), b"").unwrap();

        let candidates = [system.path().to_path_buf(), home.path().join(".terminfo")];
        let expected = std::fs::canonicalize(home.path().join(".terminfo")).unwrap();
        assert_eq!(
            select_terminfo_dir(&candidates, Some("xterm-ghostty"), home.path()).as_deref(),
            Some(expected.as_path())
        );
    }

    #[test]
    fn hostfacts_skip_reasons_cover_a_bare_host() {
        let facts = HostFacts::default();
        assert!(!facts.prompt_applies(PromptTopic::Wayland));
        assert_eq!(
            facts.skip_reason(PromptTopic::Wayland),
            Some("no Wayland session detected")
        );
        assert_eq!(
            facts.skip_reason(PromptTopic::Audio),
            Some("no PipeWire or PulseAudio socket detected")
        );
        assert_eq!(
            facts.skip_reason(PromptTopic::Gpu),
            Some("no GPU device (/dev/dri) detected")
        );
        assert_eq!(
            facts.skip_reason(PromptTopic::Dbus),
            Some("xdg-dbus-proxy not installed")
        );
        assert_eq!(
            facts.skip_reason(PromptTopic::GitIdentity),
            Some("no git user.name/user.email configured")
        );
        assert_eq!(
            facts.skip_reason(PromptTopic::XdgDirs),
            Some("no XDG user directories found")
        );
    }

    #[test]
    fn hostfacts_apply_when_the_capability_is_present() {
        let facts = HostFacts {
            wayland_display: Some("wayland-1".to_string()),
            has_dri: true,
            pipewire_socket: true,
            has_dbus_proxy: true,
            existing_xdg_dirs: vec!["Documents"],
            git_identity_present: true,
            ..HostFacts::default()
        };
        for topic in [
            PromptTopic::Wayland,
            PromptTopic::X11,
            PromptTopic::Audio,
            PromptTopic::Gpu,
            PromptTopic::Dbus,
            PromptTopic::GitIdentity,
            PromptTopic::XdgDirs,
        ] {
            assert!(facts.prompt_applies(topic), "{topic:?}");
            assert_eq!(facts.skip_reason(topic), None, "{topic:?}");
        }
        // Agents stay skipped until their sockets show up.
        assert!(!facts.prompt_applies(PromptTopic::SshAgent));
        assert!(!facts.prompt_applies(PromptTopic::GpgAgent));
    }

    #[cfg(feature = "cli")]
    #[test]
    fn custom_host_cache_probe_expands_tilde_and_checks_absolute() {
        let home = tempfile::tempdir().unwrap();
        let abs = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("present-cache")).unwrap();
        let caches = vec![
            crate::config::HostCacheConfig {
                name: "present".into(),
                host_path: "~/present-cache".into(),
                container_path: "~/.cache/present".into(),
            },
            crate::config::HostCacheConfig {
                name: "absent".into(),
                host_path: "~/absent-cache".into(),
                container_path: "~/.cache/absent".into(),
            },
            crate::config::HostCacheConfig {
                name: "absolute".into(),
                host_path: abs.path().to_string_lossy().into_owned(),
                container_path: "~/.cache/abs".into(),
            },
        ];
        let present = probe_custom_host_cache_dirs(home.path(), &caches);
        assert_eq!(
            present,
            vec![
                "~/present-cache".to_string(),
                abs.path().to_string_lossy().into_owned()
            ]
        );
    }

    #[test]
    fn terminfo_selection_falls_back_when_the_term_is_absent() {
        let system = tempfile::tempdir().unwrap();
        let candidates = [system.path().to_path_buf(), PathBuf::from("/nonexistent")];
        assert_eq!(
            select_terminfo_dir(&candidates, Some("unknown-term"), Path::new("/home/test")),
            Some(std::fs::canonicalize(system.path()).unwrap())
        );
    }
}
