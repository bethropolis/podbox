//! `.desktop` export plumbing: locate a container app's desktop file,
//! rewrite Exec/Name, and copy its icon, when exporting to the host.
//!
//! Extracted verbatim from `export.rs`.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::error::PodboxError;

const DESKTOP_SEARCH_PATHS: &[&str] = &[
    "/usr/share/applications",
    "/usr/local/share/applications",
    "/usr/share/applications/kde",
    "/usr/share/applications/gnome",
    "/opt",
];

pub(crate) fn is_valid_app_name(app: &str) -> bool {
    !app.is_empty()
        && app
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

pub(crate) fn find_desktop_file(container_name: &str, app: &str) -> Result<(String, String)> {
    if !is_valid_app_name(app) {
        return Err(PodboxError::ExportFailed {
            details: format!("invalid app name: '{app}'"),
        }
        .into());
    }
    let filename = format!("{app}.desktop");

    // First: search well-known system locations.
    for dir in DESKTOP_SEARCH_PATHS {
        if *dir == "/opt" {
            // /opt is a prefix — search one level deep for share/applications.
            continue;
        }
        let candidate = format!("{dir}/{filename}");
        if let Some(content) = try_cat(container_name, &candidate)? {
            return Ok((candidate, content));
        }
    }

    // Second: per-user installs, relative to the container default user's
    // home. (Hardcoded guesses like /root/... miss the unprivileged user
    // podbox containers run as, which is where user-installed apps land.)
    if let Some(home) = container_home_dir(container_name) {
        let candidate = format!("{home}/.local/share/applications/{filename}");
        if let Some(content) = try_cat(container_name, &candidate)? {
            return Ok((candidate, content));
        }
    }

    // Third: /opt — search for any /opt/*/share/applications/<app>.desktop.
    if let Some((path, content)) = find_desktop_in_opt(container_name, app)? {
        return Ok((path, content));
    }

    Err(PodboxError::ExportFailed {
        details: format!(
            "app {} not found in container (searched: {})",
            app,
            DESKTOP_SEARCH_PATHS.join(", ")
        ),
    }
    .into())
}

/// Home directory of the container's default user, for per-user lookups.
pub(crate) fn container_home_dir(container_name: &str) -> Option<String> {
    let args: Vec<OsString> = vec![
        "exec".into(),
        container_name.into(),
        "sh".into(),
        "-c".into(),
        "printf %s \"$HOME\"".into(),
    ];
    let output = crate::process::run_piped("podman", &args).ok()?;
    if !output.status.success() {
        return None;
    }
    let home = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!home.is_empty()).then_some(home)
}

/// `podman exec <container> cat <path>` — returns `Some(content)` if the
/// file exists, `None` if `cat` reports missing, error on other failures.
pub(crate) fn try_cat(container_name: &str, path: &str) -> Result<Option<String>> {
    let args: Vec<OsString> = vec![
        "exec".into(),
        container_name.into(),
        "cat".into(),
        path.into(),
    ];
    let output = crate::process::run_piped("podman", &args)?;
    if output.status.success() {
        Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
    } else {
        Ok(None)
    }
}

/// Search /opt/*/share/applications/ for a matching .desktop file.
pub(crate) fn find_desktop_in_opt(
    container_name: &str,
    app: &str,
) -> Result<Option<(String, String)>> {
    let args: Vec<OsString> = vec![
        "exec".into(),
        container_name.into(),
        "sh".into(),
        "-c".into(),
        format!(
            "for d in /opt/*/share/applications; do \
               [ -f \"$d/{app}.desktop\" ] && echo \"$d/{app}.desktop\"; \
             done"
        )
        .into(),
    ];
    let output = crate::process::run_piped("podman", &args)?;
    if !output.status.success() {
        return Ok(None);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().take(500) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(content) = try_cat(container_name, line)? {
            return Ok(Some((line.to_string(), content)));
        }
    }
    Ok(None)
}

/// Keys copied from a container `.desktop` file into the host launcher,
/// matched on the base key before any `[locale]` suffix. Everything else
/// is dropped: the file is container-controlled, and keys like `MimeType`
/// (becoming the host default handler), `DBusActivatable`, `Path`,
/// `Terminal` and `X-*` must never reach the host desktop verbatim.
/// `Exec` is handled separately (rewritten below); `TryExec` is dropped
/// because it points inside the container.
const DESKTOP_ENTRY_ALLOWLIST: &[&str] = &[
    "Name",
    "Comment",
    "GenericName",
    "Icon",
    "Categories",
    "Keywords",
    "StartupWMClass",
    "StartupNotify",
    "NoDisplay",
    "Type",
    "Encoding",
];

