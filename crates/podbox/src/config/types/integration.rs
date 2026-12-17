use std::fmt;

use serde::{Deserialize, Serialize};

use crate::config::defaults::{is_default_gpu, is_default_host_exec, is_false};
use crate::config::enums::{GpuMode, XdgDirValue};

use super::host_exec::HostExecConfig;
use super::xdg_open::{XdgOpenConfig, is_default_xdg_open};

/// How far clipboard sharing reaches. Splits the old boolean into the two
/// directions the host actually grants, so a container can be allowed to
/// copy *to* the host clipboard without being allowed to read it.
///
/// TOML spellings: `true`/`"full"` is [`Full`](Self::Full), `false`/`"off"`
/// is [`Off`](Self::Off), and `"write-only"` is [`WriteOnly`](Self::WriteOnly).
/// Serializing writes the canonical form — `Full` as `true`, `WriteOnly` as
/// `"write-only"`, `Off` as `false` (and the field's
/// `skip_serializing_if` keeps `Off` out of written TOML entirely).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, strum::VariantNames)]
#[strum(serialize_all = "kebab-case")]
pub enum ClipboardAccess {
    /// No clipboard sharing in either direction (the default).
    #[default]
    Off,
    /// The container may set the host clipboard (`wl-copy` /
    /// `ClipboardSet`) but may not read it back.
    WriteOnly,
    /// Two-way sharing: the container may both set and read the host
    /// clipboard. This is what the old `clipboard = true` meant.
    Full,
}

impl ClipboardAccess {
    /// Whether the container may copy text *to* the host clipboard.
    pub const fn allows_set(&self) -> bool {
        matches!(self, Self::WriteOnly | Self::Full)
    }

    /// Whether the container may read the host clipboard.
    pub const fn allows_read(&self) -> bool {
        matches!(self, Self::Full)
    }

    /// The string token naming this access level (`"off"`, `"write-only"`,
    /// or `"full"`), as served to the Studio's select.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::WriteOnly => "write-only",
            Self::Full => "full",
        }
    }
}

impl fmt::Display for ClipboardAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ClipboardAccess {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de;

        struct ClipboardAccessVisitor;

        impl<'de> de::Visitor<'de> for ClipboardAccessVisitor {
            type Value = ClipboardAccess;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("true, false, \"write-only\", \"full\", or \"off\"")
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> Result<ClipboardAccess, E> {
                Ok(if v {
                    ClipboardAccess::Full
                } else {
                    ClipboardAccess::Off
                })
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<ClipboardAccess, E> {
                match v {
                    "write-only" => Ok(ClipboardAccess::WriteOnly),
                    "full" => Ok(ClipboardAccess::Full),
                    "off" => Ok(ClipboardAccess::Off),
                    _ => Err(de::Error::unknown_variant(
                        v,
                        &["write-only", "full", "off"],
                    )),
                }
            }
        }

        deserializer.deserialize_any(ClipboardAccessVisitor)
    }
}

impl Serialize for ClipboardAccess {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            ClipboardAccess::Off => serializer.serialize_bool(false),
            ClipboardAccess::WriteOnly => serializer.serialize_str("write-only"),
            ClipboardAccess::Full => serializer.serialize_bool(true),
        }
    }
}

/// `Off` is the default, so written TOML omits the key entirely.
fn is_default_clipboard(access: &ClipboardAccess) -> bool {
    *access == ClipboardAccess::Off
}

/// Named aliases for OSC codes, so the common features read as words.
///
/// The grammar is deliberately open: any decimal OSC code is accepted, so a
/// standard published after this release works without a podbox change —
/// enable its code and emit it through the guest's generic `podbox_osc`
/// helper. Aliases only spare users from memorising the number; both the
/// alias and its numeric code gate the same sequence.
pub const TERMINAL_OSC_ALIASES: &[(&str, u32)] = &[("title", 0), ("container", 777)];

/// `osc` tokens that switch on a behaviour rather than a single code: the
/// guest's `notify-send` fallback picks the dialect the terminal speaks.
pub const TERMINAL_OSC_BEHAVIOURS: &[&str] = &["notify-fallback"];

