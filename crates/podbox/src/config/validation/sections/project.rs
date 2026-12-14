//! `[project]` validation.
//!
//! The mount token itself is enum-checked at parse time. The one semantic
//! rule left is the same-path deny-list, which needs the project root: a
//! config carries a root only after host-side resolution stamps it
//! (`Config::project_root`), so the check runs here when a root is present
//! and in `config::project::check_same_path_allowed` at resolve time for
//! the common path (before the root is stamped).

use crate::config::Config;
use crate::config::project::same_path_denied_prefix;
use crate::config::types::ProjectMount;

/// Validate the `[project]` table against the stamped project root, when
/// resolution has supplied one.
pub fn validate_project(config: &Config, errors: &mut Vec<String>) {
    if config.project.effective_mount(config.project_origin) != ProjectMount::SamePath {
        return;
    }
    if let Some(root) = &config.project_root
        && let Some(prefix) = same_path_denied_prefix(root)
    {
        errors.push(format!(
            "project.mount: project root '{}' cannot be bind-mounted at the same path \
             (denied prefix '{prefix}') — use \"workspace\" or \"none\"",
            root.display()
        ));
    }
}
