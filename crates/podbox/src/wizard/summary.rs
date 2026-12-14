use std::collections::BTreeSet;

use crate::config::{
    Config, GpuMode, HostExecConfig, HostExecCwd, ImageSource, NetworkMode, OnStop,
};

pub(super) fn print_summary(config: &Config, name: &str) {
    let image_type = match config.image.source() {
        ImageSource::Prebuilt { ref_str } => format!("prebuilt ({ref_str})"),
        ImageSource::Build { base } => format!("build from {base}"),
    };
    let lifecycle = if config.lifecycle.quadlet {
        let extras = vec![
            config.lifecycle.autostart.then_some("autostart"),
            config.lifecycle.auto_update.then_some("auto-update"),
            config.lifecycle.auto_checkpoint.then_some("checkpoint"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        if extras.is_empty() {
            "quadlet".to_string()
        } else {
            format!("quadlet ({extras})")
        }
    } else {
        "manual".to_string()
    };
    let on_stop = match config.lifecycle.on_stop {
        OnStop::Keep => "keep",
        OnStop::Remove => "remove",
    };
    let gpu = match config.integration.gpu {
        GpuMode::Auto => "auto",
        GpuMode::Enabled => "enabled",
        GpuMode::Disabled => "disabled",
        GpuMode::Nvidia => "nvidia",
    };

    println!("\n── Summary ──");
    println!("  Name:        {name}");
    println!("  Image:       {image_type}");
    println!("  Shell:       {}", config.container.shell);
    println!("  Home:        {}", config.container.home.display());
    if let Some(ref mem) = config.container.memory {
        println!("  Memory:      {mem}");
    }
    if let Some(ref cpus) = config.container.cpus {
        println!("  CPUs:        {cpus}");
    }
    if !config.container.mounts.extra.is_empty() {
        println!(
            "  Mounts:      {}",
            config.container.mounts.extra.join(", ")
        );
    }
    if !config.container.env.forward.is_empty() {
        println!(
            "  Env:         forward {}",
            config.container.env.forward.join(", ")
        );
    }

    println!("  Network:     {}", network_summary(config));

    println!("  Integration:");
    println!(
        "    wayland: {}, x11: {}, audio: {}, dbus: {}, gpu: {gpu}",
        config.integration.wayland,
        config.integration.x11,
        config.integration.audio,
        config.integration.dbus
    );
    let extras = [
        config.integration.notify.then_some("notify"),
        config
            .integration
            .clipboard
            .allows_set()
            .then_some("clipboard"),
        config.integration.xdg_open.enabled.then_some("xdg_open"),
        config.integration.ssh_agent.then_some("ssh_agent"),
        config.integration.git_identity.then_some("git_identity"),
        config.integration.gpg_agent.then_some("gpg_agent"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !extras.is_empty() {
        println!("    extras:    {}", extras.join(", "));
    }
    let sync = [
        config.integration.sync_themes.then_some("themes"),
        config.integration.sync_icons.then_some("icons"),
        config.integration.sync_fonts.then_some("fonts"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !sync.is_empty() {
        println!("    sync:      {}", sync.join(", "));
    }
    let xdg_count = [
        config.integration.xdg_dirs.documents.is_enabled(),
        config.integration.xdg_dirs.downloads.is_enabled(),
        config.integration.xdg_dirs.pictures.is_enabled(),
        config.integration.xdg_dirs.music.is_enabled(),
        config.integration.xdg_dirs.videos.is_enabled(),
        config.integration.xdg_dirs.desktop.is_enabled(),
        config.integration.xdg_dirs.projects.is_enabled(),
    ]
    .iter()
    .filter(|&&enabled| enabled)
    .count();
    println!("    xdg dirs:  {xdg_count} shared");
    if !config.integration.export.apps.is_empty() {
        println!(
            "    exports:   apps: {}",
            config.integration.export.apps.join(", ")
        );
    }
    if !config.integration.export.bins.is_empty() {
        println!(
            "               bins: {}",
            config.integration.export.bins.join(", ")
        );
    }

    let caches: BTreeSet<&str> = config
        .storage
        .shared_caches
        .enabled_paths()
        .iter()
        .map(|path| path.cache)
        .collect();
    if !caches.is_empty() {
        println!(
            "  Caches:      {}",
            caches.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    println!(
        "  Host exec:   {}",
        host_exec_summary(&config.integration.host_exec)
    );

    let hardware = hardware_summary(config);
    if !hardware.is_empty() {
        println!("  Hardware:    {hardware}");
    }

    println!("  Lifecycle:   {lifecycle} (on_stop: {on_stop})");
    println!();
}

fn network_summary(config: &Config) -> String {
    let mode = match config.network.mode {
        NetworkMode::Host => "host",
        NetworkMode::Bridge => "bridge",
        NetworkMode::None => "none",
        NetworkMode::Pasta => "pasta",
        NetworkMode::Slirp4netns => "slirp4netns",
        NetworkMode::Private => "private",
    };
    let mut parts = vec![mode.to_string()];
    if config.network.offline {
        parts.push("offline".into());
    }
    if !config.network.ports.is_empty() {
        parts.push(format!("ports {}", config.network.ports.join(", ")));
    }
    parts.join(", ")
}

fn host_exec_summary(host_exec: &HostExecConfig) -> String {
    if !host_exec.enabled {
        return "disabled".to_string();
    }
    let commands = host_exec
        .allowlist
        .as_ref()
        .map(|allowlist| allowlist.keys().cloned().collect::<Vec<_>>().join(", "))
        .filter(|commands| !commands.is_empty())
        .unwrap_or_else(|| "(no commands)".to_string());
    let cwd = match host_exec.cwd {
        HostExecCwd::Map => "map",
        HostExecCwd::Home => "home",
        HostExecCwd::Refuse => "refuse",
    };
    format!("{commands} (cwd: {cwd})")
}

fn hardware_summary(config: &Config) -> String {
    [
        config.integration.hardware.kvm.then_some("kvm"),
        config.integration.hardware.joystick.then_some("joystick"),
        config.integration.hardware.webcam.then_some("webcam"),
        config.integration.hardware.serial.then_some("serial"),
        config.integration.hardware.yubikey.then_some("yubikey"),
        config.integration.hardware.usb.then_some("usb"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// Render the reach summary shown before the review: what this config
/// lets the container touch on the host, and (for the big switches) what
/// it keeps off. Hand-rolled from config fields — the doctor's exposure
/// summary (`commands/runtime/doctor/exposure.rs`) lives in the binary
/// crate and prints rather than computing, so it cannot be reused from
/// the library wizard; keep the two in sync by eye.
pub(super) fn print_reach_summary(config: &Config) {
    let mut can: Vec<String> = Vec::new();
    let mut cannot: Vec<String> = Vec::new();

    if config.integration.wayland {
        can.push("the Wayland display socket".to_string());
    } else {
        cannot.push("the Wayland display".to_string());
    }
    if config.integration.audio {
        can.push("the PipeWire/PulseAudio socket".to_string());
    } else {
        cannot.push("host audio".to_string());
    }
    if config.integration.dbus {
        let talk = config.dbus_effective_talk();
        can.push(format!(
            "the host D-Bus session bus (talk list: {})",
            if talk.is_empty() {
                "none".to_string()
            } else {
                talk.join(", ")
            }
        ));
    } else {
        cannot.push("the D-Bus session bus".to_string());
    }
    if config.integration.gpu != GpuMode::Disabled {
        can.push(format!("the GPU ({:?})", config.integration.gpu));
    }
    if config.integration.notify {
        can.push("host notifications".to_string());
    }
    match config.integration.clipboard {
        crate::config::ClipboardAccess::Off => {}
        crate::config::ClipboardAccess::WriteOnly => {
            can.push("the host clipboard (write-only)".to_string());
        }
        crate::config::ClipboardAccess::Full => {
            can.push("the host clipboard (read and write)".to_string());
        }
    }
    if config.integration.xdg_open.enabled {
        can.push(format!(
            "host URI handlers via xdg-open ({})",
            config.integration.xdg_open.scheme_list().join(", ")
        ));
    }
    if config.integration.ssh_agent {
        can.push("the SSH agent socket".to_string());
    }
    if config.integration.gpg_agent {
        can.push("the GPG agent socket".to_string());
    }
    if config.integration.git_identity {
        can.push("the host git identity (user.name/user.email)".to_string());
    }
    for mount in &config.container.mounts.extra {
        can.push(format!("host path {mount}"));
    }
    for (name, value) in xdg_dir_entries(config) {
        if value.is_enabled() {
            let mode = match value {
                crate::config::XdgDirValue::Detailed {
                    read_write: true, ..
                } => "read-write",
                _ => "read-only",
            };
            can.push(format!("~/{name} ({mode})"));
        }
    }
    let hardware = hardware_summary(config);
    if !hardware.is_empty() {
        can.push(format!("hardware devices: {hardware}"));
    }
    if config.integration.host_exec.enabled {
        let aliases = config
            .integration
            .host_exec
            .allowlist
            .as_ref()
            .map(|list| list.keys().cloned().collect::<Vec<_>>().join(", "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(none allowed)".to_string());
        can.push(format!("run host commands: {aliases}"));
    } else {
        cannot.push("run commands on the host (host-exec off)".to_string());
    }
    match config.network.effective_mode() {
        NetworkMode::Host => can.push("the host network namespace".to_string()),
        NetworkMode::None => cannot.push("any network".to_string()),
        mode => {
            let ports = if config.network.ports.is_empty() {
                "no published ports".to_string()
            } else {
                format!("published ports {}", config.network.ports.join(", "))
            };
            can.push(format!("network mode {mode} ({ports})"));
        }
    }
    if !config.project.mount.is_unset() {
        can.push(format!(
            "the project root (mount: {})",
            config.project.mount.as_str()
        ));
    }

    println!("\nThis container CAN reach:");
    if can.is_empty() {
        println!("  (nothing beyond its own home directory)");
    } else {
        for line in &can {
            println!("  • {line}");
        }
    }
    if !cannot.is_empty() {
        println!("It cannot reach: {}", cannot.join("; "));
    }
    println!();
}

fn xdg_dir_entries(config: &Config) -> [(&'static str, &crate::config::XdgDirValue); 7] {
    let dirs = &config.integration.xdg_dirs;
    [
        ("Documents", &dirs.documents),
        ("Downloads", &dirs.downloads),
        ("Pictures", &dirs.pictures),
        ("Music", &dirs.music),
        ("Videos", &dirs.videos),
        ("Desktop", &dirs.desktop),
        ("Projects", &dirs.projects),
    ]
}
