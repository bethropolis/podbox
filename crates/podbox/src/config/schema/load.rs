use anyhow::{Context, Result};

use crate::error::PodboxError;

use super::Config;

impl Config {
    /// Parse with `extends` resolution anchored at `path`.
    ///
    /// Relative / sibling / profile extends are resolved; the merged TOML is
    /// deserialized as a single `Config`. Source-less `parse` keeps its old
    /// behaviour for tests/embedded.
    pub fn parse_with_source(path: &std::path::Path, content: &str) -> Result<Config> {
        let mut merged = crate::config::extends::resolve_extends_chain(path, content)?;
        // Project definitions may carry a machine-local `.podbox.local.toml`
        // sibling, merged on top (spec 08/D6). The resolve path uses
        // `load_project_file`, which does the same merge plus derived-name
        // injection; this keeps plain `load` callers (list/doctor scans)
        // consistent with it. Plain lenient/lookup loaders stay merge-free;
        // project-file callers use the project loaders instead.
        if crate::config::project::is_project_file(path) {
            let local_path = crate::config::project::local_override_path(path);
            if local_path.is_file() {
                let local_content = std::fs::read_to_string(&local_path).with_context(|| {
                    format!("failed to read local override '{}'", local_path.display())
                })?;
                let local_value: toml::Value =
                    toml::from_str(&local_content).with_context(|| {
                        format!("failed to parse local override '{}'", local_path.display())
                    })?;
                crate::config::merge::merge_toml_values(&mut merged, local_value);
            }
            // Same derived-name injection `load_project_file` performs
            // (spec 08), after the merge so an inherited name counts as
            // present. Plain `load` callers (list/doctor scans) must agree
            // with the resolve path on the runtime name. Replicated here
            // (the helper in `project.rs` is private) from the public
            // `derived_project_name`.
            if let Some(root) = path.parent() {
                let derived = crate::config::project::derived_project_name(root);
                if let Some(table) = merged.as_table_mut() {
                    for section in ["container", "image"] {
                        let entry = table
                            .entry(section.to_string())
                            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
                        let Some(section_table) = entry.as_table_mut() else {
                            continue;
                        };
                        let missing = section_table
                            .get("name")
                            .and_then(toml::Value::as_str)
                            .is_none_or(|name| name.is_empty());
                        if missing {
                            section_table
                                .insert("name".to_string(), toml::Value::String(derived.clone()));
                        }
                    }
                }
            }
        }
        let config = Config::from_merged(merged)?;
        config.validate()?;
        Ok(config)
    }

    /// Load for cleanup commands (`remove`): definition-neutral bookkeeping
    /// that must work on a legacy definition the validator rejects. Only
    /// *validation* failures are demoted to printed warnings — structural
    /// failures (unreadable file, unknown keys, newer schema) still refuse,
    /// because working around those could delete more than the container
    /// this command names.
    pub fn load_lenient(path: &std::path::Path) -> Result<Config> {
        if !path.exists() {
            return Err(PodboxError::DefinitionNotFound {
                path: path.to_path_buf(),
            }
            .into());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read definition file '{}'", path.display()))?;
        let merged = crate::config::extends::resolve_extends_chain(path, &content)?;
        Self::lenient_from_merged(merged)
    }

    /// Deserialize and validate leniently (see [`load_lenient`](Self::load_lenient)):
    /// shared by the plain and project-aware loaders so both demote validation
    /// failures identically.
    pub(crate) fn lenient_from_merged(merged: toml::Value) -> Result<Config> {
        let config = Config::from_merged(merged)?;
        let (warnings, result) = config.validate_with_warnings();
        // Nothing printed yet (this path never calls the auto-printing
        // `validate`), so surface every diagnostic here: the parse warnings,
        // and a demoted error verdict when the definition would not load
        // under the strict rules. Printing is deliberate: a cleanup running
        // against a knowingly-invalid definition must say so.
        #[cfg(feature = "cli")]
        for line in warnings {
            crate::config::validation::note_parse_warning(line);
        }
        // wasm has no stderr anyway; the verdict simply stops being fatal.
        #[cfg(not(feature = "cli"))]
        let _ = warnings; // best effort: non-cli (wasm) sink; the value is used only on the cli path (see above)
        if let Err(err) = result {
            #[cfg(feature = "cli")]
            crate::config::validation::note_parse_warning(format!(
                "not applying strict validation rules for removal: {err:#}"
            ));
            #[cfg(not(feature = "cli"))]
            let _ = err; // best effort: non-cli (wasm) sink; the value is used only on the cli path (see above)
        }
        Ok(config)
    }

    pub fn load(path: &std::path::Path) -> Result<Config> {
        if !path.exists() {
            return Err(PodboxError::DefinitionNotFound {
                path: path.to_path_buf(),
            }
            .into());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read definition file '{}'", path.display()))?;
        Self::parse_with_source(path, &content)
    }

    /// Load without emitting diagnostics; used when scanning for a runtime name.
    pub(crate) fn load_for_lookup(path: &std::path::Path) -> Result<Config> {
        if !path.exists() {
            return Err(PodboxError::DefinitionNotFound {
                path: path.to_path_buf(),
            }
            .into());
        }
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read definition file '{}'", path.display()))?;
        let merged = crate::config::extends::resolve_extends_chain(path, &content)?;
        let config = Config::from_merged(merged)?;
        let (_, result) = config.validate_with_warnings();
        result.map(|()| config)
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    /// A nameless `.podbox.toml` gets its derived project name through
    /// plain `load` (the list/doctor scan path), exactly as the resolve
    /// path's `load_project_file` does; the same content under a plain
    /// file name keeps failing on the missing required names.
    #[test]
    fn load_derives_names_for_a_nameless_project_file() {
        let dir = tempfile::tempdir().unwrap();
        let content = "[image]\nbase = \"fedora:44\"\n[container]\nhome = \"~/env\"\n";
        std::fs::write(dir.path().join(".podbox.toml"), content).unwrap();
        std::fs::write(dir.path().join("plain.toml"), content).unwrap();

        let derived = crate::config::project::derived_project_name(dir.path());
        let project = Config::load(&dir.path().join(".podbox.toml")).unwrap();
        assert_eq!(project.container.name, derived);
        assert_eq!(project.image.name, derived);

        assert!(Config::load(&dir.path().join("plain.toml")).is_err());
    }
}
