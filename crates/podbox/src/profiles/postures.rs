//! Shared posture presets (`isolated` / `desktop` / `dev` / `custom`).
//!
//! A posture is a small TOML overlay merged over the chosen base config with
//! the usual `extends` deep-merge. The overlay files in
//! `profiles/postures/*.toml` and the manifest `profiles/postures.toml` are
//! the single source for the wizard, the website Studio (via wasm) and the
//! docs table; `posture` is never a config key in written TOML.

use std::sync::OnceLock;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{Config, merge::merge_toml_values};

#[derive(Debug, Deserialize)]
struct Manifest {
    posture: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    id: String,
    title: String,
    label: String,
    summary: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    overlay: Option<String>,
}

#[expect(
    clippy::expect_used,
    reason = "compile-time embedded posture manifest; its shape is pinned by the unit tests in this module"
)]
fn manifest() -> &'static Manifest {
    static MANIFEST: OnceLock<Manifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        toml::from_str(include_str!("postures.toml")).expect("embedded posture manifest must parse")
    })
}

fn entry(posture: Posture) -> Option<&'static ManifestEntry> {
    manifest()
        .posture
        .iter()
        .find(|entry| entry.id == posture.as_str())
}

/// The setup style picked in step 3 of the wizard (and in the Studio's
/// posture menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posture {
    /// Nothing shared: every host-reaching integration off.
    Isolated,
    /// Desktop apps: Wayland, audio, notify, clipboard, xdg-open, GPU auto.
    Desktop,
    /// Dev workstation: desktop plus agent sockets, git identity, shared
    /// caches, and host-exec presets.
    Dev,
    /// No overlay: walk every question yourself.
    Custom,
}

/// One posture as listed by `podbox init -i` and the Studio: metadata from
/// `postures.toml` plus the overlay id, in manifest order.
#[derive(Debug, Serialize)]
pub struct PostureInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub aliases: Vec<&'static str>,
}

impl Posture {
    pub const ALL: [Self; 4] = [Self::Isolated, Self::Desktop, Self::Dev, Self::Custom];

    /// Parse a `--posture` value or id (`isolated|desktop|dev|custom` plus
    /// the manifest's aliases such as `desktop-apps` and `workstation`).
    pub fn parse(name: &str) -> Option<Self> {
        let lowered = name.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|posture| {
            posture.as_str() == lowered
                || entry(*posture).is_some_and(|entry| {
                    entry
                        .aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(&lowered))
                })
        })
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
    pub fn label(&self) -> &'static str {
        entry(*self).map_or(self.as_str(), |entry| entry.label.as_str())
    }

    /// Short menu title (the Studio's posture picker); `label` is the longer
    /// wizard sentence.
    pub fn title(&self) -> &'static str {
        entry(*self).map_or(self.as_str(), |entry| entry.title.as_str())
    }

    /// One-line description of what this posture sets (also the docs table's
    /// "What it sets" cell and the Studio menu blurb).
    pub fn summary(&self) -> &'static str {
        entry(*self).map_or("", |entry| entry.summary.as_str())
    }

    /// The TOML overlay this posture merges over the base config
    /// (`None` for [`Custom`](Self::Custom), and for a manifest entry that
    /// declares no overlay file).
    pub fn overlay_toml(&self) -> Option<&'static str> {
        let declared = entry(*self).is_some_and(|entry| entry.overlay.is_some());
        if !declared {
            return None;
        }
        match self {
            Self::Isolated => Some(include_str!("postures/isolated.toml")),
            Self::Desktop => Some(include_str!("postures/desktop.toml")),
            Self::Dev => Some(include_str!("postures/dev.toml")),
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
        let merged = merge_overlay_toml(&base_text, overlay)?;
        *config = Config::parse(&merged).context("posture overlay produced an invalid config")?;
        Ok(())
    }
}

/// Apply a posture overlay to a TOML definition string with the same merge
/// semantics as [`Posture::apply`], returning the merged TOML. Backs the
/// Studio's posture menu (through wasm), so both surfaces share one merge.
pub fn apply_to_toml(toml_str: &str, posture: &str) -> Result<String> {
    let posture = Posture::parse(posture).ok_or_else(|| {
        anyhow::anyhow!("unknown posture '{posture}' (expected isolated, desktop, dev, or custom)")
    })?;
    let Some(overlay) = posture.overlay_toml() else {
        return Ok(toml_str.to_string());
    };
    merge_overlay_toml(toml_str, overlay)
}

