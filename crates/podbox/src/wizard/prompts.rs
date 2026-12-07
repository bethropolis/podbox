//! The interactive wizard's prompt family: small, single-purpose prompt
//! helpers. Splitting tiny helpers into sub-files would add module seams
//! without cohesion gain (documented exemption, per the modularization guide
//! 1/8).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::{
    BuiltinCaches, Config, ExportConfig, GpuMode, HardwareConfig, HostExecConfig, HostExecCwd,
    HostExecEntry, NetworkConfig, NetworkMode, OnStop, SharedCachesConfig, XdgDirConfig,
    XdgDirValue, builtin_cache_list, expand_tilde,
};
use crate::profiles;

use super::ProfileChoice;
use super::host_exec;
use super::shell::ShellInfo;

fn theme() -> dialoguer::theme::ColorfulTheme {
    dialoguer::theme::ColorfulTheme::default()
}

pub(super) fn prompt_profile(profiles: &[profiles::Profile]) -> ProfileChoice<'_> {
    let items: Vec<String> = {
        let mut v = vec!["Custom (from scratch)".into()];
        for p in profiles {
            v.push(format!("{}  —  {}", p.label, p.description));
        }
        v
    };
    let selection = dialoguer::Select::with_theme(&theme())
        .with_prompt("Configuration type")
        .items(&items)
        .default(0)
        .interact()
        .expect("failed to get profile selection");
    if selection == 0 {
        ProfileChoice::Custom
    } else {
        let profile = &profiles[selection - 1];
        let customize = dialoguer::Confirm::with_theme(&theme())
            .with_prompt(format!("Customize {} settings?", profile.label))
            .default(false)
            .interact()
            .expect("failed to get customize preference");
        ProfileChoice::Named(profile, customize)
    }
}

pub(super) fn prompt_custom_image() -> anyhow::Result<(Config, String)> {
    println!("\n── Image ──\n");
    let is_prebuilt = dialoguer::Confirm::with_theme(&theme())
        .with_prompt("Use a prebuilt image? (No = build from distro base)")
        .default(true)
        .interact()
        .expect("failed to get image source");

    let (mut cfg, default_name) = if is_prebuilt {
        let ref_str: String = dialoguer::Input::with_theme(&theme())
            .with_prompt("Image reference (e.g. ghcr.io/user/image:tag)")
            .default("ghcr.io/bethropolis/podbox:fedora-latest".to_string())
            .interact_text()?;
        let mut c = Config::embedded();
        c.image.image_ref = Some(ref_str.clone());
        c.image.base = ref_str
            .rsplit_once(':')
            .map(|(_, t)| t)
            .unwrap_or("latest")
            .to_string();
        let name = ref_str
            .rsplit_once('/')
            .map(|(_, n)| n.split_once(':').map(|(n, _)| n).unwrap_or(n))
            .unwrap_or("container")
            .to_string();
        (c, name)
    } else {
        let base: String = dialoguer::Input::with_theme(&theme())
            .with_prompt("Base image (e.g. fedora:44)")
            .default("fedora:44".to_string())
            .interact_text()?;
        let mut c = Config::embedded();
        c.image.base.clone_from(&base);
        c.image.packages.manager = Some(detect_package_manager(&base));
        let name = base
            .split_once(':')
            .map(|(n, _)| n)
            .unwrap_or(&base)
            .split('/')
            .next_back()
            .unwrap_or(&base)
            .to_string();
        (c, name)
    };

    cfg.image.packages.install = prompt_packages(&["fastfetch".to_string()])?;

    if !is_prebuilt {
        let run_cmds: String = dialoguer::Input::with_theme(&theme())
            .with_prompt("Extra RUN commands (one per line, \\n separated)")
            .default(String::new())
            .interact_text()?;
        cfg.image.run.commands = run_cmds
            .split("\\n")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    Ok((cfg, default_name))
}

pub(super) fn prompt_packages(default: &[String]) -> anyhow::Result<Vec<String>> {
    let packages: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Packages to install (space-separated)")
        .default(default.join(" "))
        .interact_text()?;
    Ok(packages.split_whitespace().map(str::to_string).collect())
}

pub(super) fn detect_package_manager(image: &str) -> crate::config::PackageManager {
    crate::codegen::distros::detect_package_manager(image)
}

pub(super) fn prompt_name(default: &str) -> anyhow::Result<String> {
    let name: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Container name")
        .default(default.to_string())
        .validate_with(move |input: &String| -> Result<(), &str> {
            if input.contains('/') || input.contains('\\') {
                return Err("Name must not contain slashes");
            }
            if !input
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                return Err("Name must be alphanumeric, hyphens, or underscores");
            }
            if crate::config::find_config_path(input).is_some() {
                return Err("A config with this name already exists");
            }
            Ok(())
        })
        .interact_text()?;
    Ok(name)
}

