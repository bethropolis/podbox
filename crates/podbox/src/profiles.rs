use std::path::{Path, PathBuf};

pub mod postures;

/// Where a profile definition came from; decides precedence in [`find`]
/// and the origin shown by `podbox profile list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileOrigin {
    /// Shipped with podbox (embedded templates).
    Builtin,
    /// Org-wide, root-owned directory (`/etc/podbox/profiles`).
    System,
    /// The user's `~/.config/podbox/profiles/`.
    User,
}

impl ProfileOrigin {
    /// Stable lowercase label used in listings and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::System => "system",
            Self::User => "user",
        }
    }
}

/// A named, ready-to-use configuration template.
pub struct Profile {
    pub name: String,
    pub label: String,
    pub description: String,
    pub toml: String,
    pub origin: ProfileOrigin,
}

/// List all available profiles: bundled, then system, then user-defined.
pub fn all() -> Vec<Profile> {
    all_in(Some(&user_profiles_dir()), Some(&system_profiles_dir()))
}

/// [`all`] with the user-profiles directory supplied by the caller and no
/// system directory, so tests stay isolated from `/etc/podbox/profiles`.
pub fn all_at(dir: &Path) -> Vec<Profile> {
    all_in(Some(dir), None)
}

/// Full layered view with injectable directories. Precedence when resolving
/// a name is user → system → bundled ([`find_in`]); this listing shows every
/// layer (bundled, then system, then user), including shadowed names.
pub fn all_in(user_dir: Option<&Path>, system_dir: Option<&Path>) -> Vec<Profile> {
    let mut profiles = builtins();
    if let Some(dir) = system_dir {
        profiles.extend(profiles_in(dir, ProfileOrigin::System));
    }
    if let Some(dir) = user_dir {
        profiles.extend(profiles_in(dir, ProfileOrigin::User));
    }
    profiles
}

/// Find a profile by name (case-insensitive).
///
/// User configs in `~/.config/podbox/profiles/` win over system profiles,
/// which win over bundled ones, so `podbox create dev` uses your `dev.toml`,
/// then `/etc/podbox/profiles/dev.toml`, then the bundled template.
pub fn find(name: &str) -> Option<Profile> {
    find_in(
        Some(&user_profiles_dir()),
        Some(&system_profiles_dir()),
        name,
    )
}

/// [`find`] with the user-profiles directory supplied by the caller and no
/// system directory (tests stay isolated from the host's system profiles).
pub fn find_at(dir: &Path, name: &str) -> Option<Profile> {
    find_in(Some(dir), None, name)
}

/// Layered lookup with injectable directories: user, then system, then
/// bundled. `None` disables a layer.
pub fn find_in(user_dir: Option<&Path>, system_dir: Option<&Path>, name: &str) -> Option<Profile> {
    let lower = name.to_lowercase();
    user_dir
        .into_iter()
        .flat_map(|dir| profiles_in(dir, ProfileOrigin::User))
        .chain(
            system_dir
                .into_iter()
                .flat_map(|dir| profiles_in(dir, ProfileOrigin::System)),
        )
        .chain(builtins())
        .find(|p| p.name == lower)
}

/// Find a bundled profile by name, ignoring user overrides.
///
/// Backs the `builtin:<name>` extends target: a user profile that shadows
/// a bundled one can still inherit from the template it replaces.
pub fn find_builtin(name: &str) -> Option<Profile> {
    let lower = name.to_lowercase();
    builtins().into_iter().find(|p| p.name == lower)
}

/// Find a system profile by name, ignoring user overrides.
///
/// Backs the `system:<name>` extends target: a user profile that shadows an
/// org-wide profile can still inherit from the system definition.
pub fn find_system(name: &str) -> Option<Profile> {
    find_system_at(&system_profiles_dir(), name)
}

/// [`find_system`] with the system-profiles directory supplied by the caller.
pub fn find_system_at(dir: &Path, name: &str) -> Option<Profile> {
    let lower = name.to_lowercase();
    profiles_in(dir, ProfileOrigin::System)
        .into_iter()
        .find(|p| p.name == lower)
}

fn builtins() -> Vec<Profile> {
    vec![cachy(), fedora(), ubuntu(), dev()]
}

fn user_profiles_dir() -> PathBuf {
    crate::config::config_dir().join("profiles")
}

/// Org-wide, root-owned profiles directory. `PODBOX_SYSTEM_PROFILES_DIR`
/// overrides it (staged fleet profiles, portable installs, tests); empty or
/// unset means `/etc/podbox/profiles`.
pub fn system_profiles_dir() -> PathBuf {
    std::env::var_os("PODBOX_SYSTEM_PROFILES_DIR")
        .map(PathBuf::from)
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("/etc/podbox/profiles"))
}

/// User profiles found in `dir` (every `.toml` file, named by its stem).
pub fn user_profiles_at(dir: &Path) -> Vec<Profile> {
    profiles_in(dir, ProfileOrigin::User)
}

fn profiles_in(dir: &Path, origin: ProfileOrigin) -> Vec<Profile> {
    let mut profiles = Vec::new();
    if dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.extension().map(|e| e == "toml").unwrap_or(false)
                && let Ok(content) = std::fs::read_to_string(&path)
            {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let description = match origin {
                    ProfileOrigin::System => format!("System profile ({name})"),
                    ProfileOrigin::User | ProfileOrigin::Builtin => {
                        format!("User-defined profile ({name})")
                    }
                };
                profiles.push(Profile {
                    label: name.clone(),
                    description,
                    toml: content,
                    name,
                    origin,
                });
            }
        }
    }
    profiles
}

