//! Wizard postures: one choice that pre-answers ~20 integration questions.
//!
//! A posture is a small TOML overlay merged over the chosen base profile
//! (or the embedded default) with the usual `extends` deep-merge, so lists
//! union and scalars override. Postures are wizard-time presets only —
//! `posture` never appears as a config key in written TOML.

use anyhow::{Context, Result};

use crate::config::Config;

use super::prompter::{Prompter, Question};

/// The setup style picked in step 3 of the wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posture {
    /// Nothing shared: every host-reaching integration off.
    Isolated,
    /// Desktop apps: Wayland, audio, notify, clipboard, xdg-open, GPU auto.
    Desktop,
    /// Dev workstation: desktop plus agent sockets, git identity, shared
    /// caches, and host-exec presets.
    Dev,
    /// No overlay: the section menu walks every question.
    Custom,
}

const ISOLATED_TOML: &str = r#"
[integration]
wayland = false
x11 = false
audio = false
gpu = false
dbus = false
notify = false
clipboard = false
xdg_open = false
ssh_agent = false
gpg_agent = false
git_identity = false
sync_themes = false
sync_icons = false
sync_fonts = false

[integration.xdg_dirs]
documents = false
downloads = false
pictures = false
music = false
videos = false
desktop = false
projects = false

[integration.hardware]
kvm = false
joystick = false
webcam = false
serial = false
yubikey = false
usb = false

[integration.host_exec]
enabled = false
"#;

const DESKTOP_TOML: &str = r#"
[integration]
wayland = true
audio = true
gpu = "auto"
notify = true
clipboard = true
xdg_open = true
sync_themes = true
sync_icons = true
sync_fonts = true

[integration.xdg_dirs]
documents = true
downloads = true
pictures = true
music = true
videos = true
desktop = true
"#;

const DEV_TOML: &str = r#"
[integration]
wayland = true
audio = true
gpu = "auto"
dbus = true
notify = true
clipboard = true
xdg_open = true
ssh_agent = true
gpg_agent = true
git_identity = true
sync_themes = true
sync_icons = true
sync_fonts = true

[integration.xdg_dirs]
documents = true
downloads = true
pictures = true
music = true
videos = true
desktop = true
projects = true

[integration.host_exec]
enabled = true
cwd = "map"

[integration.host_exec.allowlist]
git = "/usr/bin/git"
podman = "/usr/bin/podman"
make = "/usr/bin/make"

[storage.shared_caches]
cargo = true
npm = true
pip = true
uv = true
"#;

impl Posture {
    pub const ALL: [Self; 4] = [Self::Isolated, Self::Desktop, Self::Dev, Self::Custom];

    /// Parse a `--posture` flag value (`isolated|desktop|dev|custom`;
    /// `desktop-apps` and `workstation` are accepted aliases).
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "isolated" => Some(Self::Isolated),
            "desktop" | "desktop-apps" => Some(Self::Desktop),
            "dev" | "workstation" => Some(Self::Dev),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Isolated => "isolated",
            Self::Desktop => "desktop",
            Self::Dev => "dev",
            Self::Custom => "custom",
        }
    }

    /// The select-list label shown for this posture.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Isolated => "Isolated — nothing shared with the host",
            Self::Desktop => "Desktop apps — Wayland, audio, notifications, clipboard, GPU",
            Self::Dev => {
                "Dev workstation — desktop plus ssh/gpg agents, git identity, shared caches"
            }
            Self::Custom => "Custom — walk through every section yourself",
        }
    }

    /// The TOML overlay this posture merges over the base config
    /// (`None` for [`Custom`](Self::Custom)).
    pub const fn overlay_toml(&self) -> Option<&'static str> {
        match self {
            Self::Isolated => Some(ISOLATED_TOML),
            Self::Desktop => Some(DESKTOP_TOML),
            Self::Dev => Some(DEV_TOML),
            Self::Custom => None,
        }
    }

    /// Merge this posture's overlay over `config` in place.
    pub fn apply(&self, config: &mut Config) -> Result<()> {
        let Some(overlay) = self.overlay_toml() else {
            return Ok(());
        };
        let base_text = crate::config::toml_string(config)
            .context("failed to serialize config before applying posture")?;
        let mut base: toml::Value = toml::from_str(&base_text)
            .context("failed to re-parse config before applying posture")?;
        let overlay_value: toml::Value =
            toml::from_str(overlay).context("failed to parse posture overlay (internal error)")?;
        crate::config::merge::merge_toml_values(&mut base, overlay_value);
        let merged = toml::to_string(&base).context("failed to serialize merged posture")?;
        *config = Config::parse(&merged).context("posture overlay produced an invalid config")?;
        Ok(())
    }
}

