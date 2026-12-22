//! Bulk removal of all host exports for a container.

use std::path::PathBuf;

use anyhow::Result;

use super::{desktop_exec_container, read_prefix, shim_exec_container};

/// Remove all exports for a container.
pub fn unexport_all(container_name: &str) -> Result<()> {
    let apps_dir = dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .map(|h| h.join(".local/share"))
                .unwrap_or_else(|| PathBuf::from("/usr/local/share"))
        })
        .join("applications");
    let prefix = format!("podbox-{container_name}-");

    if let Ok(entries) = std::fs::read_dir(&apps_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            // Trailing dash: without it, cleaning `box` would also delete
            // `box2`'s launchers. Verify the Exec target too, because a
            // hyphenated container (`dev-rust`) shares the `podbox-dev-`
            // prefix with `dev`.
            if name.to_string_lossy().starts_with(&prefix)
                && read_prefix(&entry.path(), 4096)
                    .and_then(|content| desktop_exec_container(&content))
                    .is_some_and(|container| container == container_name)
            {
                drop(std::fs::remove_file(entry.path())); // best effort: export cleanup; a survivor is retried on the next unexport
            }
        }
    }

    let icons_dir = dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .map(|h| h.join(".local/share"))
                .unwrap_or_else(|| PathBuf::from("/usr/local/share"))
        })
        .join(format!("icons/podbox/{container_name}"));
    drop(std::fs::remove_dir_all(&icons_dir)); // best effort: export cleanup; a survivor is retried on the next unexport

    let bin_dir = dirs::home_dir()
        .map(|h| h.join(".local/bin"))
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin"));

    // Remove shims that reference this container
    if let Ok(entries) = std::fs::read_dir(&bin_dir) {
        for entry in entries.flatten() {
            if read_prefix(&entry.path(), 4096)
                .and_then(|content| shim_exec_container(&content))
                .is_some_and(|name| name == container_name)
            {
                drop(std::fs::remove_file(entry.path())); // best effort: export cleanup; a survivor is retried on the next unexport
            }
        }
    }

    println!("Unexported all apps and bins for '{container_name}'.");
    Ok(())
}
