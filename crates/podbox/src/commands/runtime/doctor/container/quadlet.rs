//! Quadlet installation check.

use crate::config::Config;

use super::super::Check;

pub(crate) fn check_quadlet(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    if config.lifecycle.quadlet {
        let state = crate::quadlet_install::install_state(&config.container.name);
        let label = format!("{state:?}").to_ascii_lowercase();
        let check = match state {
            crate::quadlet_install::InstallState::Flat
            | crate::quadlet_install::InstallState::Application => Check::new(
                "Quadlet files",
                "pass",
                format!("installed ({label} layout)"),
            ),
            crate::quadlet_install::InstallState::Absent => {
                Check::new("Quadlet files", "warn", "not found")
            }
            crate::quadlet_install::InstallState::Partial
            | crate::quadlet_install::InstallState::Conflicted => Check::new(
                "Quadlet files",
                "warn",
                format!("{label} install; run `podbox enable` to repair"),
            ),
        };
        out.push(check);
    }
    out
}
