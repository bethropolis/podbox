use std::path::{Path, PathBuf};

use anyhow::Result;

use podbox::config::Config;
use podbox::env::HostEnv;
use podbox::xdg::ResolvedXdgDirs;

/// Everything a runtime command needs to know about its target container.
///
/// `enter`, `exec` and `run` all resolve this same handful of values before
/// they build a `podman exec` line. Carrying them together keeps each
/// signature about the command being run rather than the container it runs
/// in, and stops a swapped pair of same-typed parameters from compiling.
///
/// Every field is a shared reference or a `bool`, so the context is `Copy`
/// and a function can destructure it back into the names its body already
/// uses:
///
/// ```ignore
/// let RunContext { env, config, name, xdg, env_overrides, dry_run } = ctx;
/// ```
#[derive(Clone, Copy)]
pub(crate) struct RunContext<'a> {
    pub env: &'a HostEnv,
    pub config: &'a Config,
    pub xdg: &'a ResolvedXdgDirs,
    pub name: &'a str,
    /// `-e KEY=VALUE` overrides given on the command line.
    pub env_overrides: &'a [String],
    pub dry_run: bool,
}

/// Canonicalize a host prefix when it exists; an unusable path stays as
/// configured so pure mapping callers (e.g. `translate-path` with paths
/// that need not exist on this host) still translate by spelling.
fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn push_unique(mounts: &mut Vec<(PathBuf, PathBuf)>, pair: (PathBuf, PathBuf)) {
    if !mounts.contains(&pair) {
        mounts.push(pair);
    }
}

/// The box's host→container bind map: `(host path, container path)` pairs
/// for the container home, the resolved XDG directories, extra mounts and
/// (spec 09 follow-up) the stamped project root.
///
/// Shared by workdir resolution, `translate-path` and the
/// `PODBOX_PATH_MAP` env the host passes for guest OSC 7 reporting, so all
/// three agree on where a host directory lives inside the container.
/// `home_in_container` is the container-side home (`/home/<user>`); `xdg`
/// is `None` when the caller did not resolve the XDG directories (their
/// bindings are then simply unknown and not mapped).
pub(crate) fn mount_map(
    config: &Config,
    home_in_container: &str,
    xdg: Option<&ResolvedXdgDirs>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut mounts: Vec<(PathBuf, PathBuf)> = Vec::new();

    push_unique(
        &mut mounts,
        (
            canonical_or(&config.container.home),
            PathBuf::from(home_in_container),
        ),
    );

    if let Some(xdg) = xdg {
        let xdg_map: &[(&Option<podbox::xdg::ResolvedXdgDir>, &str)] = &[
            (&xdg.documents, "Documents"),
            (&xdg.downloads, "Downloads"),
            (&xdg.pictures, "Pictures"),
            (&xdg.music, "Music"),
            (&xdg.videos, "Videos"),
            (&xdg.desktop, "Desktop"),
            (&xdg.projects, "Projects"),
        ];
        for (dir, name) in xdg_map {
            if let Some(resolved) = dir {
                push_unique(
                    &mut mounts,
                    (
                        canonical_or(&resolved.path),
                        PathBuf::from(format!("{home_in_container}/{name}")),
                    ),
                );
            }
        }
    }

    for mount in &config.container.mounts.extra {
        let Some(spec) = podbox::config::MountSpec::parse(mount) else {
            continue;
        };
        let host_path = podbox::config::expand_tilde(&spec.host);
        push_unique(
            &mut mounts,
            (canonical_or(&host_path), PathBuf::from(spec.container)),
        );
    }

    // Project mount (08 follow-up): the host-side resolution stamps the
    // project root, and codegen binds it same-path or under /workspace —
    // workdir resolution and path translation must see the same pair or
    // `enter` here lands in the container home instead of the project.
    if let Some(root) = &config.project_root {
        use podbox::config::types::project::ProjectMount;
        match config.project.effective_mount(config.project_origin) {
            ProjectMount::SamePath => {
                push_unique(&mut mounts, (canonical_or(root), root.clone()));
            }
            ProjectMount::Workspace => {
                let dir_name = root
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "project".to_string());
                push_unique(
                    &mut mounts,
                    (
                        canonical_or(root),
                        PathBuf::from(format!("/workspace/{dir_name}")),
                    ),
                );
            }
            ProjectMount::Unset | ProjectMount::None => {}
        }
    }

    mounts
}

