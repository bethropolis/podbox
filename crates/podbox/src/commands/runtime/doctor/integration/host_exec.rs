//! `host-exec` allowlist path checks: existence, executability, and
//! whether the binary sits somewhere the container can write.

use std::path::{Path, PathBuf};

use podbox::config::{Config, MountSpec, expand_tilde};

use super::super::Check;

/// Canonical host paths the container can write to: the container home
/// volume, read-write extra mounts, host-cache bind mounts, and
/// read-write XDG dirs. Paths that cannot be canonicalized (they do not
/// exist yet) are skipped — the container cannot replace a binary under
/// a mount that is not there.
fn guest_writable_host_paths(config: &Config) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push_canonical = |path: &Path| {
        if let Ok(canonical) = path.canonicalize()
            && !out.contains(&canonical)
        {
            out.push(canonical);
        }
    };

    // The isolated home volume: everything under it is container-writable.
    push_canonical(&config.container.home);

    // Extra mounts, rw side only. A non-absolute host side is a named
    // volume, not a plain host path to compare against.
    for mount in &config.container.mounts.extra {
        let Some(spec) = MountSpec::parse(mount) else {
            continue;
        };
        if spec.has_opt("ro") {
            continue;
        }
        let host = expand_tilde(&spec.host);
        if host.is_absolute() {
            push_canonical(&host);
        }
    }

    // Host caches bind host directories into the container (built-ins at
    // their `~/`-relative home path on both sides; customs wherever the
    // config says).
    if let Some(home) = dirs::home_dir() {
        for path in config.storage.host_caches.enabled_paths() {
            push_canonical(&home.join(path.container_path.trim_start_matches("~/")));
        }
    }
    for cache in &config.storage.host_caches.custom {
        push_canonical(&expand_tilde(&cache.host_path));
    }

    // Read-write XDG dirs are bind-mounted writable.
    if let Ok(xdg) = podbox::xdg::resolve(&config.integration.xdg_dirs) {
        for dir in [
            &xdg.documents,
            &xdg.downloads,
            &xdg.pictures,
            &xdg.music,
            &xdg.videos,
            &xdg.desktop,
            &xdg.projects,
        ] {
            if let Some(dir) = dir
                && dir.read_write
            {
                push_canonical(&dir.path);
            }
        }
    }

    out
}

