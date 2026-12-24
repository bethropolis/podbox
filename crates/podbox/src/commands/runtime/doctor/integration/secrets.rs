//! Secret credential checks: podman store membership, host-file
//! passthrough, env/cmd materialization inputs, and exposure warnings.

use crate::config::{Config, SecretEntry, SecretSource};

use super::super::Check;

pub(crate) fn check_secrets(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    if config.security.secrets.is_empty() {
        return out;
    }

    // ── secrets: verify podman-backed secrets exist / host inputs are set ──
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["secret", "ls", "--format", "{{.Name}}"]),
    );
    let available: std::collections::HashSet<String> = match output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => std::collections::HashSet::new(),
    };
    for secret in &config.security.secrets {
        let (name, source, path) = match secret {
            SecretEntry::Simple(n) => (n.as_str(), SecretSource::Podman, None),
            SecretEntry::Detailed {
                name, source, path, ..
            } => (name.as_str(), *source, path.as_deref()),
        };
        let label = format!("secret: {name}");
        match source {
            SecretSource::Systemd => {
                out.push(Check::new(&label, "pass", "systemd credential passthrough"));
            }
            SecretSource::File => {
                out.push(Check::new(
                    &label,
                    "pass",
                    "host file credential passthrough",
                ));
            }
            SecretSource::Env => {
                let var = path.unwrap_or_default();
                if var.is_empty() || std::env::var(var).is_err() {
                    out.push(Check::new(
                        &label,
                        "warn",
                        format!(
                            "host environment variable '{var}' is not set — `podbox enable` cannot materialize it"
                        ),
                    ));
                } else {
                    out.push(Check::new(
                        &label,
                        "pass",
                        format!(
                            "host environment variable '{var}' is set (materialized on enable)"
                        ),
                    ));
                }
            }
            SecretSource::Cmd => {
                out.push(Check::new(
                    &label,
                    "pass",
                    "host command output is materialized into the podman store on `podbox enable`",
                ));
            }
            SecretSource::Podman => {
                if available.contains(name) {
                    out.push(Check::new(&label, "pass", "found in podman secret store"));
                } else {
                    out.push(Check::new(
                        &label,
                        "fail",
                        format!("missing — create with `podman secret create {name} -`"),
                    ));
                }
            }
        }
    }

    out.extend(exposure_warnings(config));
    out
}

/// Warnings for secrets configured alongside host-reaching integrations.
pub(super) fn exposure_warnings(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    if config.security.secrets.is_empty() {
        return out;
    }
    if config.network.mode == crate::config::NetworkMode::Host {
        out.push(Check::new(
            "secret exposure",
            "warn",
            "secrets are passed to a container sharing the host network (network.mode = \"host\") — any host-network listener can reach them",
        ));
    }
    if config.integration.host_exec.enabled {
        out.push(Check::new(
            "secret exposure",
            "warn",
            "host-exec is enabled while secrets are configured — host-exec commands run on the host as your user, where the secret sources live",
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(extra: &str) -> Config {
        Config::parse(&format!(
            "[image]\nbase = \"fedora:41\"\nname = \"x\"\n\
             [container]\nname = \"x\"\nhome = \"~/x\"\n{extra}"
        ))
        .unwrap()
    }

    #[test]
    fn exposure_warnings_flag_host_network_and_host_exec_beside_secrets() {
        let plain = config("[[security.secrets]]\nname = \"s\"\nsource = \"env\"\npath = \"S\"\n");
        assert!(exposure_warnings(&plain).is_empty());

        let host_net = config(
            "[[security.secrets]]\nname = \"s\"\nsource = \"env\"\npath = \"S\"\n\
             [network]\nmode = \"host\"\n",
        );
        let warnings = exposure_warnings(&host_net);
        assert!(
            warnings
                .iter()
                .any(|c| c.name == "secret exposure" && c.message.contains("host network")),
            "{warnings:?}"
        );

        let host_exec = config(
            "[[security.secrets]]\nname = \"s\"\nsource = \"env\"\npath = \"S\"\n\
             [integration.host_exec]\nenabled = true\n\
             [integration.host_exec.allowlist]\ngit = \"/usr/bin/git\"\n",
        );
        let warnings = exposure_warnings(&host_exec);
        assert!(
            warnings
                .iter()
                .any(|c| c.name == "secret exposure" && c.message.contains("host-exec")),
            "{warnings:?}"
        );

        let no_secrets = config(
            "[network]\nmode = \"host\"\n[integration.host_exec]\nenabled = true\n\
             [integration.host_exec.allowlist]\ngit = \"/usr/bin/git\"\n",
        );
        assert!(exposure_warnings(&no_secrets).is_empty());
    }
}
