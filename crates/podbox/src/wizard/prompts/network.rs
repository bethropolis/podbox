//! Network phase: mode select plus the publish-ports input, with inline
//! re-ask when a port mapping is malformed.

use anyhow::Result;

use crate::config::{Config, NetworkConfig, NetworkMode};

use super::split_list;
use crate::wizard::prompter::{Prompter, Question};

pub(crate) fn prompt_network_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
) -> Result<()> {
    println!("\n── Network ──\n");
    config.network = prompt_network(prompter, &config.network, config.integration.x11)?;
    Ok(())
}

pub(crate) fn prompt_network(
    prompter: &mut dyn Prompter,
    current: &NetworkConfig,
    x11: bool,
) -> Result<NetworkConfig> {
    let mut modes: Vec<(NetworkMode, &str)> = vec![
        (
            NetworkMode::Pasta,
            "pasta       — user-space NAT (recommended)",
        ),
        (NetworkMode::Private, "private     — loopback only"),
        (NetworkMode::Host, "! host      — share the host network"),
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
    let selection = prompter.select(
        &Question::with_help(
            "Network mode",
            "! host networking shares the host's network namespace (no isolation, no published ports)",
        ),
        &labels,
        default_index,
    )?;
    let mode = modes[selection].0;

    // `none` and the old separate offline toggle mean the same thing here:
    // no network. Keeping one prompt avoids asking twice.
    let ports = if matches!(mode, NetworkMode::None | NetworkMode::Host) {
        Vec::new()
    } else {
        prompt_ports(prompter, &current.ports)?
    };

    Ok(NetworkConfig {
        mode,
        offline: false,
        ports,
    })
}

/// Publish-ports input with re-ask: every entry must be `host:container`
/// (or `ip:host:container`) with numeric ports.
pub(crate) fn prompt_ports(prompter: &mut dyn Prompter, current: &[String]) -> Result<Vec<String>> {
    let mut default = current.join(", ");
    loop {
        let raw = prompter.input(
            &Question::new("Publish ports (host:container, comma/space-separated; empty for none)"),
            &default,
        )?;
        let entries = split_list(&raw);
        let invalid: Vec<&String> = entries.iter().filter(|p| !valid_port(p)).collect();
        if invalid.is_empty() {
            if !entries.is_empty() {
                println!(
                    "  {} port mapping(s): {}",
                    entries.len(),
                    entries.join(", ")
                );
            }
            return Ok(entries);
        }
        eprintln!(
            "  invalid port mapping(s): {} (expected host:container, e.g. 8080:80); try again.",
            invalid
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        // Re-ask from the entries that were valid so far, not the raw junk.
        default = entries
            .iter()
            .filter(|p| valid_port(p))
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
    }
}

/// A port mapping is accepted when both the host and container sides are
/// numbers. `ip:host:container` is allowed, matching the validator's shape.
pub(crate) fn valid_port(spec: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_port_accepts_host_and_ip_forms() {
        assert!(valid_port("8080:80"));
        assert!(valid_port("127.0.0.1:8080:80"));
        assert!(!valid_port("8080"));
        assert!(!valid_port("http:80"));
        assert!(!valid_port("8080:http"));
    }
}