pub(crate) fn check_host_exec(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    // ── host-exec allowlist paths: existence + executable ──
    if config.integration.host_exec.enabled {
        if let Some(map) = &config.integration.host_exec.allowlist {
            // Only meaningful with entries to check; also avoids resolving
            // XDG dirs (a subprocess probe) for an empty allowlist.
            let writable_paths = if map.is_empty() {
                Vec::new()
            } else {
                guest_writable_host_paths(config)
            };
            let mut sorted: Vec<_> = map.iter().collect();
            sorted.sort_by_key(|(k, _)| *k);
            for (alias, entry) in sorted {
                let path = entry.path();
                let p = Path::new(path);
                let check_name = format!("host-exec: {alias}");
                match std::fs::metadata(p) {
                    Ok(meta) => {
                        if !meta.is_file() {
                            out.push(Check::new(
                                check_name,
                                "fail",
                                format!("'{alias}' → {path} is not a regular file"),
                            ));
                        } else {
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let mode = meta.permissions().mode();
                                if mode & 0o111 == 0 {
                                    out.push(Check::new(
                                        check_name,
                                        "warn",
                                        format!(
                                            "'{alias}' → {path} is not executable (mode {mode:o})"
                                        ),
                                    ));
                                } else {
                                    let filter = if entry.filter_enabled() {
                                        "filter: ON (sanitized)"
                                    } else {
                                        "filter: OFF (unfiltered)"
                                    };
                                    let shim = if entry.shim_enabled() {
                                        "shim: yes"
                                    } else {
                                        "shim: no"
                                    };
                                    out.push(Check::new(
                                        check_name,
                                        "pass",
                                        format!("'{alias}' → {path} [{shim}, {filter}]"),
                                    ));
                                }
                            }
                            #[cfg(not(unix))]
                            {
                                let filter = if entry.filter_enabled() {
                                    "filter: ON (sanitized)"
                                } else {
                                    "filter: OFF (unfiltered)"
                                };
                                let shim = if entry.shim_enabled() {
                                    "shim: yes"
                                } else {
                                    "shim: no"
                                };
                                out.push(Check::new(
                                    check_name,
                                    "pass",
                                    format!("'{alias}' → {path} [{shim}, {filter}]"),
                                ));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        out.push(Check::new(
                            check_name,
                            "fail",
                            format!("'{alias}' → {path} not found: {e}"),
                        ));
                    }
                    Err(e) => {
                        out.push(Check::new(
                            check_name,
                            "warn",
                            format!("'{alias}' → {path} could not be checked: {e}"),
                        ));
                    }
                }
                // Writable check: an allowlisted binary the container can
                // replace is host code execution waiting to happen. An
                // unresolvable path was already reported above; skip here.
                if let Ok(canonical) = std::fs::canonicalize(p) {
                    let writable_name = format!("host-exec: {alias} writable");
                    match writable_paths
                        .iter()
                        .find(|candidate| canonical.starts_with(candidate))
                    {
                        Some(mount) => out.push(Check::new(
                            writable_name,
                            "warn",
                            format!(
                                "host-exec binary '{path}' is writable from inside the \
                                 container (under {}) — the container can replace it",
                                mount.display()
                            ),
                        )),
                        None => out.push(Check::new(
                            writable_name,
                            "pass",
                            format!(
                                "host-exec binary '{path}' is not writable from inside \
                                 the container"
                            ),
                        )),
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{check_host_exec, guest_writable_host_paths};
    use podbox::config::Config;

    /// An executable file at `path`, so the existence checks pass and only
    /// the writable check decides.
    fn executable(path: &std::path::Path) {
        std::fs::write(path, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn config_with(
        home: &std::path::Path,
        bin: &std::path::Path,
        extra_mounts: &[String],
    ) -> Config {
        let mut cfg = Config::parse(&format!(
            "[image]\nbase = \"fedora:44\"\nname = \"x\"\n\
             [container]\nname = \"x\"\nhome = \"{}\"\n\
             [integration.host_exec]\nenabled = true\n\
             [integration.host_exec.allowlist]\nmytool = \"{}\"\n",
            home.display(),
            bin.display()
        ))
        .unwrap();
        cfg.container
            .mounts
            .extra
            .extend(extra_mounts.iter().cloned());
        cfg
    }

    fn writable_check(cfg: &Config) -> (String, String) {
        let checks = check_host_exec(cfg);
        let check = checks
            .iter()
            .find(|c| c.name == "host-exec: mytool writable")
            .unwrap_or_else(|| panic!("no writable check in {checks:?}"));
        (check.status.to_string(), check.message.clone())
    }

    #[test]
    fn binary_under_the_home_volume_warns() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("containers/x");
        std::fs::create_dir_all(&home).unwrap();
        let bin = home.join("mytool");
        executable(&bin);

        let cfg = config_with(&home, &bin, &[]);
        let (status, message) = writable_check(&cfg);
        assert_eq!(status, "warn", "{message}");
        assert!(message.contains("can replace it"), "{message}");
        assert!(
            guest_writable_host_paths(&cfg).contains(&std::fs::canonicalize(&home).unwrap()),
            "home volume must be a writable path"
        );
    }

    #[test]
    fn binary_outside_every_writable_path_passes() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("containers/x");
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let bin = elsewhere.join("mytool");
        executable(&bin);

        let cfg = config_with(&home, &bin, &[]);
        let (status, message) = writable_check(&cfg);
        assert_eq!(status, "pass", "{message}");
    }

    #[test]
    fn read_only_mount_does_not_warn_but_read_write_does() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("containers/x");
        let shared = root.path().join("shared");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        let bin = shared.join("mytool");
        executable(&bin);

        let ro = format!("{}:/work:ro", shared.display());
        let (status, _) = writable_check(&config_with(&home, &bin, &[ro]));
        assert_eq!(status, "pass");

        let rw = format!("{}:/work", shared.display());
        let (status, message) = writable_check(&config_with(&home, &bin, &[rw]));
        assert_eq!(status, "warn", "{message}");
    }

    #[test]
    fn unresolvable_binary_gets_no_writable_check() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("containers/x");
        std::fs::create_dir_all(&home).unwrap();
        let missing = home.join("no-such-tool");

        let cfg = config_with(&home, &missing, &[]);
        let checks = check_host_exec(&cfg);
        assert!(
            checks
                .iter()
                .all(|c| c.name != "host-exec: mytool writable"),
            "{checks:?}"
        );
        // The existence check still reports the miss.
        assert!(checks.iter().any(|c| c.status == "fail"), "{checks:?}");
    }
}