pub(super) fn prompt_home(default: &Path) -> anyhow::Result<PathBuf> {
    let home: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Container home directory")
        .default(default.display().to_string())
        .interact_text()?;
    let home = home.trim();
    Ok(if home.is_empty() {
        default.to_path_buf()
    } else {
        expand_tilde(home)
    })
}

pub(super) fn prompt_shell(detected: &ShellInfo, current: &str) -> ShellInfo {
    let current = current.trim();
    if detected.detected {
        let same = current == detected.full_path || current == detected.bin_name;
        let ok = dialoguer::Confirm::with_theme(&theme())
            .with_prompt(format!("Use detected shell {}?", detected.full_path))
            .default(same)
            .interact()
            .expect("failed to get shell confirmation");
        if ok {
            return super::shell::shell_info_from_bin(&detected.bin_name);
        }
    }
    let fallback = if current.is_empty() {
        "/usr/bin/bash"
    } else {
        current
    };
    let input: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Shell path")
        .default(fallback.to_string())
        .interact_text()
        .expect("failed to get shell input");
    let bin = Path::new(&input)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "bash".to_string());
    let mut info = super::shell::shell_info_from_bin(&bin);
    info.full_path = input;
    info.detected = false;
    info
}

fn input_or_empty(prompt: &str, default: &str) -> anyhow::Result<Option<String>> {
    let value: String = dialoguer::Input::with_theme(&theme())
        .with_prompt(prompt)
        .default(default.to_string())
        .interact_text()?;
    let value = value.trim().to_string();
    Ok((!value.is_empty()).then_some(value))
}

pub(super) fn prompt_memory(default: Option<&str>) -> Option<String> {
    input_or_empty(
        "Memory limit (e.g. 2g, 512m) — leave empty for no limit",
        default.unwrap_or(""),
    )
    .ok()
    .flatten()
}

pub(super) fn prompt_cpus(default: Option<&str>) -> Option<String> {
    input_or_empty(
        "CPU limit (e.g. 2, 1.5) — leave empty for no limit",
        default.unwrap_or(""),
    )
    .ok()
    .flatten()
}

pub(super) fn prompt_extra_mounts(default: &[String]) -> Vec<String> {
    let raw = input_or_empty(
        "Extra mounts (host:container, comma-separated) — leave empty for none",
        &default.join(", "),
    )
    .ok()
    .flatten()
    .unwrap_or_default();
    split_csv(&raw)
}

pub(super) fn prompt_wayland(default: bool) -> bool {
    confirm_default("Wayland support?", default)
}

pub(super) fn prompt_x11(default: bool) -> bool {
    confirm_default("X11 application support (uses Wayland)?", default)
}

pub(super) fn prompt_audio(default: bool) -> bool {
    confirm_default("Audio support (PipeWire/PulseAudio)?", default)
}

pub(super) fn prompt_dbus(default: bool) -> bool {
    confirm_default("D-Bus session bus access?", default)
}

pub(super) fn confirm_default(prompt: &str, default: bool) -> bool {
    dialoguer::Confirm::with_theme(&theme())
        .with_prompt(prompt)
        .default(default)
        .interact()
        .expect("failed to get confirmation")
}

