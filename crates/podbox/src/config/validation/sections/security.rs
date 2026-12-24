use crate::config::{Config, SecretEntry, SecretSource, SecretType};

use super::super::values::is_valid_env_key;

pub fn validate_secrets(config: &Config, errors: &mut Vec<String>) {
    // systemd-credential secrets become LoadCredential= names and
    // /run/secrets/<name> file names: reject path separators and
    // parent references, require the host-side path, and require a
    // valid variable name when the target becomes Environment=KEY=….
    for (i, entry) in config.security.secrets.iter().enumerate() {
        let (name, secret_type, target, source, path, env) = match entry {
            SecretEntry::Simple(name) => (
                name,
                &SecretType::Env,
                None,
                &SecretSource::Podman,
                None,
                None,
            ),
            SecretEntry::Detailed {
                name,
                secret_type,
                target,
                source,
                path,
                env,
                ..
            } => (
                name,
                secret_type,
                target.as_ref(),
                source,
                path.as_ref(),
                env.as_ref(),
            ),
        };
        let prefix = format!("security.secrets[{i}]");
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.split('/').any(|part| part == "..")
        {
            errors.push(format!(
                "{prefix}.name: '{name}' is not a safe credential filename (no '/', '\\\\' or '..')"
            ));
        }
        if *secret_type == SecretType::Env
            && let Some(t) = target
            && !is_valid_env_key(t)
        {
            errors.push(format!(
                "{prefix}.target: '{t}' must be a valid environment variable name"
            ));
        }
        match source {
            SecretSource::Podman => {}
            SecretSource::Systemd | SecretSource::File => match path {
                Some(p) if !p.trim().is_empty() => {}
                _ => errors.push(format!(
                    "{prefix}.path: required with source = \"{}\" (host-side credential file)",
                    if *source == SecretSource::Systemd {
                        "systemd"
                    } else {
                        "file"
                    }
                )),
            },
            SecretSource::Env => match path {
                Some(p) if is_valid_env_key(p.trim()) => {}
                Some(p) => errors.push(format!(
                    "{prefix}.path: '{p}' must be a valid host environment variable name with source = \"env\""
                )),
                None => errors.push(format!(
                    "{prefix}.path: required with source = \"env\" (host environment variable name)"
                )),
            },
            SecretSource::Cmd => match path {
                Some(p) if !p.trim().is_empty() => {}
                _ => errors.push(format!(
                    "{prefix}.path: required with source = \"cmd\" (host command whose stdout is the secret)"
                )),
            },
        }
        if let Some(var) = env {
            if *secret_type != SecretType::Mount {
                errors.push(format!(
                    "{prefix}.env: only valid for type = \"mount\" (env secrets already name their variable in target)"
                ));
            }
            if !is_valid_env_key(var) {
                errors.push(format!(
                    "{prefix}.env: '{var}' must be a valid environment variable name"
                ));
            }
        }
    }
}