fn cachy() -> Profile {
    Profile {
        name: "cachy".into(),
        label: "CachyOS".into(),
        description: "CachyOS-based environment optimized for gaming".into(),
        toml: include_str!("profiles/cachy.toml").into(),
        origin: ProfileOrigin::Builtin,
    }
}

fn fedora() -> Profile {
    Profile {
        name: "fedora".into(),
        label: "Fedora".into(),
        description: "Fedora-based general-purpose environment".into(),
        toml: include_str!("profiles/fedora.toml").into(),
        origin: ProfileOrigin::Builtin,
    }
}

fn ubuntu() -> Profile {
    Profile {
        name: "ubuntu".into(),
        label: "Ubuntu".into(),
        description: "Ubuntu-based general-purpose environment".into(),
        toml: include_str!("profiles/ubuntu.toml").into(),
        origin: ProfileOrigin::Builtin,
    }
}

fn dev() -> Profile {
    Profile {
        name: "dev".into(),
        label: "Dev".into(),
        description: "CachyOS-based development environment with mise, neovim, git, and dev tooling pre-installed".into(),
        toml: include_str!("profiles/dev.toml").into(),
        origin: ProfileOrigin::Builtin,
    }
}

/// List profile names for tab completion / CLI hints.
pub fn list_names() -> Vec<String> {
    all().into_iter().map(|p| p.name).collect()
}

/// [`list_names`] with the user-profiles directory supplied by the caller
/// and no system layer.
pub fn list_names_at(dir: &Path) -> Vec<String> {
    all_at(dir).into_iter().map(|p| p.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_profile(dir: &Path, name: &str, marker: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(format!("{name}.toml")), marker).unwrap();
    }

    #[test]
    fn lookup_precedence_is_user_then_system_then_bundled() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let system = tmp.path().join("system");
        write_profile(&user, "shared", "user-marker");
        write_profile(&system, "shared", "system-marker");
        write_profile(&system, "org", "org-marker");
        write_profile(&system, "ubuntu", "system-ubuntu");

        let found = find_in(Some(&user), Some(&system), "shared").expect("shared");
        assert_eq!(found.origin, ProfileOrigin::User);
        assert_eq!(found.toml, "user-marker");

        // System beats the bundled template of the same name.
        let found = find_in(Some(&user), Some(&system), "ubuntu").expect("ubuntu");
        assert_eq!(found.origin, ProfileOrigin::System);
        assert_eq!(found.toml, "system-ubuntu");

        // System-only names resolve from the system layer.
        let found = find_in(Some(&user), Some(&system), "org").expect("org");
        assert_eq!(found.origin, ProfileOrigin::System);
        assert_eq!(found.toml, "org-marker");

        // Untouched bundled names still come from the builtin layer.
        let found = find_in(Some(&user), Some(&system), "cachy").expect("cachy");
        assert_eq!(found.origin, ProfileOrigin::Builtin);

        // Case-insensitive, like the old find.
        assert_eq!(
            find_in(Some(&user), Some(&system), "ORG").unwrap().origin,
            ProfileOrigin::System
        );
    }

    #[test]
    fn forced_layers_ignore_higher_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let system = tmp.path().join("system");
        write_profile(&user, "shared", "user-marker");
        write_profile(&system, "shared", "system-marker");

        let sys = find_system_at(&system, "shared").expect("system copy");
        assert_eq!(sys.origin, ProfileOrigin::System);
        assert_eq!(sys.toml, "system-marker");
        // `system:` never falls through to user or bundled profiles.
        assert!(find_system_at(&system, "user-only").is_none());
        assert!(find_system_at(&system, "cachy").is_none());
        write_profile(&user, "user-only", "x");
        assert!(find_system_at(&system, "user-only").is_none());
    }

    #[test]
    fn profiles_in_sorts_entries_by_file_path() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        write_profile(&user, "zeta", "z");
        write_profile(&user, "alpha", "a");
        write_profile(&user, "mid", "m");

        let names: Vec<String> = profiles_in(&user, ProfileOrigin::User)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(
            names,
            vec!["alpha".to_string(), "mid".to_string(), "zeta".to_string()]
        );
    }

    #[test]
    fn test_helpers_stay_isolated_from_the_system_layer() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        write_profile(&user, "mine", "mine-marker");
        assert!(find_at(&user, "mine").is_some());
        let names = list_names_at(&user);
        assert!(names.iter().any(|n| n == "mine"));
        assert!(!names.is_empty());
    }

    #[test]
    fn all_in_lists_all_layers_with_origins() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let system = tmp.path().join("system");
        write_profile(&user, "shared", "u");
        write_profile(&system, "shared", "s");
        write_profile(&system, "org", "s");

        let all = all_in(Some(&user), Some(&system));
        let by_name = |name: &str, origin: ProfileOrigin| {
            all.iter().any(|p| p.name == name && p.origin == origin)
        };
        assert!(by_name("cachy", ProfileOrigin::Builtin));
        assert!(by_name("org", ProfileOrigin::System));
        assert!(by_name("shared", ProfileOrigin::System));
        assert!(by_name("shared", ProfileOrigin::User));
        let org = all.iter().find(|p| p.name == "org").unwrap();
        assert!(
            org.description.contains("System profile"),
            "{}",
            org.description
        );
    }
}