pub(super) fn prompt_gpu(default: GpuMode) -> GpuMode {
    let items = ["auto", "enabled (DRI)", "nvidia", "disabled"];
    let default_index = match default {
        GpuMode::Auto => 0,
        GpuMode::Enabled => 1,
        GpuMode::Nvidia => 2,
        GpuMode::Disabled => 3,
    };
    let selection = dialoguer::Select::with_theme(&theme())
        .with_prompt("GPU acceleration")
        .items(&items)
        .default(default_index)
        .interact()
        .expect("failed to get GPU selection");
    match selection {
        0 => GpuMode::Auto,
        1 => GpuMode::Enabled,
        2 => GpuMode::Nvidia,
        _ => GpuMode::Disabled,
    }
}

pub(super) fn prompt_integration_extras(
    default_notify: bool,
    default_clipboard: bool,
    default_xdg_open: bool,
    default_ssh_agent: bool,
    default_git_identity: bool,
    default_gpg_agent: bool,
) -> (bool, bool, bool, bool, bool, bool) {
    let items = [
        "notify         (desktop notifications passthrough)",
        "clipboard      (wl-copy/wl-paste passthrough)",
        "xdg_open       (open URIs on the host)",
        "ssh_agent      (forward SSH_AUTH_SOCK)",
        "git_identity   (host git name/email and safe.directory)",
        "gpg_agent      (forward the GPG agent socket)",
    ];
    let defaults = [
        default_notify,
        default_clipboard,
        default_xdg_open,
        default_ssh_agent,
        default_git_identity,
        default_gpg_agent,
    ];
    let selections: Vec<usize> = dialoguer::MultiSelect::with_theme(&theme())
        .with_prompt("Integration extras (space to toggle, enter to confirm)")
        .items(&items)
        .defaults(&defaults)
        .interact()
        .expect("failed to get integration selection");
    (
        selections.contains(&0),
        selections.contains(&1),
        selections.contains(&2),
        selections.contains(&3),
        selections.contains(&4),
        selections.contains(&5),
    )
}

pub(super) fn prompt_xdg_dirs(current: &XdgDirConfig) -> XdgDirConfig {
    let items = [
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
        "Desktop",
        "Projects",
    ];
    let current_values = [
        &current.documents,
        &current.downloads,
        &current.pictures,
        &current.music,
        &current.videos,
        &current.desktop,
        &current.projects,
    ];
    let defaults: Vec<bool> = current_values
        .iter()
        .map(|value| value.is_enabled())
        .collect();
    let selections: Vec<usize> = dialoguer::MultiSelect::with_theme(&theme())
        .with_prompt("XDG directories to share (space to toggle, enter to confirm)")
        .items(&items)
        .defaults(&defaults)
        .interact()
        .expect("failed to get XDG directory selection");
    XdgDirConfig {
        documents: xdg_value(current_values[0], selections.contains(&0)),
        downloads: xdg_value(current_values[1], selections.contains(&1)),
        pictures: xdg_value(current_values[2], selections.contains(&2)),
        music: xdg_value(current_values[3], selections.contains(&3)),
        videos: xdg_value(current_values[4], selections.contains(&4)),
        desktop: xdg_value(current_values[5], selections.contains(&5)),
        projects: xdg_value(current_values[6], selections.contains(&6)),
    }
}

/// Keep a configured read-write choice when the directory stays enabled.
fn xdg_value(current: &XdgDirValue, selected: bool) -> XdgDirValue {
    if !selected {
        return XdgDirValue::Simple(false);
    }
    match current {
        XdgDirValue::Detailed { read_write, .. } => XdgDirValue::Detailed {
            enabled: true,
            read_write: *read_write,
        },
        XdgDirValue::Simple(_) => XdgDirValue::Simple(true),
    }
}

pub(super) fn prompt_export(current: &ExportConfig) -> anyhow::Result<ExportConfig> {
    let apps: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Apps to export to the host menu (comma-separated; empty for none)")
        .default(current.apps.join(", "))
        .interact_text()?;
    let bins: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Binaries to shim into ~/.local/bin (comma-separated; empty for none)")
        .default(current.bins.join(", "))
        .interact_text()?;
    Ok(ExportConfig {
        apps: split_csv(&apps),
        bins: split_csv(&bins),
    })
}

