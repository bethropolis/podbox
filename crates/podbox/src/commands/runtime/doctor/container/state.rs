//! Container state check.

use crate::config::Config;

use super::super::Check;

/// Warn when Podman has a container handle stuck mid-removal. `status` shows
/// the stable `stopped` label, so doctor is where the actionable state and
/// recovery command belong.
pub(crate) fn check_container_state(config: &Config) -> Vec<Check> {
    let name = &config.container.name;
    match crate::podman::query_state(name) {
        Ok(crate::podman::ContainerState::Removing) => vec![Check::new(
            "container state",
            "warn",
            format!(
                "Podman left '{name}' in 'removing'; run `podbox recover {name}` or `podbox start {name}`"
            ),
        )],
        Ok(crate::podman::ContainerState::Dead) => vec![Check::new(
            "container state",
            "warn",
            format!(
                "Podman reports '{name}' as 'dead'; run `podbox recover {name}` or `podbox start {name}`"
            ),
        )],
        _ => Vec::new(),
    }
}
