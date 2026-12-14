use std::path::PathBuf;

use super::super::Config;
use super::discovery::{find_config_path, list_configs};

/// How a runtime-name lookup matched (spec 13/F9).
///
/// A config that fails to load still owns its file-stem name, so it is
/// matched by stem — otherwise an installed box with a broken config
/// would look stale. But callers that *load* the definition must be
/// able to tell that apart from a verified match. [`Exact`] carries
/// both the loaded config and its path (`Config` does not store its
/// source file, and every caller needs it); [`StemOnly`] is a path-only
/// match: a broken config claimed by its stem, or a project-registry
/// file whose `container.name` could not be verified against the
/// requested runtime name.
#[derive(Debug)]
pub enum LookupMatch {
    /// The definition loaded and its `container.name` is the runtime name.
    Exact {
        /// File the config was loaded from.
        path: PathBuf,
        /// The loaded definition (via the quiet lookup loader).
        config: Box<Config>,
    },
    /// Matched without a verified `container.name` (see enum docs).
    StemOnly(PathBuf),
}

impl LookupMatch {
    /// The definition file this match points at.
    pub fn path(&self) -> &PathBuf {
        match self {
            Self::Exact { path, .. } => path,
            Self::StemOnly(path) => path,
        }
    }

    /// True for a verified `container.name` match; false for path-only.
    pub fn is_exact(&self) -> bool {
        matches!(self, Self::Exact { .. })
    }
}

/// Config whose `container.name` is `runtime`, the name podman and systemd use.
///
/// A config that fails to load still owns its file-stem name, so it is matched
/// by stem. Otherwise an installed box with a broken config would look stale.
/// Path-only convenience over [`find_by_runtime_match`]: callers that load
/// the definition should use that instead so a stem-only match is visible.
pub fn find_by_runtime_name(runtime: &str) -> Option<PathBuf> {
    find_by_runtime_match(runtime).map(|m| m.path().clone())
}

/// [`find_by_runtime_name`] without discarding *how* the match was made
/// (spec 13/F9): see [`LookupMatch`].
pub fn find_by_runtime_match(runtime: &str) -> Option<LookupMatch> {
    find_by_runtime_match_in(&list_configs(), runtime)
}

/// Resolve a user-supplied config name: accept a file stem (the `-C` lookup
/// users know) or a runtime `container.name` when the two differ.
pub fn find_by_runtime_or_stem(name: &str) -> Option<PathBuf> {
    find_config_path(name).or_else(|| find_by_runtime_name(name))
}

