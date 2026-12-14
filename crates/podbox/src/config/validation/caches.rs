//! Validation for the two cache mechanisms.
//!
//! Kept out of [`super::validate`] so the rules for a cache path live next
//! to the code that turns it into a mount, rather than in the middle of an
//! already long validation routine.

use std::collections::HashSet;
use std::path::{Component, Path};

use crate::config::{Config, builtin_cache_names};

/// Accept `~/relative` or an absolute path, rejecting `..` escapes, colons
/// (which would corrupt a `Volume=` line) and embedded newlines.
fn check_path(path: &str, label: &str, errors: &mut Vec<String>) {
    let relative = path.strip_prefix("~/").unwrap_or(path);
    let rooted = path.starts_with("~/") || path == "~" || path.starts_with('/');
    if path.trim().is_empty()
        || !rooted
        || path.chars().any(|c| matches!(c, '\n' | '\r' | ':'))
        || Path::new(relative)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        errors.push(format!(
            "{label}: expected '~/path' or an absolute path without '..'"
        ));
    }
}

fn check_name(name: &str, label: &str, errors: &mut Vec<String>) {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        errors.push(format!(
            "{label}: use letters, digits, hyphens, or underscores"
        ));
    }
}

/// The container path a `mounts.extra` entry claims, if it parses.
fn mount_target(mount: &str) -> Option<String> {
    // `host:container:opts` — MountSpec finds the container segment (the
    // first absolute one after the host), so options after the target can
    // never be mistaken for it.
    crate::config::MountSpec::parse(mount).map(|spec| spec.container)
}

/// Canonical form of a container path for overlap comparison.
///
/// A hand-written mount spells the destination absolutely
/// (`/home/<user>/.cache/mbx`) while a cache config uses `~/.cache/mbx`, so
/// both are reduced to the path relative to the container home before
/// being compared.
fn container_key(path: &str) -> String {
    let relative = path.strip_prefix("~/").unwrap_or(path);
    let trimmed = relative.trim_start_matches('/');
    if let Some(rest) = trimmed.strip_prefix("home/") {
        if let Some((_user, tail)) = rest.split_once('/') {
            return tail.to_string();
        }
    }
    if let Some(tail) = trimmed.strip_prefix("root/") {
        return tail.to_string();
    }
    trimmed.to_string()
}

