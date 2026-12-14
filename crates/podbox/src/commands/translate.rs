use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Result;

use podbox::config::Config;
use podbox::xdg::ResolvedXdgDirs;

use crate::commands::runtime::mount_map;

/// Convert a host path to a container path (or vice versa).
pub fn run_translate_path(
    config: &Config,
    xdg: &ResolvedXdgDirs,
    to_container: bool,
    to_host: bool,
    path_str: &str,
) -> Result<()> {
    let write_path = |path: &str| -> Result<()> {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(path.as_bytes())?;
        stdout.write_all(b"\n")?;
        Ok(())
    };
    let host_home = dirs::home_dir().unwrap_or_default();
    let home_in_container = container_home_name(&host_home);
    let host_path = if Path::new(path_str).is_relative() {
        std::env::current_dir().map_or_else(|_| PathBuf::from(path_str), |d| d.join(path_str))
    } else {
        PathBuf::from(path_str)
    };
    // One shared bind map (spec 09/O3): home volume, XDG dirs, extra
    // mounts and the stamped project root — the same pairs workdir
    // resolution and guest OSC 7 reporting use, so all three agree.
    let mounts = mount_map(config, &home_in_container, Some(xdg));

    if to_container {
        let translated =
            to_container_path(&host_path, &mounts).unwrap_or_else(|| path_str.to_owned());
        write_path(&translated)?;
    }

    if to_host {
        let translated = to_host_path(path_str, &mounts).unwrap_or_else(|| path_str.to_owned());
        write_path(&translated)?;
    }

    Ok(())
}

/// The container-side home path for the host user.
fn container_home_name(host_home: &Path) -> String {
    host_home
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| *name != "root")
        .map_or_else(|| "/root".to_string(), |name| format!("/home/{name}"))
}

/// Longest-prefix translation over `(prefix, replacement)` pairs.
/// Component-wise matching, so `/work2` never matches a `/work` prefix.
fn translate_prefix<'a>(
    path: &Path,
    pairs: impl Iterator<Item = (&'a PathBuf, &'a PathBuf)>,
) -> Option<String> {
    let mut best: Option<(usize, &PathBuf, &PathBuf)> = None;
    for (prefix, replacement) in pairs {
        if path == prefix || path.starts_with(prefix) {
            let depth = prefix.components().count();
            if best.is_none_or(|(n, _, _)| depth > n) {
                best = Some((depth, prefix, replacement));
            }
        }
    }
    let (_, (prefix, replacement)) = match best {
        Some((d, p, r)) => (d, (p, r)),
        None => return None,
    };
    match path.strip_prefix(prefix) {
        Ok(rel) if !rel.as_os_str().is_empty() => {
            Some(replacement.join(rel).to_string_lossy().into_owned())
        }
        _ => Some(replacement.to_string_lossy().into_owned()),
    }
}

/// Host path → container path through the shared mount map. Shared XDG
/// directories and the project root win over the container home by being
/// longer prefixes; an unshared host path has no container path, and
/// inventing one breaks round-trips.
fn to_container_path(host_path: &Path, mounts: &[(PathBuf, PathBuf)]) -> Option<String> {
    translate_prefix(host_path, mounts.iter().map(|(h, c)| (h, c)))
}

/// Container path → host path, the inverse mapping.
fn to_host_path(path_str: &str, mounts: &[(PathBuf, PathBuf)]) -> Option<String> {
    translate_prefix(Path::new(path_str), mounts.iter().map(|(h, c)| (c, h)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mounts() -> Vec<(PathBuf, PathBuf)> {
        vec![
            (
                PathBuf::from("/home/user/containers/dev"),
                PathBuf::from("/home/user"),
            ),
            (
                PathBuf::from("/host/Documents"),
                PathBuf::from("/home/user/Documents"),
            ),
            (
                PathBuf::from("/host/Projects"),
                PathBuf::from("/home/user/Projects"),
            ),
            (PathBuf::from("/srv/work"), PathBuf::from("/work")),
        ]
    }

    #[test]
    fn maps_container_home_to_the_container_home() {
        let translated =
            to_container_path(Path::new("/home/user/containers/dev/notes.txt"), &mounts());
        assert_eq!(translated.as_deref(), Some("/home/user/notes.txt"));
    }

    #[test]
    fn maps_projects_both_ways() {
        let translated = to_container_path(Path::new("/host/Projects/podbox"), &mounts());
        assert_eq!(translated.as_deref(), Some("/home/user/Projects/podbox"));

        let back = to_host_path("/home/user/Projects/podbox", &mounts());
        assert_eq!(back.as_deref(), Some("/host/Projects/podbox"));
    }

    #[test]
    fn exact_shared_paths_round_trip() {
        let back = to_host_path("/home/user/Documents", &mounts());
        assert_eq!(back.as_deref(), Some("/host/Documents"));

        let back = to_host_path("/home/user", &mounts());
        assert_eq!(back.as_deref(), Some("/home/user/containers/dev"));
    }

    #[test]
    fn unshared_host_path_has_no_container_path() {
        assert_eq!(
            to_container_path(Path::new("/home/user/.ssh/id_rsa"), &mounts()),
            None
        );
    }

    #[test]
    fn maps_container_home_back_to_the_host_path() {
        let back = to_host_path("/home/user/src/main.rs", &mounts());
        assert_eq!(
            back.as_deref(),
            Some("/home/user/containers/dev/src/main.rs")
        );
    }

    #[test]
    fn extra_mounts_and_longest_prefix_win() {
        let translated = to_container_path(Path::new("/srv/work/pkg"), &mounts());
        assert_eq!(translated.as_deref(), Some("/work/pkg"));
        // Component boundaries: /srv/work2 is not under /srv/work.
        assert_eq!(to_container_path(Path::new("/srv/work2"), &mounts()), None);
        let back = to_host_path("/work/pkg", &mounts());
        assert_eq!(back.as_deref(), Some("/srv/work/pkg"));
    }
}
