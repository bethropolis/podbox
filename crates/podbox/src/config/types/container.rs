use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::defaults::{default_shell, is_default_mounts, is_default_shell};
use crate::config::enums::ServiceRestart;
use crate::error::PodboxError;

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ContainerConfig {
    pub name: String,
    #[serde(deserialize_with = "deserialize_home")]
    pub home: PathBuf,
    #[serde(default = "default_shell", skip_serializing_if = "is_default_shell")]
    pub shell: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<String>,
    /// systemd slice for this container's service cgroup.
    #[serde(
        default = "default_container_slice",
        skip_serializing_if = "is_default_container_slice"
    )]
    pub slice: String,
    /// systemd CPU scheduling weight (1..=10000).
    #[serde(
        default = "default_cpu_weight",
        skip_serializing_if = "is_default_cpu_weight"
    )]
    pub cpu_weight: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reload_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "is_default_mounts")]
    pub mounts: MountConfig,
    #[serde(default, skip_serializing_if = "ContainerEnvConfig::is_empty")]
    pub env: ContainerEnvConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, ServiceConfig>,
}

/// A validated `container.name`: the runtime name podman and systemd see.
///
/// Constructed only through [`ContainerName::parse`], which delegates to
/// `validate_container_name("container", ..)`, so a `ContainerName` can
/// never carry a value that is unsafe as a path, unit name or podman
/// argument. The serde field `ContainerConfig::name` stays a plain
/// `String` (the TOML shape is unchanged); this newtype is the boundary
/// type produced by `Config::runtime_name`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContainerName(String);

impl ContainerName {
    /// Parse and validate a container name.
    ///
    /// Errors are exactly those of
    /// `validate_container_name("container", s)` — a
    /// [`PodboxError::InvalidName`] with kind `"container"`.
    pub fn parse(s: &str) -> Result<Self, PodboxError> {
        crate::config::validate_container_name("container", s)?;
        Ok(Self(s.to_string()))
    }

    /// The name as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ContainerName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ContainerName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for ContainerName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<ContainerName> for String {
    fn from(name: ContainerName) -> String {
        name.0
    }
}

impl PartialEq<str> for ContainerName {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for ContainerName {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<String> for ContainerName {
    fn eq(&self, other: &String) -> bool {
        &self.0 == other
    }
}

impl PartialEq<ContainerName> for String {
    fn eq(&self, other: &ContainerName) -> bool {
        self == &other.0
    }
}

// Untagged so the short form serializes as a plain `name = "command"`
// string and the detailed form as a table — exactly what the custom
// reader accepts, and what the original (externally tagged) output
// could not express in TOML.
#[derive(Debug, Serialize, Clone)]
#[serde(untagged)]
pub enum ServiceConfig {
    Short(String),
    Detailed(ServiceDetailConfig),
}

// Custom deserialization so a typo inside the detailed table (for
// example `restart = "sometimes"`) surfaces the table error — which
// lists the valid values — instead of the opaque "data did not match
// any variant of untagged enum" that `#[serde(untagged)]` produces.
impl<'de> Deserialize<'de> for ServiceConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = toml::Value::deserialize(deserializer)?;
        match value {
            toml::Value::String(command) => Ok(Self::Short(command)),
            toml::Value::Table(_) => value
                .try_into::<ServiceDetailConfig>()
                .map(Self::Detailed)
                .map_err(serde::de::Error::custom),
            other => Err(serde::de::Error::custom(format!(
                "expected a command string or a service table, got {}",
                other.type_str()
            ))),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ServiceDetailConfig {
    pub command: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "is_default_restart")]
    pub restart: ServiceRestart,
}

fn is_default_restart(restart: &ServiceRestart) -> bool {
    *restart == ServiceRestart::default()
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ContainerEnvConfig {
    #[serde(flatten)]
    pub values: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward: Vec<String>,
}

/// Resolve a `container.shell` value to the binary path terminals expect in
/// `$SHELL`. Accepts full paths verbatim; well-known names map to their
/// distro-standard locations. Anything else yields `None` (no derivation).
fn shell_binary(shell: &str) -> Option<String> {
    if shell.contains('/') {
        return Some(shell.to_string());
    }
    match shell {
        "bash" => Some("/bin/bash".into()),
        "fish" => Some("/usr/bin/fish".into()),
        "zsh" => Some("/bin/zsh".into()),
        "sh" => Some("/bin/sh".into()),
        _ => None,
    }
}

impl ContainerConfig {
    /// Effective container environment: explicit `[container.env]` values
    /// plus engine-derived defaults for well-known variables the config
    /// already implies. Explicit values always win.
    ///
    /// Current derivations (first of a general mechanism — add more here as
    /// new "config already says it" variables emerge):
    /// - `SHELL` from `container.shell`, so terminals, `enter`, and GUI
    ///   apps agree without repeating the path in every TOML.
    pub fn effective_env(&self) -> BTreeMap<String, String> {
        let mut out = self.env.values.clone();
        if !out.contains_key("SHELL") {
            if let Some(path) = shell_binary(&self.shell) {
                out.insert("SHELL".into(), path);
            }
        }
        out
    }
}

impl ContainerEnvConfig {
    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.forward.is_empty()
    }
}

impl std::ops::Deref for ContainerEnvConfig {
    type Target = BTreeMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}

fn default_container_slice() -> String {
    "podbox.slice".into()
}
fn is_default_container_slice(value: &String) -> bool {
    value == "podbox.slice"
}
fn default_cpu_weight() -> u16 {
    200
}
fn is_default_cpu_weight(value: &u16) -> bool {
    *value == 200
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct MountConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

/// One parsed `host:container[:opts]` entry from [`MountConfig::extra`].
///
/// The container segment is the first `:`-separated segment after the host
/// that starts with `/`; everything before it (rejoined with `:`) is the
/// host side — a path, a `~/…` spelling, a volume name, or empty — and
/// everything after it is the option list, split on `,`. Searching from the
/// second segment on is what lets an absolute host path
/// (`/srv/data:/data`) parse: its own leading `/` belongs to the host, not
/// to a container path. [`Display`](std::fmt::Display) rejoins the pieces
/// losslessly for normal inputs, so a parsed mount can be handed back to
/// podman exactly as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountSpec {
    /// Host side: bind path, `~`-spelling, volume name, or (rarely) empty.
    pub host: String,
    /// Container-side absolute path the host side is mounted at.
    pub container: String,
    /// Trailing mount options (`ro`, `rw`, `z`, `U=true`, …), in order.
    pub opts: Vec<String>,
}

impl MountSpec {
    /// Parse a `host:container[:opts]` mount string.
    ///
    /// Returns `None` when no segment after the host starts with `/` or
    /// `~/` — there is no container path to mount at, which callers have
    /// always treated as "not a usable mount" rather than guessing.
    pub fn parse(mount: &str) -> Option<MountSpec> {
        let segments: Vec<&str> = mount.split(':').collect();
        // The host occupies everything before the container segment, so the
        // search starts at the second segment: a lone `/path` is a host
        // with no container side, not a container mount.
        let container_index = segments
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, segment)| {
                segment.starts_with('/') || segment.starts_with("~/") || **segment == "~"
            })
            .map(|(index, _)| index)?;
        // Options may themselves contain `:` (e.g. `U=true` spellings ride
        // after the commas in practice, but a stray colon must not lose
        // bytes): rejoin, then split the option list on `,` only.
        let opts = if container_index + 1 < segments.len() {
            segments[container_index + 1..]
                .join(":")
                .split(',')
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        Some(MountSpec {
            host: segments[..container_index].join(":"),
            container: segments[container_index].to_string(),
            opts,
        })
    }