/// Identity of one `osc` token, used for duplicate detection: `title` and
/// `"0"` name the same feature, while `notify-fallback` is not a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalOscToken<'a> {
    /// A decimal OSC code, optionally named by an alias.
    Code { code: u32, alias: Option<&'a str> },
    /// A named behaviour from [`TERMINAL_OSC_BEHAVIOURS`].
    Behaviour(&'a str),
}

/// Resolve one `osc` token: a decimal code (`"7"`, `"1337"`, `"4242"`), an
/// alias from [`TERMINAL_OSC_ALIASES`], or a behaviour from
/// [`TERMINAL_OSC_BEHAVIOURS`]. `None` is a typo.
pub fn terminal_osc_token(token: &str) -> Option<TerminalOscToken<'_>> {
    if let Some((alias, code)) = TERMINAL_OSC_ALIASES
        .iter()
        .find(|(alias, _)| *alias == token)
    {
        return Some(TerminalOscToken::Code {
            code: *code,
            alias: Some(alias),
        });
    }
    if let Some(behaviour) = TERMINAL_OSC_BEHAVIOURS
        .iter()
        .find(|behaviour| **behaviour == token)
    {
        return Some(TerminalOscToken::Behaviour(behaviour));
    }
    let code = token.parse::<u32>().ok()?;
    Some(TerminalOscToken::Code { code, alias: None })
}

/// Whether the host sends the container→host path map (`PODBOX_PATH_MAP`)
/// that guest OSC 7/8 reporting translates through.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, strum::VariantNames,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum TerminalPathMap {
    /// Build the map from the box's bind mounts (the default).
    #[default]
    Auto,
    /// Send no path map; the guest reports container paths verbatim.
    Off,
}

impl TerminalPathMap {
    /// The TOML token for this value (`"auto"` or `"off"`).
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }
}

impl fmt::Display for TerminalPathMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `Auto` is the default, so a default `path_map` stays out of written TOML.
fn is_default_terminal_path_map(path_map: &TerminalPathMap) -> bool {
    *path_map == TerminalPathMap::Auto
}

/// The `[integration.terminal]` table: terminal escape-sequence (OSC)
/// features the guest shell emits inside interactive sessions (spec 09).
/// Empty `osc` (the default) means no sequences; the host then sends no
/// `PODBOX_TERMINAL_OSC` and the guest snippet is a no-op.
///
/// Codes are open-ended on purpose: any decimal OSC code enables the
/// guest's generic `podbox_osc` emitter, so a standard newer than this
/// release needs configuration, not a podbox update.
#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq, Eq)]
pub struct TerminalConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub osc: Vec<String>,
    #[serde(default, skip_serializing_if = "is_default_terminal_path_map")]
    pub path_map: TerminalPathMap,
}

impl TerminalConfig {
    /// True when the section is exactly what an absent table means; written
    /// TOML then omits the `[integration.terminal]` header entirely.
    pub fn is_default(&self) -> bool {
        self.osc.is_empty() && is_default_terminal_path_map(&self.path_map)
    }

    /// The `PODBOX_TERMINAL_OSC` token list for the guest.
    ///
    /// Aliases stay words (older guest snippets gate on `title`/`container`),
    /// numeric codes are canonicalised, behaviours pass through, and the
    /// duplicate identities validation already rejects collapse to one entry.
    pub fn env_tokens(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for token in &self.osc {
            let canonical = match terminal_osc_token(token) {
                Some(TerminalOscToken::Code {
                    alias: Some(alias), ..
                }) => alias.to_string(),
                Some(TerminalOscToken::Code { code, alias: None }) => code.to_string(),
                Some(TerminalOscToken::Behaviour(behaviour)) => behaviour.to_string(),
                None => token.clone(),
            };
            if !out.contains(&canonical) {
                out.push(canonical);
            }
        }
        out
    }
}

