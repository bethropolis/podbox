use std::path::{Path, PathBuf};

use anyhow::Result;

use super::discovery::find_config_path;
use super::paths::config_dir;

pub fn active_context_path() -> PathBuf {
    config_dir().join(".active")
}

pub fn read_active_context() -> Option<String> {
    read_active_context_at(&active_context_path(), |name| {
        find_config_path(name).is_some()
    })
}

/// Pure read of the `.active` file at `path`: returns the stored name only
/// when it is non-empty and `config_exists` accepts it.
///
/// Never modifies the file. A stale pointer (empty, or naming a config
/// that vanished) is left in place for `podbox use` /
/// [`clear_active_context`] to replace, so a read cannot race a concurrent
/// `podbox use` by deleting the file out from under it.
fn read_active_context_at(path: &Path, config_exists: impl Fn(&str) -> bool) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let name = content.trim();
    if name.is_empty() || !config_exists(name) {
        return None;
    }
    Some(name.to_string())
}

pub fn write_active_context(name: &str) -> Result<()> {
    write_active_context_at(&active_context_path(), name)
}

fn write_active_context_at(path: &Path, name: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    crate::fsutil::write_atomic(path, name.as_bytes())
}

pub fn clear_active_context() -> Result<()> {
    let path = active_context_path();
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_does_not_delete_active_file_whose_target_vanished() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".active");
        std::fs::write(&path, "gone\n").unwrap();

        assert_eq!(read_active_context_at(&path, |_| false), None);
        // The read is pure: the stale pointer must survive untouched for
        // `podbox use` to replace (or the user to inspect).
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "gone\n");
    }

    #[test]
    fn read_does_not_delete_empty_active_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".active");
        std::fs::write(&path, "  \n").unwrap();

        assert_eq!(read_active_context_at(&path, |_| true), None);
        assert!(
            path.exists(),
            "an empty .active must not be deleted by a read"
        );
    }

    #[test]
    fn read_returns_none_when_active_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".active");
        assert_eq!(read_active_context_at(&path, |_| true), None);
        assert!(!path.exists());
    }

    #[test]
    fn write_then_read_round_trips_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        // The parent does not exist yet: write must create it.
        let path = dir.path().join("nested").join(".active");

        write_active_context_at(&path, "work").unwrap();
        assert_eq!(
            read_active_context_at(&path, |name| name == "work"),
            Some("work".to_string())
        );

        // The atomic write renames a same-directory temp file into place;
        // nothing must be left behind beside `.active`.
        let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![".active".to_string()]);
    }
}