fn merge_overlay_toml(base_text: &str, overlay: &str) -> Result<String> {
    let mut base: toml::Value =
        toml::from_str(base_text).context("failed to parse config before applying posture")?;
    let overlay_value: toml::Value =
        toml::from_str(overlay).context("failed to parse posture overlay (internal error)")?;
    merge_toml_values(&mut base, overlay_value);
    toml::to_string(&base).context("failed to serialize merged posture")
}

/// The posture catalogue in manifest order, for wasm/Studio consumers.
pub fn infos() -> Vec<PostureInfo> {
    Posture::ALL
        .into_iter()
        .map(|posture| {
            let entry = entry(posture);
            PostureInfo {
                id: posture.as_str(),
                title: entry.map_or(posture.as_str(), |entry| entry.title.as_str()),
                label: entry.map_or(posture.as_str(), |entry| entry.label.as_str()),
                summary: entry.map_or("", |entry| entry.summary.as_str()),
                aliases: entry.map_or_else(Vec::new, |entry| {
                    entry.aliases.iter().map(String::as_str).collect()
                }),
            }
        })
        .collect()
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
        assert_eq!(Posture::parse("desktop-apps"), Some(Posture::Desktop));
        assert_eq!(Posture::parse("bogus"), None);
    }

    #[test]
    fn manifest_and_overlays_are_consistent() {
        let manifest = manifest();
        assert_eq!(
            manifest.posture.len(),
            Posture::ALL.len(),
            "one manifest entry per Posture variant"
        );
        for posture in Posture::ALL {
            let entry =
                entry(posture).unwrap_or_else(|| panic!("missing manifest entry {posture:?}"));
            assert_eq!(entry.id, posture.as_str());
            assert!(!entry.title.trim().is_empty(), "{posture:?} title");
            assert!(!entry.label.trim().is_empty(), "{posture:?} label");
            assert!(!entry.summary.trim().is_empty(), "{posture:?} summary");
            assert!(
                !entry.aliases.is_empty(),
                "{posture:?} must keep at least its id as an alias"
            );
            match posture.overlay_toml() {
                Some(overlay) => {
                    assert!(
                        entry.overlay.is_some(),
                        "{posture:?} has an overlay but no manifest path"
                    );
                    let parsed: toml::Value = toml::from_str(overlay)
                        .unwrap_or_else(|e| panic!("{posture:?} overlay parses: {e}"));
                    assert!(parsed.as_table().is_some_and(|t| !t.is_empty()));
                }
                None => assert!(entry.overlay.is_none(), "custom has no overlay"),
            }
        }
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

    #[test]
    fn apply_to_toml_matches_wizard_apply_and_rejects_unknown() {
        let toml_text = crate::config::toml_string(&embedded()).unwrap();
        let merged = apply_to_toml(&toml_text, "isolated").expect("isolated applies");
        let cfg = Config::parse(&merged).expect("merged TOML is a valid config");
        assert!(!cfg.integration.wayland);
        assert_eq!(cfg.integration.gpu, GpuMode::Disabled);

        // `custom` leaves the input untouched.
        assert_eq!(apply_to_toml(&toml_text, "custom").unwrap(), toml_text);
        let err = apply_to_toml(&toml_text, "nope").expect_err("unknown posture");
        assert!(
            format!("{err:#}").contains("unknown posture 'nope'"),
            "{err:#}"
        );
    }

    #[test]
    fn infos_cover_the_whole_catalogue() {
        let infos = infos();
        assert_eq!(infos.len(), 4);
        assert_eq!(infos[0].id, "isolated");
        assert_eq!(infos[1].id, "desktop");
        assert_eq!(infos[2].id, "dev");
        assert_eq!(infos[3].id, "custom");
        assert!(infos[2].aliases.contains(&"workstation"));
        for info in &infos {
            assert!(!info.title.is_empty(), "{}", info.id);
            assert!(!info.label.is_empty(), "{}", info.id);
            assert!(!info.summary.is_empty(), "{}", info.id);
        }
    }
}