/// Resolve the working directory inside the container from the host CWD.
///
/// Builds a map of host→container mount paths from the config, canonicalizes
/// the host CWD, and picks the longest-prefix match. Falls back to
/// `/home/<username>` when nothing matches.
pub(super) fn resolve_container_workdir(
    config: &Config,
    env: &HostEnv,
    xdg: &ResolvedXdgDirs,
    strict: bool,
) -> Result<String> {
    let home = format!("/home/{}", env.username);

    let host_cwd = match std::env::current_dir() {
        Ok(p) => match std::fs::canonicalize(&p) {
            Ok(c) => c,
            Err(err) if strict => anyhow::bail!(
                "cannot canonicalize current directory '{}': {err}",
                p.display()
            ),
            Err(_) => p,
        },
        Err(err) if strict => anyhow::bail!("cannot resolve current directory: {err}"),
        Err(_) => return Ok(home.clone()),
    };

    let mounts = mount_map(config, &home, Some(xdg));

    if let Some(path) = translate_host_path(&host_cwd, &mounts) {
        return Ok(path);
    }
    if strict {
        anyhow::bail!(
            "Current directory '{}' is not accessible inside container '{}'.\nHint: Add it to '{}.toml' under [container.mounts] extra = [\"/path/to/dir:/path/to/dir:z\"]",
            host_cwd.display(),
            config.container.name,
            config.container.name
        );
    }
    Ok(home)
}

fn translate_host_path(host_cwd: &Path, mounts: &[(PathBuf, PathBuf)]) -> Option<String> {
    let mut best: Option<(PathBuf, PathBuf)> = None;
    for (host_path, container_path) in mounts {
        if host_cwd == host_path || host_cwd.starts_with(host_path) {
            match &best {
                Some((best_host, _))
                    if best_host.components().count() >= host_path.components().count() => {}
                _ => best = Some((host_path.clone(), container_path.clone())),
            }
        }
    }

    best.map(
        |(host_path, container_path)| match host_cwd.strip_prefix(&host_path) {
            Ok(rel) if !rel.as_os_str().is_empty() => {
                container_path.join(rel).to_string_lossy().to_string()
            }
            _ => container_path.to_string_lossy().to_string(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{mount_map, translate_host_path};
    use std::path::PathBuf;

    fn minimal_config() -> podbox::config::Config {
        podbox::config::Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n",
        )
        .unwrap()
    }

    #[test]
    fn mount_map_includes_stamped_project_root_same_path() {
        use podbox::config::types::project::ProjectMount;
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().to_path_buf();
        let mut cfg = minimal_config();
        cfg.project_root = Some(root_path.clone());
        cfg.project_origin = true;
        // Unset mount for a project-origin definition means same-path.
        assert_eq!(
            cfg.project.effective_mount(cfg.project_origin),
            ProjectMount::SamePath
        );
        let mounts = mount_map(&cfg, "/home/tester", None);
        let canonical = std::fs::canonicalize(&root_path).unwrap();
        assert!(
            mounts.contains(&(canonical.clone(), root_path.clone())),
            "{mounts:?}"
        );
        assert_eq!(
            translate_host_path(&canonical.join("src"), &mounts),
            Some(root_path.join("src").to_string_lossy().into_owned())
        );
    }

    #[test]
    fn mount_map_includes_stamped_project_root_workspace() {
        use podbox::config::types::project::ProjectMount;
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().join("myrepo");
        std::fs::create_dir_all(&root_path).unwrap();
        let mut cfg = minimal_config();
        cfg.project.mount = ProjectMount::Workspace;
        cfg.project_root = Some(root_path.clone());
        let mounts = mount_map(&cfg, "/home/tester", None);
        let canonical = std::fs::canonicalize(&root_path).unwrap();
        assert!(
            mounts.contains(&(canonical.clone(), PathBuf::from("/workspace/myrepo"))),
            "{mounts:?}"
        );
        assert_eq!(
            translate_host_path(&canonical.join("src"), &mounts).as_deref(),
            Some("/workspace/myrepo/src")
        );
    }

    #[test]
    fn mount_map_without_project_root_has_no_workspace_candidate() {
        let cfg = minimal_config();
        let mounts = mount_map(&cfg, "/home/tester", None);
        assert!(
            mounts
                .iter()
                .all(|(_, c)| !c.to_string_lossy().starts_with("/workspace")),
            "{mounts:?}"
        );
    }

    #[test]
    fn translates_using_longest_mount_prefix_and_respects_boundaries() {
        let mounts = vec![
            (PathBuf::from("/work"), PathBuf::from("/home/user/Work")),
            (PathBuf::from("/work/project"), PathBuf::from("/workspace")),
        ];
        assert_eq!(
            translate_host_path(&PathBuf::from("/work/project/src"), &mounts).as_deref(),
            Some("/workspace/src")
        );
        assert_eq!(translate_host_path(&PathBuf::from("/work2"), &mounts), None);
    }
}