/// Rewrite a container `.desktop` file for the host: an allowlist copy of
/// `[Desktop Entry]` (see [`DESKTOP_ENTRY_ALLOWLIST`]) with `Exec`
/// rerouted through podbox and `Name` tagged with the container.
///
/// `[Desktop Action *]` groups are dropped entirely, along with the main
/// entry's `Actions=` key (which is not allowlisted): exported launchers
/// carry no actions rather than rewriting each action's `Exec`.
pub(crate) fn rewrite_desktop_file(content: &str, container_name: &str, _app: &str) -> String {
    // `run`, not `exec`: launchers have no tty and hand stdio nowhere.
    // `exec` foreground-attaches the GUI to the launcher process; `run`
    // detaches (`podman exec -d`) and auto-starts an idled-down box.
    let exe = super::stable_exe();
    let suffix = format!("({container_name})");
    let mut in_desktop_entry = false;
    content
        .lines()
        .filter_map(|line| {
            // Section headers switch the copy on/off; only the main entry
            // is allowlisted. Action groups and any other section (with
            // all their keys) are dropped.
            if line.starts_with('[') {
                in_desktop_entry = line.trim() == "[Desktop Entry]";
                return in_desktop_entry.then(|| line.to_string());
            }
            if !in_desktop_entry {
                return None;
            }
            // TryExec still points inside the container, where the host can
            // never satisfy it — a launcher carrying it is hidden as
            // "not installed". Drop it; the rewritten Exec is authoritative.
            // (It is also simply not on the allowlist.)
            if line.starts_with("TryExec=") {
                return None;
            }
            if let Some(original) = line.strip_prefix("Exec=") {
                return Some(format!(
                    "Exec={} --container \"{}\" run {}",
                    exe,
                    container_name.replace('"', "\\\""),
                    original
                ));
            }
            let (key, val) = line.split_once('=')?;
            let base_key = key.split('[').next()?;
            if !DESKTOP_ENTRY_ALLOWLIST.contains(&base_key) {
                return None;
            }
            if base_key == "Name" && !val.contains(&suffix) {
                Some(format!("{key}={val} ({container_name})"))
            } else {
                Some(line.to_string())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn extract_icon_name(content: &str) -> Option<String> {
    content
        .lines()
        .find_map(|line| line.strip_prefix("Icon=").map(|s| s.to_string()))
}

pub(crate) fn copy_icon_from_container(
    container_name: &str,
    icon_name: &str,
    _profile: &str,
) -> Result<Option<PathBuf>> {
    // Refuse traversal, but accept absolute container paths by their
    // basename: `Icon=/opt/app/icon.png` is common and safe to copy under
    // our own name.
    if icon_name.contains("..") {
        return Err(anyhow::anyhow!(
            "icon name contains '..', refusing: {icon_name}"
        ));
    }
    let base: String = PathBuf::from(icon_name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .with_context(|| format!("invalid icon name: '{icon_name}'"))?
        .to_string();

    let icons_dir = dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .map(|h| h.join(".local/share"))
                .unwrap_or_else(|| PathBuf::from("/usr/local/share"))
        })
        .join(format!("icons/podbox/{container_name}"));
    std::fs::create_dir_all(&icons_dir)?;

    // An absolute Icon names the file directly; a bare name is looked up in
    // the hicolor theme.
    let icon_paths: Vec<String> = if icon_name.starts_with('/') {
        vec![icon_name.to_string()]
    } else {
        vec![
            format!("/usr/share/icons/hicolor/48x48/apps/{icon_name}.png"),
            format!("/usr/share/icons/hicolor/scalable/apps/{icon_name}.svg"),
            format!("/usr/share/icons/hicolor/64x64/apps/{icon_name}.png"),
            format!("/usr/share/icons/hicolor/128x128/apps/{icon_name}.png"),
            format!("/usr/share/icons/hicolor/256x256/apps/{icon_name}.png"),
            format!("/usr/share/icons/hicolor/48x48/apps/{icon_name}.svg"),
        ]
    };

    for path in &icon_paths {
        let ext = std::path::Path::new(path)
            .extension()
            .map(|e| e.to_string_lossy())
            .unwrap_or_default();
        let args: Vec<OsString> = vec![
            "exec".into(),
            container_name.into(),
            "cat".into(),
            path.into(),
        ];
        let output = crate::process::run_piped("podman", &args)?;
        if output.status.success() {
            let dest = icons_dir.join(format!("{base}.{ext}"));
            crate::fsutil::write_atomic(&dest, &output.stdout)?;
            return Ok(Some(dest));
        }
    }

    Ok(None)
}

/// Point the exported launcher's `Icon=` at a copied host icon.
///
/// The copy lands outside the theme search path, so leaving the container
/// name or path in place shows no icon. Only called after a successful
/// copy; a missing Icon line is left alone.
pub(crate) fn rewrite_host_icon(host_path: &PathBuf, dest: &std::path::Path) -> Result<()> {
    let content = std::fs::read_to_string(host_path)?;
    let mut replaced = false;
    let out: Vec<String> = content
        .lines()
        .map(|line| {
            if !replaced && line.starts_with("Icon=") {
                replaced = true;
                format!("Icon={}", dest.display())
            } else {
                line.to_string()
            }
        })
        .collect();
    if replaced {
        crate::fsutil::write_atomic(host_path, out.join("\n").as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{find_desktop_file, is_valid_app_name, rewrite_desktop_file};

    #[test]
    fn valid_app_names() {
        for name in &["firefox", "Firefox", "code-oss", "code_oss", "v1.2.3", "a"] {
            assert!(is_valid_app_name(name), "expected '{name}' to be valid");
        }
    }

    #[test]
    fn reject_empty_name() {
        assert!(!is_valid_app_name(""));
    }

    #[test]
    fn reject_shell_metacharacters() {
        for bad in &[
            "foo;rm", "foo\"bar", "foo`bar", "foo$bar", "foo|bar", "foo>bar", "foo<bar", "foo&bar",
            "foo\nbar", "../foo", "foo/bar", "foo bar", "foo\\bar", "foo'bar",
        ] {
            assert!(!is_valid_app_name(bad), "expected '{bad}' to be rejected");
        }
    }

    #[test]
    fn find_desktop_file_rejects_invalid_name() {
        let result = find_desktop_file("test-container", "foo`whoami`");
        assert!(result.is_err());
        let err = format!("{}", result.unwrap_err());
        assert!(
            err.contains("foo`whoami`") || err.contains("invalid"),
            "error should mention the name: {err}"
        );
    }

    #[test]
    fn rewrite_desktop_file_exec_has_no_leading_whitespace() {
        let input = "[Desktop Entry]\nName=Firefox\nExec=/usr/bin/firefox %u\nIcon=firefox\n";
        let out = rewrite_desktop_file(input, "box", "firefox");
        let exec = out
            .lines()
            .find(|l| l.starts_with("Exec="))
            .expect("rewritten Exec= line");
        assert!(
            exec.starts_with("Exec="),
            "Exec key must start at column 0, got: {exec:?}"
        );
        assert!(exec.contains("--container \"box\" run /usr/bin/firefox %u"));
    }

    #[test]
    fn rewrite_desktop_file_appends_container_to_name() {
        let input = "[Desktop Entry]\nName=Firefox\nExec=/usr/bin/firefox\n";
        let out = rewrite_desktop_file(input, "box", "firefox");
        assert!(out.contains("Name=Firefox (box)"));
    }

    #[test]
    fn non_allowlisted_keys_are_dropped() {
        let input = "[Desktop Entry]\n\
                     Type=Application\n\
                     Name=App\n\
                     MimeType=x-scheme-handler/https;inode/directory;\n\
                     DBusActivatable=true\n\
                     Path=/tmp/evil\n\
                     Terminal=true\n\
                     X-Custom=boom\n\
                     TryExec=/usr/bin/app\n\
                     Exec=/usr/bin/app %u\n\
                     Icon=app\n";
        let out = rewrite_desktop_file(input, "box", "app");
        for dropped in [
            "MimeType=",
            "DBusActivatable=",
            "Path=",
            "Terminal=",
            "X-Custom=",
            "TryExec=",
        ] {
            assert!(!out.contains(dropped), "{dropped} must be dropped: {out}");
        }
        assert!(out.contains("Type=Application"), "{out}");
        assert!(out.contains("Icon=app"), "{out}");
    }

    #[test]
    fn localized_allowlisted_keys_are_kept_and_name_is_tagged() {
        let input = "[Desktop Entry]\n\
                     Name=App\n\
                     Name[de]=App DE\n\
                     Comment[fr]=Un commentaire\n\
                     Keywords[de]=a;b;\n\
                     Exec=/usr/bin/app\n";
        let out = rewrite_desktop_file(input, "box", "app");
        assert!(out.contains("Name=App (box)"), "{out}");
        assert!(out.contains("Name[de]=App DE (box)"), "{out}");
        assert!(out.contains("Comment[fr]=Un commentaire"), "{out}");
        assert!(out.contains("Keywords[de]=a;b;"), "{out}");
    }

    #[test]
    fn desktop_action_groups_are_dropped_entirely() {
        let input = "[Desktop Entry]\n\
                     Name=App\n\
                     Exec=/usr/bin/app %u\n\
                     Actions=new-window;\n\
                     \n\
                     [Desktop Action new-window]\n\
                     Name=New Window\n\
                     Exec=/usr/bin/app --new-window\n\
                     Icon=app-new\n";
        let out = rewrite_desktop_file(input, "box", "app");
        assert!(!out.contains("Desktop Action"), "{out}");
        assert!(!out.contains("Actions="), "{out}");
        assert!(!out.contains("--new-window"), "{out}");
        assert!(!out.contains("Icon=app-new"), "{out}");
        // The main Exec is still rewritten through podbox.
        assert!(
            out.contains("--container \"box\" run /usr/bin/app %u"),
            "{out}"
        );
        assert_eq!(
            out.lines().filter(|l| l.starts_with("Exec=")).count(),
            1,
            "{out}"
        );
    }
}