/// [`find_by_runtime_match`] over an explicit list of config paths,
/// classifying the match (spec 13/F9). Iteration order and the
/// first-match rule are the ones the original lookup always had.
pub(crate) fn find_by_runtime_match_in(paths: &[PathBuf], runtime: &str) -> Option<LookupMatch> {
    for path in paths {
        match Config::load_for_lookup(path) {
            Ok(config) if config.container.name == runtime => {
                return Some(LookupMatch::Exact {
                    path: path.clone(),
                    config: Box::new(config),
                });
            }
            Ok(_) => {}
            Err(_) if path.file_stem().is_some_and(|stem| stem == runtime) => {
                return Some(LookupMatch::StemOnly(path.clone()));
            }
            Err(_) => {}
        }
    }
    // Project-registry fallback (see `find_by_runtime_match_in` docs): the
    // record is keyed by runtime name, so an existing recorded file
    // answers for it — `Exact` only when it also loads and verifies.
    let entry = crate::config::project::project_registry_entry(runtime)?;
    let file = PathBuf::from(entry.file);
    if !file.is_file() {
        return None;
    }
    match Config::load_for_lookup(&file) {
        Ok(config) if config.container.name == runtime => Some(LookupMatch::Exact {
            path: file,
            config: Box::new(config),
        }),
        _ => Some(LookupMatch::StemOnly(file)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "cli")]
    #[test]
    fn runtime_lookup_does_not_emit_other_profiles_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("host-dotfiles-does-not-exist");
        let path = dir.path().join("noisy.toml");
        std::fs::write(
            &path,
            format!(
                r#"
[image]
base = "fedora:44"
name = "noisy"

[container]
name = "noisy"
home = "{}"

[dotfiles]
source = "host:{}"
target = "~/.dotfiles"
"#,
                dir.path().join("home").display(),
                missing.display()
            ),
        )
        .unwrap();
        let warning = format!(
            "dotfiles.source: host directory '{}' does not exist — nothing will be copied into the home",
            missing.display()
        );

        assert!(!crate::config::validation::note_was_seen(&warning));
        assert_eq!(
            find_by_runtime_match_in(std::slice::from_ref(&path), "noisy")
                .map(|m| m.path().clone()),
            Some(path)
        );
        assert!(
            !crate::config::validation::note_was_seen(&warning),
            "runtime lookup leaked a warning from an unrelated definition"
        );
    }

    /// `work.toml` whose `container.name` is `dev`: the runtime name `dev`
    /// must resolve to it, and the file name `work` must not.
    #[test]
    fn runtime_lookup_uses_container_name_not_file_name() {
        let dir = std::env::temp_dir().join(format!("podbox-rt-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/full.toml"),
        )
        .unwrap();
        let work = dir.join("work.toml");
        std::fs::write(
            &work,
            fixture.replace("name  = \"myenv\"", "name  = \"dev\""),
        )
        .unwrap();
        let paths = vec![work.clone()];

        assert_eq!(
            find_by_runtime_match_in(&paths, "dev").map(|m| m.path().clone()),
            Some(work.clone())
        );
        assert_eq!(
            find_by_runtime_match_in(&paths, "work").map(|m| m.path().clone()),
            None
        );
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }

    /// F9: a verified runtime-name match is `Exact` (config + path);
    /// a broken config claimed by stem is visibly `StemOnly`, so a
    /// caller that loads it is never surprised.
    #[test]
    fn match_classification_distinguishes_exact_from_stem_only() {
        let dir = std::env::temp_dir().join(format!("podbox-rt-match-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
        std::fs::create_dir_all(&dir).unwrap();
        let fixture =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/full.toml");
        let fixture = std::fs::read_to_string(fixture).unwrap();
        let work = dir.join("work.toml");
        std::fs::write(
            &work,
            fixture.replace("name  = \"myenv\"", "name  = \"dev\""),
        )
        .unwrap();
        let broken = dir.join("box.toml");
        std::fs::write(&broken, "not = [valid").unwrap();
        let paths = vec![work.clone(), broken.clone()];

        let exact = find_by_runtime_match_in(&paths, "dev").expect("dev must match");
        assert!(exact.is_exact());
        assert_eq!(exact.path(), &work);
        match &exact {
            LookupMatch::Exact { config, .. } => {
                assert_eq!(config.container.name, "dev");
            }
            LookupMatch::StemOnly(p) => panic!("expected Exact, got StemOnly({p:?})"),
        }

        let stem = find_by_runtime_match_in(&paths, "box").expect("box must match by stem");
        assert!(!stem.is_exact());
        assert_eq!(stem.path(), &broken);
        assert!(matches!(stem, LookupMatch::StemOnly(_)));

        // The file stem of a *loadable* config does not match (runtime
        // name is authoritative for verified matches).
        assert!(find_by_runtime_match_in(&paths, "work").is_none());
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }

    /// A config that no longer parses still owns its file-stem name, so an
    /// installed box with that name is not reported stale.
    #[test]
    fn broken_config_still_claims_its_stem() {
        let dir = std::env::temp_dir().join(format!("podbox-rt-bad-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("box.toml");
        std::fs::write(&broken, "not = [valid").unwrap();

        assert_eq!(
            find_by_runtime_match_in(std::slice::from_ref(&broken), "box")
                .map(|m| m.path().clone()),
            Some(broken)
        );
        drop(std::fs::remove_dir_all(&dir)); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }
}