pub(super) fn prompt_network(current: &NetworkConfig, x11: bool) -> anyhow::Result<NetworkConfig> {
    let mut modes: Vec<(NetworkMode, &str)> = vec![
        (
            NetworkMode::Pasta,
            "pasta       — user-space NAT (recommended)",
        ),
        (NetworkMode::Private, "private     — loopback only"),
        (NetworkMode::Host, "host        — share the host network"),
        (NetworkMode::Bridge, "bridge      — podman bridge"),
        (
            NetworkMode::Slirp4netns,
            "slirp4netns — user-space NAT (legacy)",
        ),
        (NetworkMode::None, "none        — no network (offline)"),
    ];
    if x11 {
        modes.retain(|(mode, _)| *mode != NetworkMode::Host);
    }
    let mut selected_mode = current.mode;
    if current.offline {
        selected_mode = NetworkMode::None;
    }
    if x11 && selected_mode == NetworkMode::Host {
        selected_mode = NetworkMode::Pasta;
    }
    let default_index = modes
        .iter()
        .position(|(mode, _)| *mode == selected_mode)
        .unwrap_or(0);
    let labels: Vec<&str> = modes.iter().map(|(_, label)| *label).collect();
    let selection = dialoguer::Select::with_theme(&theme())
        .with_prompt("Network mode")
        .items(&labels)
        .default(default_index)
        .interact()
        .expect("failed to get network mode");
    let mode = modes[selection].0;

    // `none` and the old separate offline toggle mean the same thing here:
    // no network. Keeping one prompt avoids asking twice.
    let ports = if matches!(mode, NetworkMode::None | NetworkMode::Host) {
        Vec::new()
    } else {
        let raw: String = dialoguer::Input::with_theme(&theme())
            .with_prompt("Publish ports (host:container, comma-separated; empty for none)")
            .default(current.ports.join(", "))
            .interact_text()?;
        let mut ports = Vec::new();
        for port in split_csv(&raw) {
            if valid_port(&port) {
                ports.push(port);
            } else {
                eprintln!("  Ignoring invalid port mapping '{port}' (expected host:container).");
            }
        }
        ports
    };

    Ok(NetworkConfig {
        mode,
        offline: false,
        ports,
    })
}

pub(super) fn prompt_env_forward(current: &[String]) -> anyhow::Result<Vec<String>> {
    let raw: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Host environment variables to forward (comma-separated; empty for none)")
        .default(current.join(", "))
        .interact_text()?;
    Ok(split_csv(&raw))
}

pub(super) fn prompt_shared_caches(current: &SharedCachesConfig) -> SharedCachesConfig {
    let names: Vec<&str> = builtin_cache_list().collect();
    let items: Vec<String> = names
        .iter()
        .map(|name| format!("{name:<10} — {}", cache_hint(name)))
        .collect();
    let defaults: Vec<bool> = names
        .iter()
        .map(|name| builtin_cache_enabled(&current.builtins, name))
        .collect();
    let selections: Vec<usize> = dialoguer::MultiSelect::with_theme(&theme())
        .with_prompt("Shared package caches (space to toggle, enter to confirm)")
        .items(&items)
        .defaults(&defaults)
        .interact()
        .expect("failed to get shared cache selection");

    let mut next = current.clone();
    for (index, name) in names.iter().enumerate() {
        set_builtin_cache(&mut next.builtins, name, selections.contains(&index));
    }
    next
}