fn is_default_terminal(terminal: &TerminalConfig) -> bool {
    terminal.is_default()
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct IntegrationConfig {
    #[serde(default, skip_serializing_if = "is_false")]
    pub git_identity: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wayland: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub x11: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub audio: bool,
    #[serde(default, skip_serializing_if = "is_default_gpu")]
    pub gpu: GpuMode,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dbus: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub notify: bool,
    #[serde(default, skip_serializing_if = "is_default_xdg_open")]
    pub xdg_open: XdgOpenConfig,
    #[serde(default, skip_serializing_if = "is_default_clipboard")]
    pub clipboard: ClipboardAccess,
    #[serde(default, skip_serializing_if = "is_default_host_exec")]
    pub host_exec: HostExecConfig,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ssh_agent: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub gpg_agent: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sync_fonts: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sync_icons: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sync_themes: bool,
    #[serde(default, skip_serializing_if = "is_default_hardware")]
    pub hardware: HardwareConfig,
    #[serde(default, skip_serializing_if = "is_default_xdg_dirs")]
    pub xdg_dirs: XdgDirConfig,
    #[serde(default, skip_serializing_if = "is_default_export")]
    pub export: ExportConfig,
    #[serde(default, skip_serializing_if = "is_default_terminal")]
    pub terminal: TerminalConfig,
}

impl Default for IntegrationConfig {
    fn default() -> Self {
        IntegrationConfig {
            git_identity: false,
            wayland: false,
            x11: false,
            audio: false,
            gpu: GpuMode::Auto,
            dbus: false,
            notify: false,
            xdg_open: XdgOpenConfig::default(),
            clipboard: ClipboardAccess::Off,
            host_exec: HostExecConfig::default(),
            ssh_agent: false,
            gpg_agent: false,
            sync_fonts: false,
            sync_icons: false,
            sync_themes: false,
            hardware: HardwareConfig::default(),
            xdg_dirs: XdgDirConfig::default(),
            export: ExportConfig::default(),
            terminal: TerminalConfig::default(),
        }
    }
}

impl IntegrationConfig {
    /// True when the section is exactly what an absent `[integration]`
    /// table means; written TOML then omits the header entirely.
    pub fn is_default(&self) -> bool {
        !self.git_identity
            && !self.wayland
            && !self.x11
            && !self.audio
            && is_default_gpu(&self.gpu)
            && !self.dbus
            && !self.notify
            && is_default_xdg_open(&self.xdg_open)
            && is_default_clipboard(&self.clipboard)
            && is_default_host_exec(&self.host_exec)
            && !self.ssh_agent
            && !self.gpg_agent
            && !self.sync_fonts
            && !self.sync_icons
            && !self.sync_themes
            && is_default_hardware(&self.hardware)
            && is_default_xdg_dirs(&self.xdg_dirs)
            && is_default_export(&self.export)
            && is_default_terminal(&self.terminal)
    }
}

/// The `off` representations a directory may carry: the plain-false
/// shorthand or the explicit disabled table.
fn is_default_xdg_dir_value(value: &XdgDirValue) -> bool {
    match value {
        XdgDirValue::Simple(false) => true,
        XdgDirValue::Detailed {
            enabled,
            read_write,
        } => !enabled && !read_write,
        _ => false,
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct XdgDirConfig {
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub documents: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub downloads: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub pictures: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub music: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub videos: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub desktop: XdgDirValue,
    #[serde(default, skip_serializing_if = "is_default_xdg_dir_value")]
    pub projects: XdgDirValue,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ExportConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bins: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq, Eq)]
pub struct HardwareConfig {
    #[serde(default, skip_serializing_if = "is_false")]
    pub joystick: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub webcam: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub yubikey: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub serial: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub kvm: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub usb: bool,
}

/// Table-level skips for sections the engine treats as absent when they
/// carry only defaults, so written TOML shows a `[table]` only once the
/// user configured something inside it.
fn is_default_hardware(hardware: &HardwareConfig) -> bool {
    *hardware == HardwareConfig::default()
}

fn is_default_xdg_dirs(xdg_dirs: &XdgDirConfig) -> bool {
    [
        &xdg_dirs.documents,
        &xdg_dirs.downloads,
        &xdg_dirs.pictures,
        &xdg_dirs.music,
        &xdg_dirs.videos,
        &xdg_dirs.desktop,
        &xdg_dirs.projects,
    ]
    .iter()
    .all(|value| is_default_xdg_dir_value(value))
}

fn is_default_export(export: &ExportConfig) -> bool {
    export.apps.is_empty() && export.bins.is_empty()
}

#[cfg(test)]
mod tests {
    use strum::VariantNames;

    use super::*;
    use crate::config::Config;

    fn config_with_clipboard(value: &str) -> Config {
        let toml = format!(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [integration]\nclipboard = {value}\n"
        );
        Config::parse(&toml).unwrap_or_else(|e| panic!("clipboard = {value} must parse: {e}"))
    }

    #[test]
    fn clipboard_bool_spellings_keep_their_old_meaning() {
        assert_eq!(
            config_with_clipboard("true").integration.clipboard,
            ClipboardAccess::Full
        );
        assert_eq!(
            config_with_clipboard("false").integration.clipboard,
            ClipboardAccess::Off
        );
    }

    #[test]
    fn clipboard_string_spellings_parse() {
        for (value, expected) in [
            ("\"write-only\"", ClipboardAccess::WriteOnly),
            ("\"full\"", ClipboardAccess::Full),
            ("\"off\"", ClipboardAccess::Off),
        ] {
            assert_eq!(config_with_clipboard(value).integration.clipboard, expected);
        }
    }

    #[test]
    fn clipboard_unknown_spelling_lists_the_valid_values() {
        let err = Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [integration]\nclipboard = \"read-only\"\n",
        )
        .expect_err("an unknown clipboard spelling must fail");
        // Parse errors wrap serde's detail in the "failed to parse
        // definition file" context; the valid values live in the chain.
        let msg = format!("{err:#}");
        for valid in ["write-only", "full", "off"] {
            assert!(msg.contains(valid), "error should list {valid}: {msg}");
        }
    }

    #[test]
    fn clipboard_access_gates_match_the_split() {
        assert!(!ClipboardAccess::Off.allows_set());
        assert!(!ClipboardAccess::Off.allows_read());
        assert!(ClipboardAccess::WriteOnly.allows_set());
        assert!(!ClipboardAccess::WriteOnly.allows_read());
        assert!(ClipboardAccess::Full.allows_set());
        assert!(ClipboardAccess::Full.allows_read());
        assert_eq!(ClipboardAccess::default(), ClipboardAccess::Off);
        assert_eq!(
            ClipboardAccess::VARIANTS,
            &["off", "write-only", "full"],
            "the Studio select is served these variant tokens"
        );
    }

    #[test]
    fn clipboard_serializes_canonically_and_off_stays_out_of_toml() {
        let toml_of = |access: ClipboardAccess| {
            let config = IntegrationConfig {
                clipboard: access,
                ..IntegrationConfig::default()
            };
            toml::to_string(&config).unwrap()
        };
        assert!(
            !toml_of(ClipboardAccess::Off).contains("clipboard"),
            "the default writes no clipboard key at all"
        );
        assert!(toml_of(ClipboardAccess::Full).contains("clipboard = true"));
        assert!(toml_of(ClipboardAccess::WriteOnly).contains("clipboard = \"write-only\""));
        // The canonical spellings parse back to the same access level.
        for (value, expected) in [
            ("true", ClipboardAccess::Full),
            ("\"write-only\"", ClipboardAccess::WriteOnly),
        ] {
            assert_eq!(config_with_clipboard(value).integration.clipboard, expected);
        }
    }

    fn config_with_terminal(tail: &str) -> Config {
        Config::parse(
            &(String::from(
                "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
                 [container]\nname = \"env\"\nhome = \"~/env\"\n",
            ) + tail),
        )
        .unwrap_or_else(|e| panic!("terminal config must parse: {e}"))
    }

    #[test]
    fn terminal_osc_tokens_parse_and_default_path_map_is_auto() {
        let cfg =
            config_with_terminal("[integration.terminal]\nosc = [\"7\", \"133\", \"title\"]\n");
        assert_eq!(
            cfg.integration.terminal.osc,
            vec!["7".to_string(), "133".to_string(), "title".to_string()]
        );
        assert_eq!(cfg.integration.terminal.path_map, TerminalPathMap::Auto);
        assert!(!cfg.integration.terminal.is_default());
    }

    #[test]
    fn terminal_path_map_off_parses_and_unknown_spelling_lists_valid_values() {
        let cfg = config_with_terminal("[integration.terminal]\npath_map = \"off\"\n");
        assert_eq!(cfg.integration.terminal.path_map, TerminalPathMap::Off);
        assert_eq!(TerminalPathMap::VARIANTS, &["auto", "off"]);
        let err = Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [integration.terminal]\npath_map = \"sometimes\"\n",
        )
        .expect_err("an unknown path_map spelling must fail");
        let msg = format!("{err:#}");
        for valid in ["auto", "off"] {
            assert!(msg.contains(valid), "error should list {valid}: {msg}");
        }
    }

    #[test]
    fn terminal_defaults_stay_out_of_written_toml() {
        let cfg = config_with_terminal("");
        assert!(cfg.integration.terminal.is_default());
        assert!(cfg.integration.is_default());
        let toml = toml::to_string(&cfg).unwrap();
        assert!(!toml.contains("terminal"), "{toml}");

        let cfg =
            config_with_terminal("[integration.terminal]\nosc = [\"7\"]\npath_map = \"off\"\n");
        let toml = toml::to_string(&cfg).unwrap();
        assert!(toml.contains("osc = [\"7\"]"), "{toml}");
        assert!(toml.contains("path_map = \"off\""), "{toml}");
    }

    #[test]
    fn terminal_osc_accepts_arbitrary_codes_and_canonicalises_env_tokens() {
        let cfg = config_with_terminal(
            "[integration.terminal]\nosc = [\"007\", \"4242\", \"title\", \"container\", \"notify-fallback\"]\n",
        );
        assert_eq!(
            cfg.integration.terminal.env_tokens(),
            ["7", "4242", "title", "container", "notify-fallback"],
            "numeric codes are canonical and the rest keep their spelling"
        );
    }

    #[test]
    fn terminal_osc_aliases_share_identity_with_their_codes() {
        for (alias, code) in TERMINAL_OSC_ALIASES {
            assert_eq!(
                terminal_osc_token(alias),
                Some(TerminalOscToken::Code {
                    code: *code,
                    alias: Some(alias)
                })
            );
            assert_eq!(
                terminal_osc_token(&code.to_string()),
                Some(TerminalOscToken::Code {
                    code: *code,
                    alias: None
                })
            );
        }
        assert_eq!(
            terminal_osc_token("notify-fallback"),
            Some(TerminalOscToken::Behaviour("notify-fallback"))
        );
        assert!(terminal_osc_token("seven").is_none());
        assert!(terminal_osc_token("").is_none());
    }

    #[test]
    fn terminal_osc_validation_accepts_future_codes_and_rejects_typos() {
        let ok = config_with_terminal(
            "[integration.terminal]\nosc = [\"4242\", \"title\", \"notify-fallback\"]\n",
        );
        assert!(ok.validate().is_ok(), "future codes and aliases validate");

        // The negative cases need the parse to reach validation, so build the
        // TOML directly rather than through the panicking helper.
        let parse = |tail: &str| {
            Config::parse(&format!(
                "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
                 [container]\nname = \"env\"\nhome = \"~/env\"\n{tail}"
            ))
        };

        let dup = parse("[integration.terminal]\nosc = [\"title\", \"0\"]\n")
            .expect_err("alias+code duplicate");
        let err = format!("{dup:#}");
        assert!(err.contains("already enabled"), "{err}");

        let typo =
            parse("[integration.terminal]\nosc = [\"seven\"]\n").expect_err("typo must fail");
        let err = format!("{typo:#}");
        assert!(err.contains("not an OSC code"), "{err}");
    }
}
