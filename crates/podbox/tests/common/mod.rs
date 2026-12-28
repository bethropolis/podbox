//! Shared helpers for the `codegen_*` integration test binaries.
//!
//! Each test binary pulls in only the helpers it uses, so helpers that a
//! given binary does not call would otherwise trip `dead_code` under
//! `-D warnings`.

#![allow(dead_code)] // each test binary uses a different subset; the lint fires in some binaries but not others, so `expect` cannot be used here

use std::path::{Path, PathBuf};

use podbox::config::Config;
use podbox::env::HostEnv;
use podbox::xdg::ResolvedXdgDir;
use podbox::xdg::ResolvedXdgDirs;

pub fn load_config(name: &str) -> Config {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let content = std::fs::read_to_string(path).unwrap();
    Config::parse(&content).unwrap()
}

/// [`load_config`] with the parse-time home injected, for snapshot tests:
/// the fixture's `~/…` expands against `home` instead of the ambient
/// `HOME`, so no environment mutation (and no lock) is needed. Pair with
/// [`default_env`], whose `data_dir` is the matching
/// `<home>/.local/share`, to pin every home-derived path in the output.
pub fn load_config_with_home(name: &str, home: &Path) -> Config {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let content = std::fs::read_to_string(path).unwrap();
    Config::parse_with_home(&content, Some(home)).unwrap()
}

pub fn default_env() -> HostEnv {
    HostEnv {
        uid: 1000,
        gid: 1000,
        username: "testuser".into(),
        home_dir: PathBuf::from("/home/testuser"),
        data_dir: Some(PathBuf::from("/home/testuser/.local/share")),
        xdg_runtime_dir: PathBuf::from("/run/user/1000"),
        wayland_display: Some("wayland-0".into()),
        wayland_socket: Some(PathBuf::from("/run/user/1000/wayland-0")),
        pipewire_socket: Some(PathBuf::from("/run/user/1000/pipewire-0")),
        pulse_dir: Some(PathBuf::from("/run/user/1000/pulse")),
        dbus_socket: Some(PathBuf::from("/run/user/1000/bus")),
        gpu_has_dri: false,
        gpu_has_nvidia: false,
        gpu_has_nvidia_uvm: false,
        host_has_usb_bus: true,
        nvidia_cdi_present: false,
        host_has_localtime: false,
        host_has_timezone_file: false,
        host_has_themes: false,
        host_has_icons: false,
        host_has_fonts: false,
        host_has_local_share_themes: false,
        host_has_local_share_icons: false,
        host_has_local_share_fonts: false,
        host_terminfo_dir: None,
        host_shell: None,
        host_locale: None,
        gpg_agent_socket: None,
        gpg_home: None,
        ssh_agent_socket: None,
        host_cache_dirs: None,
        host_cache_custom_dirs: None,
    }
}

pub fn env_with_ssh_agent(sock: Option<PathBuf>) -> HostEnv {
    let mut env = default_env();
    env.ssh_agent_socket = sock;
    env
}

pub fn default_xdg() -> ResolvedXdgDirs {
    ResolvedXdgDirs {
        documents: Some(ResolvedXdgDir {
            path: PathBuf::from("/home/user/Documents"),
            read_write: false,
        }),
        downloads: Some(ResolvedXdgDir {
            path: PathBuf::from("/home/user/Downloads"),
            read_write: false,
        }),
        pictures: None,
        music: None,
        videos: None,
        desktop: None,
        projects: None,
    }
}

// ---- Containerfile tests ----