pub(super) fn prompt_hardware(current: &HardwareConfig) -> HardwareConfig {
    let items = [
        "kvm       — nested virtualisation / Android emulators",
        "joystick  — gamepads (/dev/input, /dev/uinput)",
        "webcam    — /dev/video*, /dev/media*",
        "serial    — microcontrollers (/dev/ttyUSB*, /dev/ttyACM*)",
        "yubikey   — smartcards and 2FA (pcscd, /dev/hidraw*)",
        "usb       — adb, fastboot, SDR (broad; /dev/bus/usb)",
    ];
    let defaults = [
        current.kvm,
        current.joystick,
        current.webcam,
        current.serial,
        current.yubikey,
        current.usb,
    ];
    let selections: Vec<usize> = dialoguer::MultiSelect::with_theme(&theme())
        .with_prompt("Hardware passthrough (space to toggle, enter to confirm)")
        .items(&items)
        .defaults(&defaults)
        .interact()
        .expect("failed to get hardware selection");
    HardwareConfig {
        kvm: selections.contains(&0),
        joystick: selections.contains(&1),
        webcam: selections.contains(&2),
        serial: selections.contains(&3),
        yubikey: selections.contains(&4),
        usb: selections.contains(&5),
    }
}

pub(super) fn prompt_host_exec(current: &HostExecConfig) -> anyhow::Result<HostExecConfig> {
    let enabled = confirm_default(
        "Allow the container to run selected commands on the host (host_exec)?",
        current.enabled,
    );
    if !enabled {
        return Ok(HostExecConfig::default());
    }

    let existing = current.allowlist.clone().unwrap_or_default();
    let defaults: Vec<bool> = host_exec::SUGGESTIONS
        .iter()
        .map(|suggestion| {
            existing
                .get(suggestion.alias)
                .is_some_and(|entry| entry.path() == suggestion.path)
        })
        .collect();
    let items: Vec<String> = host_exec::SUGGESTIONS
        .iter()
        .map(|suggestion| {
            format!(
                "{:<12} {:<24} — {}",
                suggestion.alias, suggestion.path, suggestion.hint
            )
        })
        .collect();
    let selections: Vec<usize> = dialoguer::MultiSelect::with_theme(&theme())
        .with_prompt("Allowed host commands (space to toggle, enter to confirm)")
        .items(&items)
        .defaults(&defaults)
        .interact()
        .expect("failed to get host-exec selection");

    let mut allowlist: BTreeMap<String, HostExecEntry> = BTreeMap::new();
    for index in selections {
        let suggestion = &host_exec::SUGGESTIONS[index];
        allowlist.insert(
            suggestion.alias.to_string(),
            HostExecEntry::Simple(suggestion.path.to_string()),
        );
    }

    let custom_current = existing
        .iter()
        .filter(|(alias, entry)| {
            !host_exec::SUGGESTIONS
                .iter()
                .any(|s| s.alias == alias.as_str() && entry.path() == s.path)
        })
        .map(|(alias, entry)| format!("{alias}={}", entry.path()))
        .collect::<Vec<_>>()
        .join(", ");
    let custom: String = dialoguer::Input::with_theme(&theme())
        .with_prompt("Custom entries (alias=/absolute/path, comma-separated; empty for none)")
        .default(custom_current)
        .interact_text()?;
    for pair in split_csv(&custom) {
        let Some((alias, path)) = pair.split_once('=') else {
            eprintln!("  Ignoring '{pair}' (expected alias=path).");
            continue;
        };
        let alias = alias.trim();
        let path = path.trim();
        if alias.is_empty() || path.is_empty() {
            eprintln!("  Ignoring '{pair}' (expected alias=path).");
            continue;
        }
        allowlist.insert(alias.to_string(), HostExecEntry::Simple(path.to_string()));
    }

    if allowlist.is_empty() {
        eprintln!("  host_exec needs at least one command; leaving it disabled.");
        return Ok(HostExecConfig::default());
    }

    let cwd_items = [
        "map     — translate the guest working directory",
        "home    — start commands in the host home",
        "refuse  — refuse a working directory",
    ];
    let cwd_default = match current.cwd {
        HostExecCwd::Map => 0,
        HostExecCwd::Home => 1,
        HostExecCwd::Refuse => 2,
    };
    let cwd_selection = dialoguer::Select::with_theme(&theme())
        .with_prompt("host_exec working directory policy")
        .items(&cwd_items)
        .default(cwd_default)
        .interact()
        .expect("failed to get host-exec cwd");
    let cwd = match cwd_selection {
        0 => HostExecCwd::Map,
        1 => HostExecCwd::Home,
        _ => HostExecCwd::Refuse,
    };

    Ok(HostExecConfig {
        enabled: true,
        allowlist: Some(allowlist),
        cwd,
    })
}

