//! Install-path helpers for Quadlet units: where `.container` files live,
//! how installed units are discovered, and the systemd user-unit dir.
//!
//! Extracted verbatim from `quadlet_install.rs`.

use std::path::PathBuf;

use crate::config;

/// Directory for user Quadlet source files.
pub(crate) fn quadlet_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| config::expand_tilde("~/.config"))
        .join("containers/systemd")
}

/// Flat install path: `~/.config/containers/systemd/<name>.container`.
pub(crate) fn flat_container_path(name: &str) -> PathBuf {
    quadlet_dir().join(format!("{name}.container"))
}

/// Application-scoped install path (Podman 6 directory/`--application` layout):
/// `~/.config/containers/systemd/<name>/<name>.container`.
pub(crate) fn application_container_path(name: &str) -> PathBuf {
    quadlet_dir().join(name).join(format!("{name}.container"))
}

/// Explicit installation state for a container's Quadlet artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    Absent,
    /// A container unit exists, but required companion units are missing.
    Partial,
    Flat,
    Application,
    /// Both flat and application container units exist.
    Conflicted,
}

impl InstallState {
    fn from_presence(flat: bool, application: bool, companions_complete: bool) -> Self {
        match (flat, application) {
            (true, true) => Self::Conflicted,
            (true, false) if companions_complete => Self::Flat,
            (false, true) if companions_complete => Self::Application,
            (true, false) | (false, true) => Self::Partial,
            (false, false) => Self::Absent,
        }
    }

    /// Whether any container unit is present, including a partial install.
    pub fn is_present(self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// Classify the installed Quadlet layout and companion-unit completeness.
pub fn install_state(name: &str) -> InstallState {
    let flat = flat_container_path(name).exists();
    let application = application_container_path(name).exists();
    let sdir = systemd_user_dir();
    let companions_complete = [format!("{name}.socket"), format!("{name}-host.service")]
        .iter()
        .all(|file| sdir.join(file).is_file())
        && sdir
            .join(format!("{name}.service.d/99-podbox-clean-stop.conf"))
            .is_file();
    InstallState::from_presence(flat, application, companions_complete)
}

/// True if a `.container` Quadlet exists in either flat or application layout.
pub fn is_installed(name: &str) -> bool {
    install_state(name).is_present()
}

/// Names of installed `.container` units under the Quadlet dir (flat + one app level).
pub fn list_installed_names() -> Vec<String> {
    let qdir = quadlet_dir();
    let mut names = Vec::new();

    let Ok(entries) = std::fs::read_dir(&qdir) else {
        return names;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "container") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                names.push(stem.to_string());
            }
            continue;
        }
        // Application subdir: <name>/<name>.container
        if path.is_dir() {
            let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let nested = path.join(format!("{dir_name}.container"));
            if nested.exists() {
                names.push(dir_name.to_string());
            }
        }
    }

    names.sort();
    names.dedup();
    names
}

/// Directory for user systemd unit files.
pub(crate) fn systemd_user_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| config::expand_tilde("~/.config"))
        .join("systemd/user")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_layout_and_companion_completeness() {
        assert_eq!(
            InstallState::from_presence(false, false, false),
            InstallState::Absent
        );
        assert_eq!(
            InstallState::from_presence(true, false, false),
            InstallState::Partial
        );
        assert_eq!(
            InstallState::from_presence(true, false, true),
            InstallState::Flat
        );
        assert_eq!(
            InstallState::from_presence(false, true, true),
            InstallState::Application
        );
        assert_eq!(
            InstallState::from_presence(true, true, true),
            InstallState::Conflicted
        );
    }
}