/// Ask for the posture. Defaults to Desktop — the profile fast path this
/// replaces was already a desktop-shaped setup.
pub fn prompt_posture(prompter: &mut dyn Prompter) -> Result<Posture> {
    let items: Vec<&str> = Posture::ALL.iter().map(|p| p.label()).collect();
    let selection = prompter.select(
        &Question::new("Setup style (posture)"),
        &items,
        Posture::ALL
            .iter()
            .position(|p| *p == Posture::Desktop)
            .unwrap_or(0),
    )?;
    Ok(Posture::ALL[selection])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ClipboardAccess, GpuMode};

    fn embedded() -> Config {
        Config::embedded()
    }

    #[test]
    fn posture_names_round_trip() {
        for posture in Posture::ALL {
            assert_eq!(
                Posture::parse(posture.as_str()),
                Some(posture),
                "{posture:?}"
            );
        }
        assert_eq!(Posture::parse("workstation"), Some(Posture::Dev));
        assert_eq!(Posture::parse("bogus"), None);
    }

    #[test]
    fn isolated_turns_everything_off() {
        let mut cfg = embedded();
        cfg.integration.wayland = true;
        cfg.integration.ssh_agent = true;
        cfg.integration.host_exec.enabled = true;
        Posture::Isolated.apply(&mut cfg).unwrap();
        assert!(!cfg.integration.wayland);
        assert!(!cfg.integration.audio);
        assert_eq!(cfg.integration.gpu, GpuMode::Disabled);
        assert_eq!(cfg.integration.clipboard, ClipboardAccess::Off);
        assert!(!cfg.integration.ssh_agent);
        assert!(!cfg.integration.host_exec.enabled);
        assert!(!cfg.integration.xdg_dirs.documents.is_enabled());
    }

    #[test]
    fn desktop_enables_the_desktop_surface() {
        let mut cfg = embedded();
        Posture::Desktop.apply(&mut cfg).unwrap();
        assert!(cfg.integration.wayland);
        assert!(cfg.integration.audio);
        assert_eq!(cfg.integration.gpu, GpuMode::Auto);
        assert!(cfg.integration.notify);
        assert_eq!(cfg.integration.clipboard, ClipboardAccess::Full);
        assert!(cfg.integration.xdg_open.enabled);
    }

    #[test]
    fn dev_adds_agents_identity_caches_and_host_exec() {
        let mut cfg = embedded();
        Posture::Dev.apply(&mut cfg).unwrap();
        assert!(cfg.integration.ssh_agent);
        assert!(cfg.integration.gpg_agent);
        assert!(cfg.integration.git_identity);
        assert!(cfg.storage.shared_caches.builtins.cargo);
        let host_exec = &cfg.integration.host_exec;
        assert!(host_exec.enabled);
        let allowlist = host_exec.allowlist.as_ref().expect("dev allowlist");
        assert_eq!(allowlist.get("git").map(|e| e.path()), Some("/usr/bin/git"));
    }

    #[test]
    fn custom_is_a_no_op() {
        let mut cfg = embedded();
        let before = crate::config::toml_string(&cfg).unwrap();
        Posture::Custom.apply(&mut cfg).unwrap();
        assert_eq!(crate::config::toml_string(&cfg).unwrap(), before);
    }
}
