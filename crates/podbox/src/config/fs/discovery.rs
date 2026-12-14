use std::path::PathBuf;

use super::paths::profiles_dir;

/// Resolve a container configuration path by name.
///
/// The only location consulted is the canonical profiles directory:
/// `~/.config/podbox/profiles/<name>.toml`. Root-level files in
/// `~/.config/podbox/` are ignored (run `podbox migrate` to move them).
pub fn find_config_path(name: &str) -> Option<PathBuf> {
    let canonical = profiles_dir().join(format!("{name}.toml"));
    if canonical.is_file() {
        return Some(canonical);
    }

    None
}

/// The definition file a bare command should act on, when there is no
/// name to look up: a project `.podbox.toml` enclosing the current
/// directory first ([`crate::config::ProjectLocator`]), else the first
/// config in the config directory. This is only a path choice — the main
/// resolution chain ([`crate::config`] callers in the binary) applies its
/// own precedence before ever landing here.
pub fn find_definition() -> Option<PathBuf> {
    if let Ok(cwd) = std::env::current_dir()
        && let Some(project) = crate::config::ProjectLocator::find(&cwd)
    {
        return Some(project.path);
    }

    // Fall back to any config in profiles_dir
    let configs = list_configs();
    if !configs.is_empty() {
        if configs.len() > 1 {
            // The diagnostics printer is cli-only (print macros panic on
            // wasm); the alphabetical fallback itself is unchanged.
            #[cfg(feature = "cli")]
            crate::config::validation::note_parse_warning(format!(
                "Warning: multiple configuration files found in {}. Selecting '{}' alphabetically. Use --config to specify a different file.",
                profiles_dir().display(),
                configs[0].display()
            ));
        }
        return Some(configs.into_iter().next().unwrap());
    }

    None
}

pub fn list_configs() -> Vec<PathBuf> {
    // Scan only the canonical profiles/ directory. Root-level files in
    // `~/.config/podbox/` are ignored (run `podbox migrate` to move them).
    let pdir = profiles_dir();
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&pdir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
                out.push(path);
            }
        }
    }

    out.sort();
    out
}