pub(super) fn prompt_lifecycle(quadlet: bool, autostart: bool) -> (bool, bool) {
    let quadlet = confirm_default("Quadlet + systemd management?", quadlet);
    let autostart = if quadlet {
        confirm_default("Auto-start at login?", autostart)
    } else {
        false
    };
    (quadlet, autostart)
}

pub(super) fn prompt_on_stop(default: OnStop) -> OnStop {
    let items = [
        "keep    (container stays stopped until started again)",
        "remove  (auto-clean container on stop)",
    ];
    let default_index = match default {
        OnStop::Keep => 0,
        OnStop::Remove => 1,
    };
    let selection = dialoguer::Select::with_theme(&theme())
        .with_prompt("On-stop behavior")
        .items(&items)
        .default(default_index)
        .interact()
        .expect("failed to get on_stop selection");
    if selection == 0 {
        OnStop::Keep
    } else {
        OnStop::Remove
    }
}

pub(super) fn prompt_auto_update(config: &Config) -> bool {
    let is_prebuilt = matches!(
        config.image.source(),
        crate::config::ImageSource::Prebuilt { .. }
    );
    if !is_prebuilt {
        let enabled = confirm_default(
            "Auto-update image? (only works with prebuilt images)",
            config.lifecycle.auto_update,
        );
        if enabled {
            eprintln!(
                "Warning: auto_update is enabled but the image is built from source. Auto-update requires a prebuilt image."
            );
        }
        return enabled;
    }
    confirm_default("Auto-update image?", config.lifecycle.auto_update)
}

pub(super) fn prompt_auto_checkpoint(default: bool) -> bool {
    confirm_default(
        "Checkpoint before updates and rebuilds (enables rollback)?",
        default,
    )
}

