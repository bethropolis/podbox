//! Export and unexport of container apps as host `.desktop` launchers.

use std::path::PathBuf;

use anyhow::Result;

use crate::error::PodboxError;

use super::desktop::{
    copy_icon_from_container, extract_icon_name, find_desktop_file, is_valid_app_name,
    rewrite_desktop_file, rewrite_host_icon,
};
use super::{podbox_container_from_argv, read_prefix};

pub fn export_app(container_name: &str, app: &str) -> Result<()> {
    if !is_valid_app_name(app) {
        return Err(PodboxError::ExportFailed {
            details: format!("invalid app name: '{app}'"),
        }
        .into());
    }

    // 1. Locate .desktop file in container, searching XDG directories.
    let (container_path, desktop_content) = find_desktop_file(container_name, app)?;

    // 2. Rewrite Name= and Exec= lines
    let rewritten = rewrite_desktop_file(&desktop_content, container_name, app);

    // 3. Write host .desktop file
    let apps_dir = dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .map(|h| h.join(".local/share"))
                .unwrap_or_else(|| PathBuf::from("/usr/local/share"))
        })
        .join("applications");
    std::fs::create_dir_all(&apps_dir)?;

    let host_path = apps_dir.join(format!("podbox-{container_name}-{app}.desktop"));
    crate::fsutil::write_atomic(&host_path, rewritten.as_bytes())?;

    // 4. Try to extract the icon, and point the launcher at the copy.
    // The copy lands outside the theme search path, so the container-side
    // Icon name/path would otherwise show nothing.
    if let Some(icon_name) = extract_icon_name(&desktop_content) {
        match copy_icon_from_container(container_name, &icon_name, container_name) {
            Ok(Some(dest)) => {
                if let Err(e) = rewrite_host_icon(&host_path, &dest) {
                    eprintln!(
                        "Warning: failed to point Icon at '{}': {e:#}",
                        dest.display()
                    );
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("Warning: failed to copy icon '{icon_name}': {e:#}"),
        }
    }

    // 5. Update desktop database
    let args = crate::process::args(&[apps_dir.to_string_lossy().to_string()]);
    if let Ok(output) = crate::process::run_piped("update-desktop-database", &args)
        && !output.status.success()
    {
        eprintln!("Warning: update-desktop-database exited {}", output.status);
    }

    println!(
        "Exported app '{}'.desktop (from {}) -> {}",
        app,
        container_path,
        host_path.display()
    );
    Ok(())
}

/// Remove one exported app launcher from the host.
///
/// Errors when nothing with that id is exported, so scripts can tell
/// "already gone" apart from success.
pub fn unexport_app(container_name: &str, app: &str) -> Result<()> {
    if !is_valid_app_name(app) {
        return Err(PodboxError::ExportFailed {
            details: format!("invalid app name: '{app}'"),
        }
        .into());
    }
    let path = dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .map(|h| h.join(".local/share"))
                .unwrap_or_else(|| PathBuf::from("/usr/local/share"))
        })
        .join("applications")
        .join(format!("podbox-{container_name}-{app}.desktop"));
    let owned = read_prefix(&path, 4096)
        .and_then(|content| desktop_exec_container(&content))
        .is_some_and(|name| name == container_name);
    if !path.exists() || !owned {
        return Err(PodboxError::ExportFailed {
            details: format!("no exported app '{app}' for '{container_name}'"),
        }
        .into());
    }
    std::fs::remove_file(&path)?;
    println!("Unexported app '{app}' for '{container_name}'.");
    Ok(())
}

/// Container referenced by a `.desktop` file's `Exec=` line, if it is a
/// podbox launcher.
pub fn desktop_exec_container(content: &str) -> Option<String> {
    let exec = content.lines().find_map(|l| l.strip_prefix("Exec="))?;
    podbox_container_from_argv(exec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_marker_requires_podbox() {
        assert_eq!(
            desktop_exec_container(
                "[Desktop Entry]\nExec=podbox --container \"box\" run /usr/bin/firefox %u\n"
            )
            .as_deref(),
            Some("box")
        );
        assert_eq!(
            desktop_exec_container("[Desktop Entry]\nExec=/usr/bin/git -C \"$HOME/work\" status\n"),
            None
        );
    }

    #[test]
    fn export_app_rejects_invalid_name() {
        let result = export_app("test-container", "foo;rm");
        assert!(result.is_err());
        let err = format!("{}", result.unwrap_err());
        assert!(
            err.contains("foo;rm") || err.contains("invalid"),
            "error should mention the name: {err}"
        );
    }
}