    /// Whether `opt` appears verbatim in the option list (`"ro"`, `"z"`, …).
    pub fn has_opt(&self, opt: &str) -> bool {
        self.opts.iter().any(|candidate| candidate == opt)
    }
}

impl std::fmt::Display for MountSpec {
    /// Rejoin as `host:container[:opts]` — the inverse of
    /// [`MountSpec::parse`] for normal inputs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.host, self.container)?;
        if !self.opts.is_empty() {
            write!(f, ":{}", self.opts.join(","))?;
        }
        Ok(())
    }
}

/// Store `container.home` verbatim. Tilde expansion is deferred to
/// `Config::from_merged` (via `expand_tilde_with`) so the home directory
/// can be injected at parse time (`Config::parse_with_home`) without
/// mutating the process environment; production parses expand with
/// `dirs::home_dir()` there, before migrations, defaults and validation
/// run — the same point relative to validation as the old
/// deserialize-time expansion. Callers deserialize through
/// `Config::parse`/`from_merged`, never bare serde, so `home` is always
/// expanded before use.
fn deserialize_home<'de, D>(deserializer: D) -> std::result::Result<PathBuf, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let path = String::deserialize(deserializer)?;
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::{ContainerName, MountSpec};
    use crate::error::PodboxError;

    fn parse(mount: &str) -> MountSpec {
        MountSpec::parse(mount).unwrap_or_else(|| panic!("{mount:?} must parse"))
    }

    #[test]
    fn parses_host_and_container_without_opts() {
        let spec = parse("/srv/data:/data");
        assert_eq!(spec.host, "/srv/data");
        assert_eq!(spec.container, "/data");
        assert!(spec.opts.is_empty());
    }

    #[test]
    fn parses_a_single_read_only_opt() {
        let spec = parse("/srv/data:/data:ro");
        assert_eq!(spec.container, "/data");
        assert_eq!(spec.opts, ["ro"]);
        assert!(spec.has_opt("ro"));
        assert!(!spec.has_opt("rw"));
    }

    #[test]
    fn parses_comma_separated_opts() {
        let spec = parse("/srv/data:/data:rw,z");
        assert_eq!(spec.opts, ["rw", "z"]);
    }

    #[test]
    fn parses_a_volume_name_host() {
        // Named volumes have no slash on the host side; the container
        // segment is still the first one starting with `/`.
        let spec = parse("myvol:/data:ro");
        assert_eq!(spec.host, "myvol");
        assert_eq!(spec.container, "/data");
        assert_eq!(spec.opts, ["ro"]);
    }

    #[test]
    fn parses_a_tilde_host() {
        let spec = parse("~/data:/data");
        assert_eq!(spec.host, "~/data");
        assert_eq!(spec.container, "/data");
    }

    #[test]
    fn parses_a_tilde_container() {
        // Container-side `~/` spellings are accepted (codegen expands them
        // to the container home), matching pre-MountSpec validation.
        let spec = parse("~/work:~/work:z");
        assert_eq!(spec.host, "~/work");
        assert_eq!(spec.container, "~/work");
        assert_eq!(spec.opts, ["z"]);
    }

    #[test]
    fn parses_an_empty_host() {
        let spec = parse(":/data:ro");
        assert_eq!(spec.host, "");
        assert_eq!(spec.container, "/data");
    }

    #[test]
    fn no_absolute_container_segment_means_no_mount() {
        // No separator at all, a relative container path, and a lone
        // absolute host path all lack a container side.
        assert_eq!(MountSpec::parse("/srv/data"), None);
        assert_eq!(MountSpec::parse("host:relative"), None);
        assert_eq!(MountSpec::parse("hostonly"), None);
        assert_eq!(MountSpec::parse(""), None);
    }

    #[test]
    fn rejoins_losslessly() {
        for mount in [
            "/srv/data:/data",
            "/srv/data:/data:ro",
            "/srv/data:/data:rw,z",
            "myvol:/data:ro",
            "~/data:/home/user/data:z",
            ":/data",
            "/srv/my data:/data with space:ro",
        ] {
            assert_eq!(parse(mount).to_string(), mount, "round-trip of {mount:?}");
        }
    }

    #[test]
    fn an_opt_containing_a_colon_stays_one_opt() {
        // Options are split on `,` only after rejoining, so a colon inside
        // the tail is preserved rather than truncating the mount.
        let spec = parse("/srv/data:/data:rw,U=true:other");
        assert_eq!(spec.opts, ["rw", "U=true:other"]);
        assert_eq!(spec.to_string(), "/srv/data:/data:rw,U=true:other");
    }

    #[test]
    fn container_name_parse_round_trips() {
        for good in ["dev", "my-box_2", "a.b", "Work", "9lives"] {
            let name =
                ContainerName::parse(good).unwrap_or_else(|e| panic!("{good:?} must parse: {e}"));
            assert_eq!(name.as_str(), good);
            assert_eq!(name.to_string(), good);
            assert_eq!(AsRef::<str>::as_ref(&name), good);
            assert_eq!(&*name, good);
            assert_eq!(name.len(), good.len());
            assert_eq!(String::from(name.clone()), good);
            assert_eq!(name, good);
            assert_eq!(name, good.to_string());
            assert_eq!(good.to_string(), name);
        }
    }

    #[test]
    fn container_name_parse_rejects_unsafe_names_like_validate_container_name() {
        // Error parity with `validate_container_name("container", ..)`.
        for bad in ["", ".", "..", "-x", "a/b", "a b", ".hidden", "a\0b"] {
            let err = ContainerName::parse(bad).expect_err(&format!("{bad:?} must not parse"));
            assert!(
                matches!(&err, PodboxError::InvalidName { kind: "container", name } if name.as_str() == bad),
                "{bad:?} must fail as InvalidName(container): {err:?}"
            );
            assert!(
                crate::config::validate_container_name("container", bad).is_err(),
                "{bad:?} must fail validation"
            );
        }
        assert!(ContainerName::parse(&"a".repeat(63)).is_ok());
        assert!(ContainerName::parse(&"a".repeat(64)).is_err());
    }

    #[test]
    fn runtime_name_is_the_parsed_container_name() {
        let cfg = crate::config::Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"dev-box\"\nhome = \"~/env\"\n",
        )
        .unwrap();
        assert_eq!(cfg.runtime_name(), ContainerName::parse("dev-box").unwrap());
        assert_eq!(cfg.runtime_name().as_str(), "dev-box");
    }

    #[test]
    fn runtime_name_uses_the_derived_project_name() {
        // A nameless `.podbox.toml` gets its derived (guaranteed-valid)
        // name injected at load; `runtime_name` must surface that value.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".podbox.toml"),
            "[image]\nbase = \"fedora:44\"\n[container]\nhome = \"~/env\"\n",
        )
        .unwrap();
        let cfg = crate::config::Config::load(&dir.path().join(".podbox.toml")).unwrap();
        let derived = crate::config::project::derived_project_name(dir.path());
        assert_eq!(cfg.runtime_name().as_str(), derived);
        assert_eq!(cfg.runtime_name(), ContainerName::parse(&derived).unwrap());
    }
}