fn split_csv(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

/// A port mapping is accepted when both the host and container sides are
/// numbers. `ip:host:container` is allowed, matching the validator's shape.
fn valid_port(spec: &str) -> bool {
    let Some((host_part, container_port)) = spec.rsplit_once(':') else {
        return false;
    };
    if container_port.parse::<u16>().is_err() {
        return false;
    }
    host_part
        .rsplit_once(':')
        .map_or(host_part, |(_, port)| port)
        .parse::<u16>()
        .is_ok()
}

fn builtin_cache_enabled(caches: &BuiltinCaches, name: &str) -> bool {
    match name {
        "cargo" => caches.cargo,
        "npm" => caches.npm,
        "pnpm" => caches.pnpm,
        "pip" => caches.pip,
        "uv" => caches.uv,
        "yarn" => caches.yarn,
        "bun" => caches.bun,
        "composer" => caches.composer,
        "maven" => caches.maven,
        "gradle" => caches.gradle,
        "ccache" => caches.ccache,
        "go" => caches.go,
        "rustup" => caches.rustup,
        "mbx" => caches.mbx,
        _ => false,
    }
}

fn set_builtin_cache(caches: &mut BuiltinCaches, name: &str, enabled: bool) {
    match name {
        "cargo" => caches.cargo = enabled,
        "npm" => caches.npm = enabled,
        "pnpm" => caches.pnpm = enabled,
        "pip" => caches.pip = enabled,
        "uv" => caches.uv = enabled,
        "yarn" => caches.yarn = enabled,
        "bun" => caches.bun = enabled,
        "composer" => caches.composer = enabled,
        "maven" => caches.maven = enabled,
        "gradle" => caches.gradle = enabled,
        "ccache" => caches.ccache = enabled,
        "go" => caches.go = enabled,
        "rustup" => caches.rustup = enabled,
        "mbx" => caches.mbx = enabled,
        _ => {}
    }
}

fn cache_hint(name: &str) -> &'static str {
    match name {
        "cargo" => "Rust registries",
        "npm" => "Node packages",
        "pnpm" => "pnpm store",
        "pip" => "Python packages",
        "uv" => "uv cache",
        "yarn" => "Yarn caches",
        "bun" => "Bun cache",
        "composer" => "PHP packages",
        "maven" => "Java packages",
        "gradle" => "Gradle caches",
        "ccache" => "C/C++ builds",
        "go" => "Go modules",
        "rustup" => "Rust toolchains",
        "mbx" => "mbx cache",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_package_manager_dnf() {
        assert_eq!(
            detect_package_manager("fedora:44"),
            crate::config::PackageManager::Dnf
        );
        assert_eq!(
            detect_package_manager("centos:stream"),
            crate::config::PackageManager::Dnf
        );
        assert_eq!(
            detect_package_manager("registry.fedoraproject.org/fedora:41"),
            crate::config::PackageManager::Dnf
        );
    }

    #[test]
    fn detect_package_manager_pacman() {
        assert_eq!(
            detect_package_manager("archlinux:latest"),
            crate::config::PackageManager::Pacman
        );
        assert_eq!(
            detect_package_manager("cachyos:latest"),
            crate::config::PackageManager::Pacman
        );
        assert_eq!(
            detect_package_manager("manjaro:latest"),
            crate::config::PackageManager::Pacman
        );
    }

    #[test]
    fn detect_package_manager_apt() {
        assert_eq!(
            detect_package_manager("ubuntu:26.04"),
            crate::config::PackageManager::Apt
        );
        assert_eq!(
            detect_package_manager("debian:bookworm"),
            crate::config::PackageManager::Apt
        );
    }

    #[test]
    fn detect_package_manager_apk() {
        assert_eq!(
            detect_package_manager("alpine:latest"),
            crate::config::PackageManager::Apk
        );
    }

    #[test]
    fn detect_package_manager_fallback() {
        assert_eq!(
            detect_package_manager("unknown:latest"),
            crate::config::PackageManager::Dnf
        );
    }

    #[test]
    fn split_csv_trims_and_drops_empty_values() {
        assert_eq!(
            split_csv(" 8080:80, ,3000:3000 "),
            vec!["8080:80", "3000:3000"]
        );
        assert!(split_csv("  ,  ").is_empty());
    }

    #[test]
    fn valid_port_accepts_host_and_ip_forms() {
        assert!(valid_port("8080:80"));
        assert!(valid_port("127.0.0.1:8080:80"));
        assert!(!valid_port("8080"));
        assert!(!valid_port("http:80"));
        assert!(!valid_port("8080:http"));
    }

    #[test]
    fn xdg_value_keeps_an_existing_read_write_choice() {
        let current = XdgDirValue::Detailed {
            enabled: true,
            read_write: true,
        };
        assert!(matches!(
            xdg_value(&current, true),
            XdgDirValue::Detailed {
                enabled: true,
                read_write: true
            }
        ));
        assert!(matches!(
            xdg_value(&current, false),
            XdgDirValue::Simple(false)
        ));
        assert!(matches!(
            xdg_value(&XdgDirValue::Simple(false), true),
            XdgDirValue::Simple(true)
        ));
    }

    #[test]
    fn builtin_cache_toggle_is_injective() {
        let mut caches = BuiltinCaches::default();
        for name in builtin_cache_list() {
            set_builtin_cache(&mut caches, name, true);
            assert!(builtin_cache_enabled(&caches, name), "{name}");
            set_builtin_cache(&mut caches, name, false);
            assert!(!builtin_cache_enabled(&caches, name), "{name}");
        }
    }

    #[test]
    fn host_exec_suggestions_are_unique_and_absolute() {
        let mut aliases = std::collections::BTreeSet::new();
        for suggestion in host_exec::SUGGESTIONS {
            assert!(aliases.insert(suggestion.alias), "{}", suggestion.alias);
            assert!(suggestion.path.starts_with('/'), "{}", suggestion.path);
        }
    }
}
