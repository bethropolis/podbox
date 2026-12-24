//! Host-exposure summary for `podbox doctor`.
//!
//! Extracted verbatim from `doctor.rs`; see `super` for the check surface.

use owo_colors::{OwoColorize, Stream};

use crate::config::{ClipboardAccess, Config};

/// Plain-language summary of what this container can reach on the host.
/// Printed after the checks so exposure can be audited at a glance.
/// Container-specific rows (home, network, mounts) are at the bottom.
pub(crate) fn print_exposure_summary(config: &Config) {
    let on = |b: bool| if b { "enabled" } else { "off" }.to_string();
    let active = crate::config::read_active_context();
    let is_active = active.as_deref() == Some(config.container.name.as_str());
    let title = if is_active {
        format!(
            "Host exposure — container '{}' (active)",
            config.container.name
        )
    } else {
        format!("Host exposure — container '{}'", config.container.name)
    };
    println!(
        "\n{}",
        title.if_supports_color(Stream::Stdout, |s| s.bold())
    );
    let line = |k: &str, v: String| println!("  {k:<22} {v}");

    // Integration / host-level first
    line("Wayland (GUI)", on(config.integration.wayland));
    if config.integration.x11 {
        line(
            "X11",
            "per-container xwayland-satellite (isolated X server; X clients in this container see each other)".to_string(),
        );
    }
    line("Audio (PipeWire)", on(config.integration.audio));
    line("GPU", format!("{:?}", config.integration.gpu));
    line(
        "D-Bus",
        if config.integration.dbus {
            format!("proxied; talk list: {}", {
                let talk = config.dbus_effective_talk();
                if talk.is_empty() {
                    "none".to_string()
                } else {
                    talk.join(", ")
                }
            })
        } else {
            "off".to_string()
        },
    );
    line(
        "Clipboard",
        match config.integration.clipboard {
            ClipboardAccess::Off => "off".to_string(),
            ClipboardAccess::WriteOnly => {
                "write-only (container can copy to the host clipboard, not read it)".to_string()
            }
            ClipboardAccess::Full => "full (two-way copy and paste)".to_string(),
        },
    );
    line("Notifications", on(config.integration.notify));
    line(
        "URL opening (xdg-open)",
        on(config.integration.xdg_open.enabled),
    );
    line("SSH agent socket", on(config.integration.ssh_agent));
    line("GPG agent socket", on(config.integration.gpg_agent));
    match (
        &config.integration.host_exec.enabled,
        &config.integration.host_exec.allowlist,
    ) {
        (true, Some(list)) if !list.is_empty() => {
            line("Host exec", "ENABLED".to_string());
            let mut entries: Vec<_> = list.iter().collect();
            entries.sort_by_key(|(k, _)| *k);
            for (alias, entry) in entries {
                let shim = if entry.shim_enabled() { "yes" } else { "no" };
                let guard = match entry.args_policy() {
                    Some(policy) => format!(
                        "args: allow=[{}] deny=[{}]",
                        policy.allow.join(", "),
                        policy.deny.join(", ")
                    ),
                    None if entry.filter_enabled() => "filter: ON (sanitized)".into(),
                    None => "filter: OFF (unfiltered)".into(),
                };
                // Keep alignment pleasant without over-formatting: bullet line
                println!(
                    "    • {:<12} → {:<28} [shim: {}, {}]",
                    alias,
                    entry.path(),
                    shim,
                    guard
                );
            }
        }
        (true, Some(_)) => {
            line("Host exec", "ENABLED - allowlist empty".to_string());
        }
        (true, None) => {
            line("Host exec", "ENABLED - no allowlist?".to_string());
        }
        (false, _) => {
            line("Host exec", "off".to_string());
        }
    }
    // Hardware presets
    {
        let hw = &config.integration.hardware;
        let enabled: Vec<&str> = [
            hw.joystick.then_some("joystick"),
            hw.webcam.then_some("webcam"),
            hw.yubikey.then_some("yubikey"),
            hw.serial.then_some("serial"),
            hw.kvm.then_some("kvm"),
            hw.usb.then_some("usb"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if enabled.is_empty() {
            line("Hardware presets", "none".to_string());
        } else {
            line("Hardware presets", enabled.join(", "));
        }
    }
    // Secrets
    if config.security.secrets.is_empty() {
        line("Secrets", "none".to_string());
    } else {
        line("Secrets", "declared".to_string());
        for secret in &config.security.secrets {
            match secret {
                crate::config::SecretEntry::Simple(_) => {
                    println!("    • declared secret (env, podman)");
                }
                crate::config::SecretEntry::Detailed {
                    secret_type,
                    source,
                    ..
                } => {
                    let src = match source {
                        crate::config::SecretSource::Podman => "podman",
                        crate::config::SecretSource::Systemd => "systemd",
                        crate::config::SecretSource::File => "file",
                        crate::config::SecretSource::Env => "env",
                        crate::config::SecretSource::Cmd => "cmd",
                    };
                    println!("    • declared {secret_type:?} secret ({src})");
                }
            }
        }
    }
    // Provision steps: anything other than applied/orphaned is incomplete.
    let provision_rows = crate::commands::provision::classify(config);
    if provision_rows.is_empty() {
        line("Provision steps", "none".to_string());
    } else {
        let incomplete = provision_rows
            .iter()
            .filter(|row| !row.state.is_complete())
            .count();
        line(
            "Provision steps",
            if incomplete == 0 {
                format!("{} declared, all applied", config.provision.len())
            } else {
                format!(
                    "{} declared, {incomplete} incomplete",
                    config.provision.len()
                )
            },
        );
        for row in &provision_rows {
            println!("    • {} ({})", row.name, row.state.as_str());
        }
    }
    // Container-specific at the bottom
    line(
        "Home directory",
        format!(
            "{} (persistent container storage)",
            config.container.home.display()
        ),
    );
    line(
        "Network",
        if config.network.mode == crate::config::NetworkMode::Host {
            "host mode - container shares the host's network stack".to_string()
        } else {
            format!(
                "{} ({})",
                config.network.mode,
                if config.network.ports.is_empty() {
                    "no published ports".to_string()
                } else {
                    format!("published ports: {}", config.network.ports.join(", "))
                }
            )
        },
    );
    line(
        "Extra mounts",
        if config.container.mounts.extra.is_empty() {
            "none".to_string()
        } else {
            config.container.mounts.extra.join(", ")
        },
    );
}
