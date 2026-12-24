use serde::{Deserialize, Serialize};

use crate::config::defaults::is_false;
use crate::config::enums::{CapPreset, UsernsMode};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum SecretEntry {
    Simple(String),
    Detailed {
        name: String,
        #[serde(default = "default_secret_type")]
        #[serde(rename = "type")]
        secret_type: SecretType,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        #[serde(default = "default_secret_source")]
        source: SecretSource,
        /// Source-specific input. Host credential file for `systemd`/`file`
        /// (`LoadCredential=` / `LoadCredentialEncrypted=`), the host
        /// environment variable name for `env`, or the host shell command
        /// for `cmd`. Required for those sources.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// Read `path` with `LoadCredentialEncrypted=` instead of
        /// `LoadCredential=`. Only meaningful with `systemd`/`file`.
        #[serde(default, skip_serializing_if = "is_false")]
        encrypted: bool,
        /// For `type = "mount"`: also expose the container path of the
        /// mounted secret in this environment variable (never the value).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<String>,
    },
}

fn default_secret_type() -> SecretType {
    SecretType::Env
}
fn default_secret_source() -> SecretSource {
    SecretSource::Podman
}

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum SecretType {
    #[default]
    Env,
    Mount,
}

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum SecretSource {
    /// Read an existing entry from the podman secret store.
    #[default]
    Podman,
    /// `LoadCredential=` from a host-side credential file.
    Systemd,
    /// `LoadCredential=` from a plain host file path (`path`).
    File,
    /// Materialize the value of host environment variable `path` into the
    /// podman secret store on `podbox enable`.
    Env,
    /// Materialize the standard output of host command `path` into the
    /// podman secret store on `podbox enable` (trusted definitions only).
    Cmd,
}

impl SecretSource {
    /// Stable lowercase spelling used in config files, docs, and the
    /// project trust surface.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::Systemd => "systemd",
            Self::File => "file",
            Self::Env => "env",
            Self::Cmd => "cmd",
        }
    }

    /// True when the container reads the value from the podman secret
    /// store (as-is or materialized by `podbox enable`).
    pub fn is_podman_store(self) -> bool {
        matches!(self, Self::Podman | Self::Env | Self::Cmd)
    }

    /// True when codegen maps a host credential file via `LoadCredential=`.
    pub fn is_host_file(self) -> bool {
        matches!(self, Self::Systemd | Self::File)
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct SecurityConfig {
    #[serde(default)]
    pub apparmor: Option<String>,
    #[serde(default)]
    pub seccomp: Option<String>,
    #[serde(
        default = "crate::config::defaults::default_true",
        skip_serializing_if = "crate::config::defaults::is_true"
    )]
    pub security_label_disable: bool,
    #[serde(
        default = "crate::config::defaults::default_true",
        skip_serializing_if = "crate::config::defaults::is_true"
    )]
    pub no_new_privileges: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only_rootfs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userns: Option<UsernsMode>,
    #[serde(default, skip_serializing_if = "is_default_cap_preset")]
    pub cap_preset: CapPreset,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cap_add: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<SecretEntry>,
}

impl SecurityConfig {
    /// True when the section is exactly what an absent `[security]` table
    /// means; written TOML then omits the header entirely.
    pub fn is_default(&self) -> bool {
        self.apparmor.is_none()
            && self.seccomp.is_none()
            && self.security_label_disable
            && self.no_new_privileges
            && !self.read_only_rootfs
            && self.userns.is_none()
            && is_default_cap_preset(&self.cap_preset)
            && self.cap_add.is_empty()
            && self.secrets.is_empty()
    }
}

fn is_default_cap_preset(v: &CapPreset) -> bool {
    *v == CapPreset::Default
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            apparmor: None,
            seccomp: None,
            security_label_disable: true,
            no_new_privileges: true,
            read_only_rootfs: false,
            userns: None,
            cap_preset: CapPreset::Default,
            cap_add: Vec::new(),
            secrets: Vec::new(),
        }
    }
}
