//! The `[project]` table: how a project-local definition mounts its root.
//!
//! Only meaningful for a `.podbox.toml` found by the project locator (or
//! named explicitly): a profile that sets `mount = "same-path"` still needs
//! a project root to mount, which only the host-side resolve can supply
//! (it stamps `Config::project_root`). The Studio emits the key without a
//! root; the mount then simply produces no volume until the CLI resolves
//! the file as a project definition.

use serde::{Deserialize, Serialize};

/// `[project].mount`: where the project root appears inside the container.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, strum::VariantNames,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ProjectMount {
    /// Not stated in the file. The effective value depends on where the
    /// definition came from (see [`ProjectConfig::effective_mount`]).
    #[default]
    Unset,
    /// Bind-mount the project root at the identical absolute path.
    SamePath,
    /// Bind-mount the project root at `/workspace/<directory-name>`.
    Workspace,
    /// Do not mount the project root.
    None,
}

impl ProjectMount {
    /// Whether this is the "not stated" sentinel the serializer omits.
    pub const fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    /// The TOML token for this value (`"unset"`, `"same-path"`, …).
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Unset => "unset",
            Self::SamePath => "same-path",
            Self::Workspace => "workspace",
            Self::None => "none",
        }
    }
}

impl std::fmt::Display for ProjectMount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The `[project]` table.
#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq, Eq)]
pub struct ProjectConfig {
    #[serde(default, skip_serializing_if = "ProjectMount::is_unset")]
    pub mount: ProjectMount,
}

impl ProjectConfig {
    /// True when the section carries only the default, so written TOML
    /// omits the `[project]` header entirely.
    pub fn is_default(&self) -> bool {
        self.mount.is_unset()
    }

    /// The mount that actually applies: an explicit value wins; `Unset`
    /// means same-path for a project-origin definition and no mount for
    /// everything else (profiles, embedded defaults, explicit `--config`
    /// paths outside the locator flow).
    pub fn effective_mount(&self, project_origin: bool) -> ProjectMount {
        match self.mount {
            ProjectMount::Unset if project_origin => ProjectMount::SamePath,
            ProjectMount::Unset => ProjectMount::None,
            explicit => explicit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn config_with_project(tail: &str) -> Config {
        Config::parse(
            &(String::from(
                "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
                 [container]\nname = \"env\"\nhome = \"~/env\"\n",
            ) + tail),
        )
        .unwrap()
    }

    #[test]
    fn mount_tokens_parse_and_serialize() {
        for (token, expected) in [
            ("same-path", ProjectMount::SamePath),
            ("workspace", ProjectMount::Workspace),
            ("none", ProjectMount::None),
        ] {
            let cfg = config_with_project(&format!("[project]\nmount = \"{token}\"\n"));
            assert_eq!(cfg.project.mount, expected, "{token}");
            let toml = toml::to_string(&cfg).unwrap();
            assert!(toml.contains(&format!("mount = \"{token}\"")), "{toml}");
        }
    }

    #[test]
    fn a_typo_lists_the_valid_mount_values() {
        let err = Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n\
             [project]\nmount = \"sideways\"\n",
        )
        .expect_err("an unknown mount must fail");
        let msg = format!("{err:#}");
        for valid in ["same-path", "workspace", "none"] {
            assert!(msg.contains(valid), "error should list {valid}: {msg}");
        }
    }

    #[test]
    fn unset_stays_out_of_written_toml() {
        let cfg = config_with_project("");
        let toml = toml::to_string(&cfg).unwrap();
        assert!(!toml.contains("[project]"), "{toml}");
        assert!(cfg.project.is_default());
    }

    #[test]
    fn effective_mount_defaults_by_origin() {
        let unset = ProjectConfig::default();
        assert_eq!(unset.effective_mount(true), ProjectMount::SamePath);
        assert_eq!(unset.effective_mount(false), ProjectMount::None);
        for explicit in [
            ProjectMount::SamePath,
            ProjectMount::Workspace,
            ProjectMount::None,
        ] {
            let cfg = ProjectConfig { mount: explicit };
            assert_eq!(cfg.effective_mount(true), explicit);
            assert_eq!(cfg.effective_mount(false), explicit);
        }
    }
}
