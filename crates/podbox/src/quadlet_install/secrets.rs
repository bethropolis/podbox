//! Materialize `source = "env" | "cmd"` secrets into the podman secret
//! store when Quadlet units are installed (`podbox enable` / `create`).

use anyhow::{Context, Result, bail};

use crate::config::{Config, SecretEntry, SecretSource};

/// Sync host-sourced secrets (`env` reads a host environment variable, `cmd`
/// runs a host command) into the podman store with `--replace`.
///
/// Dry-run prints `would: sync podman secret '<name>' from ...` and runs
/// nothing. Secret values travel on stdin only — never argv, logs, or error
/// text. A project definition reaches this point only after its trust gate
/// has accepted the risk surface (`podbox enable`/`create` are Trusted).
pub(crate) fn materialize(config: &Config, dry_run: bool) -> Result<()> {
    for secret in &config.security.secrets {
        let SecretEntry::Detailed {
            name, source, path, ..
        } = secret
        else {
            continue;
        };
        if !matches!(*source, SecretSource::Env | SecretSource::Cmd) {
            continue;
        }
        let path = path.as_deref().unwrap_or_default().trim();
        if dry_run {
            let from = match source {
                SecretSource::Env => format!("environment variable '{path}'"),
                _ => "the configured host command".to_string(),
            };
            crate::ui::would(&format!("sync podman secret '{name}' from {from}"));
            continue;
        }

        let value: Vec<u8> = match source {
            SecretSource::Env => {
                if path.is_empty() {
                    bail!("secret '{name}': source = \"env\" needs an environment variable name");
                }
                std::env::var(path)
                    .with_context(|| {
                        format!("secret '{name}': host environment variable '{path}' is not set")
                    })?
                    .into_bytes()
            }
            SecretSource::Cmd => {
                if path.is_empty() {
                    bail!("secret '{name}': source = \"cmd\" needs a host command");
                }
                let output = crate::process::run_piped("sh", &crate::process::args(&["-c", path]))
                    .with_context(|| format!("secret '{name}': failed to run host command"))?;
                if !output.status.success() {
                    bail!(
                        "secret '{name}': host command exited {}: {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                }
                let mut bytes = output.stdout;
                while matches!(bytes.last(), Some(b'\n' | b'\r')) {
                    bytes.pop();
                }
                bytes
            }
            _ => continue,
        };

        let output = crate::process::run_piped_with_stdin(
            "podman",
            &crate::process::args(&["secret", "create", "--replace", name, "-"]),
            &value,
        )
        .with_context(|| format!("secret '{name}': failed to run `podman secret create`"))?;
        if !output.status.success() {
            bail!(
                "secret '{name}': `podman secret create` failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
    }
    Ok(())
}
