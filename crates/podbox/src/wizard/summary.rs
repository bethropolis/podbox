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
        config.integration.clipboard.then_some("clipboard"),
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

pub(super) fn preview_and_confirm(toml: &str) -> bool {
    println!("{toml}\n");
    dialoguer::Confirm::with_theme(&dialoguer::theme::ColorfulTheme::default())
        .with_prompt("Write to config file?")
        .default(true)
        .interact()
        .expect("failed to get confirmation")
}