pub(super) fn validate_caches(config: &Config) -> Vec<String> {
    let mut errors = Vec::new();

    // ---- podbox-managed shared volumes ----
    let mut names: HashSet<&str> = HashSet::new();
    for (i, cache) in config.storage.shared_caches.custom.iter().enumerate() {
        let label = format!("storage.shared_caches.custom[{i}]");
        if builtin_cache_names().any(|n| n == cache.name) {
            errors.push(format!(
                "{label}.name: {:?} is reserved for a built-in cache",
                cache.name
            ));
        }
        check_name(&cache.name, &format!("{label}.name"), &mut errors);
        if !names.insert(cache.name.as_str()) {
            errors.push(format!(
                "{label}.name: duplicate cache name {:?}",
                cache.name
            ));
        }
        check_path(
            &cache.container_path,
            &format!("{label}.container_path"),
            &mut errors,
        );
    }

    // ---- host bind mounts ----
    let host = &config.storage.host_caches;
    let mut host_names: HashSet<&str> = HashSet::new();
    for (i, cache) in host.custom.iter().enumerate() {
        let label = format!("storage.host_caches.custom[{i}]");
        if builtin_cache_names().any(|n| n == cache.name) {
            errors.push(format!(
                "{label}.name: {:?} is reserved for a built-in host cache",
                cache.name
            ));
        }
        check_name(&cache.name, &format!("{label}.name"), &mut errors);
        if !host_names.insert(cache.name.as_str()) {
            errors.push(format!(
                "{label}.name: duplicate cache name {:?}",
                cache.name
            ));
        }
        check_path(&cache.host_path, &format!("{label}.host_path"), &mut errors);
        check_path(
            &cache.container_path,
            &format!("{label}.container_path"),
            &mut errors,
        );
    }

    // A host cache and a hand-written extra mount resolving to the same
    // container path would emit two Volume= lines for one target, which
    // Podman rejects with an opaque "duplicate mount point" error. Both
    // mechanisms keep working on their own; only the clash is refused.
    let claimed: Vec<String> = config
        .container
        .mounts
        .extra
        .iter()
        .filter_map(|m| mount_target(m))
        .map(|target| container_key(&target))
        .filter(|k| !k.is_empty())
        .collect();
    let mut host_targets: Vec<(String, String)> = host
        .enabled_paths()
        .iter()
        .map(|p| (container_key(p.container_path), p.cache.to_string()))
        .collect();
    for cache in &host.custom {
        host_targets.push((container_key(&cache.container_path), cache.name.clone()));
    }
    for (target, name) in host_targets {
        if claimed.contains(&target) {
            errors.push(format!(
                "storage.host_caches: {name} targets {target}, which \
                 [container.mounts].extra already mounts; use one mechanism \
                 or the other, not both"
            ));
        }
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CustomCacheConfig, HostCacheConfig};

    fn base() -> Config {
        Config::parse(
            r#"
[image]
base = "fedora:41"
name = "env"
[container]
name = "env"
home = "~/containers/env"
"#,
        )
        .expect("minimal config parses")
    }

    #[test]
    fn clean_config_has_no_cache_errors() {
        let mut config = base();
        config.storage.shared_caches.builtins.pip = true;
        config.storage.host_caches.builtins.mbx = true;
        assert!(validate_caches(&config).is_empty());
    }

    #[test]
    fn host_cache_alone_never_conflicts_with_an_unrelated_extra_mount() {
        let mut config = base();
        config.container.mounts.extra = vec![
            "/home/bet/.config/gh:/home/bet/.config/gh:ro".to_string(),
            "/home/bet/Projects:/home/bet/Projects:z".to_string(),
        ];
        config.storage.host_caches.builtins.mbx = true;
        assert!(validate_caches(&config).is_empty());
    }

    #[test]
    fn host_cache_clashing_with_an_extra_mount_is_refused() {
        let mut config = base();
        config.container.mounts.extra =
            vec!["/home/bet/.cache/mbx:/home/bet/.cache/mbx:rw,z".to_string()];
        config.storage.host_caches.builtins.mbx = true;
        let errors = validate_caches(&config);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("one mechanism or the other"),
            "{errors:?}"
        );
    }

    #[test]
    fn clash_is_detected_for_custom_host_caches_too() {
        let mut config = base();
        config.container.mounts.extra =
            vec!["/home/bet/.cache/zig:/home/bet/.cache/zig:rw,z".to_string()];
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "zig".into(),
            host_path: "~/.cache/zig".into(),
            container_path: "~/.cache/zig".into(),
        });
        assert_eq!(validate_caches(&config).len(), 1);
    }

    #[test]
    fn clash_detection_survives_mount_options_after_the_target() {
        let mut config = base();
        // `z` and `rw` both appear after the target; only the first colon
        // delimits it.
        config.container.mounts.extra = vec!["/srv/mbx:/home/bet/.cache/mbx:rw,z".to_string()];
        config.storage.host_caches.builtins.mbx = true;
        assert_eq!(validate_caches(&config).len(), 1);
    }

    #[test]
    fn built_in_names_cannot_be_shadowed() {
        let mut config = base();
        config.storage.shared_caches.custom.push(CustomCacheConfig {
            name: "cargo".into(),
            container_path: "~/.cargo".into(),
        });
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "mbx".into(),
            host_path: "~/.cache/mbx".into(),
            container_path: "~/.cache/mbx2".into(),
        });
        let errors = validate_caches(&config);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            errors.iter().any(|e| e.contains("built-in cache")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("built-in host cache")),
            "{errors:?}"
        );
    }

    #[test]
    fn generated_builtin_mount_names_cannot_be_shadowed_by_custom_volumes() {
        let mut config = base();
        config.storage.shared_caches.custom.push(CustomCacheConfig {
            name: "yarn-berry-cache".into(),
            container_path: "~/.cache/custom".into(),
        });
        let errors = validate_caches(&config);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("reserved for a built-in cache"));
    }

    #[test]
    fn duplicate_names_within_a_cache_kind_are_rejected() {
        let mut config = base();
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "zig".into(),
            host_path: "~/.cache/zig".into(),
            container_path: "~/.cache/zig".into(),
        });
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "zig".into(),
            host_path: "~/.local/zig".into(),
            container_path: "~/.local/zig".into(),
        });
        assert!(
            validate_caches(&config)
                .iter()
                .any(|e| e.contains("duplicate"))
        );
    }

    #[test]
    fn a_custom_entry_may_not_shadow_a_built_in_in_either_mechanism() {
        let mut config = base();
        config.storage.host_caches.builtins.mbx = true;
        config.storage.shared_caches.builtins.mbx = true;
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "mbx".into(),
            host_path: "~/.cache/other".into(),
            container_path: "~/.cache/other".into(),
        });
        config.storage.shared_caches.custom.push(CustomCacheConfig {
            name: "mbx".into(),
            container_path: "~/.cache/other".into(),
        });
        let errors = validate_caches(&config);
        assert!(
            errors
                .iter()
                .all(|e| e.contains("reserved") || e.contains("duplicate")),
            "{errors:?}"
        );
        // One report per offending entry, not two for the same problem.
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    #[test]
    fn traversal_and_colons_are_rejected_in_every_path_kind() {
        let mut config = base();
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "zig".into(),
            host_path: "~/.cache/../../etc".into(),
            container_path: "~/.cache/zig".into(),
        });
        config.storage.shared_caches.custom.push(CustomCacheConfig {
            name: "weird".into(),
            container_path: "~/.cache/a:b".into(),
        });
        let errors = validate_caches(&config);
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    #[test]
    fn container_paths_may_be_absolute() {
        let mut config = base();
        config.storage.host_caches.custom.push(HostCacheConfig {
            name: "shared".into(),
            host_path: "/var/cache/podbox".into(),
            container_path: "/var/cache/podbox".into(),
        });
        assert!(validate_caches(&config).is_empty());
    }

    /// A host built-in that collides with a hand-written mount is refused,
    /// the same as a custom one. This is the mistake a user actually makes:
    /// they share `~/.npm` by hand, then turn on the `npm` toggle.
    #[test]
    fn host_builtin_clashing_with_an_extra_mount_is_refused() {
        let mut config = base();
        config.container.mounts.extra = vec!["/home/bet/.npm:/home/bet/.npm:rw,z".to_string()];
        config.storage.host_caches.builtins.npm = true;
        let errors = validate_caches(&config);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("npm"), "{errors:?}");
    }

    /// Built-ins are the same directory on both sides, so the container path
    /// a host built-in claims must reduce to the same key a mount is
    /// compared by.
    #[test]
    fn host_builtin_clash_is_detected_for_nested_paths() {
        let mut config = base();
        config.container.mounts.extra =
            vec!["/srv/pnpm:/home/bet/.local/share/pnpm/store:rw,z".to_string()];
        config.storage.host_caches.builtins.pnpm = true;
        assert_eq!(validate_caches(&config).len(), 1);
    }

    /// A built-in on the host side must not clash with itself, or with an
    /// unrelated mount.
    #[test]
    fn host_builtins_do_not_clash_with_each_other_or_unrelated_mounts() {
        let mut config = base();
        config.storage.host_caches.builtins = crate::config::BuiltinCaches {
            cargo: true,
            npm: true,
            pip: true,
            mbx: true,
            ..Default::default()
        };
        config.container.mounts.extra = vec!["/home/bet/Projects:/home/bet/Projects:z".into()];
        assert!(validate_caches(&config).is_empty());
    }
}
