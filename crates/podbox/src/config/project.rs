//! Project-local definition discovery: the `.podbox.toml` a directory tree
//! carries.
//!
//! [`ProjectLocator::find`] walks from a starting directory towards the
//! filesystem root looking for `.podbox.toml`, so commands run inside a
//! project subtree resolve that project's definition without naming it.
//! The walk stops *after* checking a directory that is the user's home, a
//! filesystem root, or a repository root (one containing `.git`): discovery
//! must not escape the project — or the home directory — into some
//! unrelated ancestor's definition.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Config;

/// A located project definition file and the directory that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// Path of the `.podbox.toml` that was found.
    pub path: PathBuf,
    /// Directory containing [`path`](Self::path) — the project root.
    pub root: PathBuf,
}

/// Finds the nearest enclosing `.podbox.toml`.
pub struct ProjectLocator;

impl ProjectLocator {
    /// Walk ancestors of `cwd` (inclusive) looking for `.podbox.toml`.
    ///
    /// At each directory `.podbox.toml` is checked first; the walk then
    /// stops after a directory that is `$HOME`, a filesystem root, or
    /// contains `.git`. The first hit wins.
    ///
    /// Paths are compared lexically, exactly as given: `cwd` is *not*
    /// canonicalized, so a symlinked working directory is walked under its
    /// spelled path, and the home stop only triggers when an ancestor is
    /// spelled exactly like `dirs::home_dir()`. That keeps discovery cheap
    /// and predictable — a symlink spelling that misses the home stop still
    /// terminates at `.git` or the filesystem root.
    pub fn find(cwd: &Path) -> Option<ProjectFile> {
        Self::find_from(cwd, dirs::home_dir().as_deref())
    }

    /// [`find`](Self::find) with the home directory supplied, factored out
    /// so tests need no environment mutation.
    fn find_from(cwd: &Path, home: Option<&Path>) -> Option<ProjectFile> {
        for dir in cwd.ancestors() {
            let candidate = dir.join(".podbox.toml");
            if candidate.is_file() {
                return Some(ProjectFile {
                    path: candidate,
                    root: dir.to_path_buf(),
                });
            }
            // Stop AFTER checking this directory: a definition in `$HOME`
            // itself (or in a repo root) still counts, but the walk never
            // escapes past it into an unrelated outer definition.
            let at_home = home.is_some_and(|home| dir == home);
            let at_root = dir.parent().is_none();
            if at_home || at_root || dir.join(".git").exists() {
                break;
            }
        }
        None
    }
}

/// Whether a path names a project definition file (`.podbox.toml`).
pub fn is_project_file(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == ".podbox.toml")
}

/// Classify a resolved definition file's origin.
///
/// A `.podbox.toml` found outside the config directory is a project file
/// (gated, same-path mount by default); everything under the config
/// directory is a profile; an explicit `--config` anywhere else is
/// explicit (trusted, no default mount). The comparison canonicalizes
/// both sides when possible so a symlinked config dir still classifies
/// as `Profile`.
pub fn origin_for_path(path: &Path, explicit: bool) -> ConfigOrigin {
    let config_dir = super::config_dir();
    let under_config = {
        let path_canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let dir_canon = std::fs::canonicalize(&config_dir).unwrap_or_else(|_| config_dir.clone());
        path_canon.starts_with(&dir_canon) || path.starts_with(&config_dir)
    };
    if under_config {
        return ConfigOrigin::Profile(path.to_path_buf());
    }
    if is_project_file(path) && !explicit {
        let root = path
            .parent()
            .map_or_else(|| std::path::PathBuf::from("."), Path::to_path_buf);
        return ConfigOrigin::Project {
            path: path.to_path_buf(),
            root,
        };
    }
    if explicit {
        ConfigOrigin::Explicit(path.to_path_buf())
    } else {
        // A registry-recorded file that is not literally named
        // `.podbox.toml` still came from a project: its parent queued it.
        // Treat non-config-dir files as project files so the gate applies.
        let root = path
            .parent()
            .map_or_else(|| std::path::PathBuf::from("."), Path::to_path_buf);
        ConfigOrigin::Project {
            path: path.to_path_buf(),
            root,
        }
    }
}

/// Where a resolved definition came from.
///
/// The trust gate and the `[project].mount` default both key off this:
/// only [`Project`](Self::Project) definitions are gated by the trust
/// store, and only they default to a same-path mount. Files under the
/// config directory and explicit `--config` paths are trusted by
/// definition — the user pointed at them deliberately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigOrigin {
    /// An explicit `--config <PATH>` outside the config directory.
    Explicit(PathBuf),
    /// A file under `~/.config/podbox/` (profiles or legacy root).
    Profile(PathBuf),
    /// A project `.podbox.toml`, chosen by the locator or found through
    /// the project registry by runtime name.
    Project {
        /// Path of the `.podbox.toml`.
        path: PathBuf,
        /// Directory holding it — the project root.
        root: PathBuf,
    },
    /// The embedded default; no file backs this definition.
    Embedded,
}

impl ConfigOrigin {
    /// Whether this origin is a (gated) project file.
    pub fn is_project(&self) -> bool {
        matches!(self, Self::Project { .. })
    }

    /// The located project file, when this origin is one.
    pub fn project_file(&self) -> Option<ProjectFile> {
        match self {
            Self::Project { path, root } => Some(ProjectFile {
                path: path.clone(),
                root: root.clone(),
            }),
            _ => None,
        }
    }

    /// The definition file's path, when one backs this origin.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Explicit(path) | Self::Profile(path) => Some(path),
            Self::Project { path, .. } => Some(path),
            Self::Embedded => None,
        }
    }
}

/// Stamp the host-resolved origin facts onto a loaded definition.
pub fn stamp_origin(config: &mut Config, path: &Path, origin: &ConfigOrigin) {
    if let ConfigOrigin::Project { root, .. } = origin {
        config.project_origin = true;
        config.project_root = Some(root.clone());
    } else if is_project_file(path)
        && let Some(root) = path.parent()
    {
        // `--config <repo>/.podbox.toml`: trusted by definition, but an
        // explicit same-path mount still needs its root.
        config.project_root = Some(root.to_path_buf());
    }
}

/// Canonical form of a project path for trust/registry records: symlinks
/// resolved when the path exists, so the same project spelled through a
/// symlink compares equal to its real path.
pub fn canonical_project_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

/// Sibling `.podbox.local.toml` sitting next to a project definition.
pub fn local_override_path(project_path: &Path) -> PathBuf {
    project_path.with_file_name(".podbox.local.toml")
}

/// `<dir>-<6hex(sha256(canonical_root))>`: the runtime name derived for a
/// project file that does not set `container.name`, so two repositories
/// whose directories share a name still get distinct boxes.
pub fn derived_project_name(root: &Path) -> String {
    let canonical = canonical_project_path(root);
    let digest = sha256_hex(canonical.to_string_lossy().as_bytes());
    let suffix = &digest[..6];
    let raw_dir = canonical
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let mut dir: String = raw_dir
        .chars()
        .map(|ch| {
            if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_' {
                ch
            } else if ch.is_ascii_uppercase() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    dir = dir
        .trim_matches('-')
        .trim_matches('_')
        .trim_matches('-')
        .to_string();
    if dir.is_empty()
        || !dir
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        dir = format!("project-{dir}");
    }
    // One '-' plus the 6-hex suffix must fit the 63-byte name rule.
    let max_dir = 63usize - (1 + suffix.len());
    if dir.len() > max_dir {
        dir.truncate(max_dir);
        while dir.ends_with('-') || dir.ends_with('_') {
            dir.pop();
        }
    }
    let candidate = format!("{dir}-{suffix}");
    // The builder above should always validate; keep a guaranteed-valid
    // fallback rather than panicking in name derivation.
    if super::validate_container_name("container", &candidate).is_ok() {
        candidate
    } else {
        format!("project-{suffix}")
    }
}

/// Host prefixes a same-path project mount may never shadow inside the
/// container: the mount would cover the image's own system directories.
const DENIED_SAME_PATH_PREFIXES: &[&str] = &[
    "/usr", "/etc", "/proc", "/sys", "/dev", "/run", "/var", "/boot", "/bin", "/sbin", "/lib",
    "/lib64",
];

/// The denied prefix `root` equals or sits under, if any. The home
/// directory itself is denied too (`"~"`): bind-mounting all of `$HOME`
/// at the same path would expose far more than the project.
pub fn same_path_denied_prefix(root: &Path) -> Option<&'static str> {
    if root == Path::new("/") {
        return Some("/");
    }
    for prefix in DENIED_SAME_PATH_PREFIXES {
        let prefix_path = Path::new(prefix);
        if root == prefix_path || root.starts_with(prefix_path) {
            return Some(prefix);
        }
    }
    if let Some(home) = dirs::home_dir()
        && root == home
    {
        return Some("~");
    }
    None
}

/// Reject a same-path project mount whose root collides with a denied
/// prefix (see [`same_path_denied_prefix`]).
pub fn check_same_path_allowed(root: &Path) -> Result<()> {
    if let Some(prefix) = same_path_denied_prefix(root) {
        return Err(crate::error::PodboxError::ConfigValidationFailed {
            details: format!(
                "project root '{}' cannot be bind-mounted at the same path inside the container: \
                 denied prefix '{prefix}' (mounting there would shadow system directories). \
                 Set [project] mount = \"workspace\" or \"none\", or move the project.",
                root.display()
            ),
        }
        .into());
    }
    Ok(())
}

/// Resolve a project file's `extends` chain, merge a sibling
/// `.podbox.local.toml` on top, and inject derived names when omitted —
/// after the merge, so an inherited name still counts as present.
fn merged_project_value(path: &Path) -> Result<toml::Value> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read definition file '{}'", path.display()))?;
    let mut merged = super::extends::resolve_extends_chain(path, &content)?;
    let local_path = local_override_path(path);
    if local_path.is_file() {
        let local_content = std::fs::read_to_string(&local_path)
            .with_context(|| format!("failed to read local override '{}'", local_path.display()))?;
        let local_value: toml::Value = toml::from_str(&local_content).with_context(|| {
            format!("failed to parse local override '{}'", local_path.display())
        })?;
        super::merge::merge_toml_values(&mut merged, local_value);
    }
    inject_derived_names(&mut merged, path);
    Ok(merged)
}

/// Load a project definition: `extends` resolved, `.podbox.local.toml`
/// merged on top when a sibling exists, and a derived `container.name`
/// (and `image.name`) injected when the file omits them — after the
/// merge, so an inherited name still counts as present.
pub fn load_project_file(path: &Path) -> Result<Config> {
    let merged = merged_project_value(path)?;
    let text = toml::to_string(&merged).context("failed to serialize merged project definition")?;
    Config::parse(&text)
}

/// [`load_project_file`] with strict validation demoted to printed
/// warnings, for cleanup commands that must still work on legacy files.
pub fn load_project_file_lenient(path: &Path) -> Result<Config> {
    let merged = merged_project_value(path)?;
    Config::lenient_from_merged(merged)
}

/// Load any definition file, using the project loader for `.podbox.toml`
/// and the plain loader for everything else.
pub fn load_definition(path: &Path) -> Result<Config> {
    if is_project_file(path) {
        load_project_file(path)
    } else {
        Config::load(path)
    }
}

/// [`load_definition`] with lenient validation for cleanup commands.
pub fn load_definition_lenient(path: &Path) -> Result<Config> {
    if is_project_file(path) {
        load_project_file_lenient(path)
    } else {
        Config::load_lenient(path)
    }
}

/// Fill missing `container.name` / `image.name` with the derived project
/// name (see [`derived_project_name`]).
fn inject_derived_names(value: &mut toml::Value, path: &Path) {
    let Some(root) = path.parent() else {
        return;
    };
    let derived = derived_project_name(root);
    let Some(table) = value.as_table_mut() else {
        return;
    };
    for section in ["container", "image"] {
        let entry = table
            .entry(section.to_string())
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
        let Some(section_table) = entry.as_table_mut() else {
            continue;
        };
        let missing = section_table
            .get("name")
            .and_then(toml::Value::as_str)
            .is_none_or(|name| name.is_empty());
        if missing {
            section_table.insert("name".to_string(), toml::Value::String(derived.clone()));
        }
    }
}

/// The `.podbox.toml` for a user-supplied trust path: a file names itself
/// (must be a `.podbox.toml`); a directory is searched with the locator.
pub fn project_file_for_path(path: &Path) -> Option<ProjectFile> {
    if path.is_file() {
        if path.file_name().is_some_and(|name| name == ".podbox.toml") {
            let root = path.parent()?.to_path_buf();
            return Some(ProjectFile {
                path: path.to_path_buf(),
                root,
            });
        }
        return None;
    }
    if path.is_dir() {
        return ProjectLocator::find(path);
    }
    None
}

/// `$XDG_STATE_HOME` via `dirs::state_dir()` (honouring the env ladder),
/// falling back to `$HOME/.local/state`.
fn state_base_dir() -> PathBuf {
    if let Some(dir) = dirs::state_dir() {
        return dir;
    }
    if let Some(home) = dirs::home_dir() {
        return home.join(".local").join("state");
    }
    PathBuf::from(".local").join("state")
}

/// One trusted risk surface: the canonical project file path, the hash of
/// the surface that was approved, and when the approval happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustEntry {
    pub canonical_path: String,
    pub surface_hash: String,
    pub trusted_at: String,
}

/// The direnv-style trust store (`$XDG_STATE_HOME/podbox/trust.json`,
/// mode `0600`, written atomically).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrustStore {
    #[serde(default)]
    pub entries: Vec<TrustEntry>,
}

/// RFC3339 timestamp for a trust entry. The history module (which owns
/// the formatter) is cli-gated; the trust store is never written from the
/// wasm Studio build, so there the timestamp is simply empty.
fn trust_timestamp() -> String {
    #[cfg(feature = "cli")]
    {
        crate::history::now_rfc3339()
    }
    #[cfg(not(feature = "cli"))]
    {
        String::new()
    }
}

impl TrustStore {
    /// Load the store at `path`; a missing file is an empty store.
    pub fn load_at(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) if text.trim().is_empty() => Ok(Self::default()),
            Ok(text) => {
                let store: Self = serde_json::from_str(&text)
                    .with_context(|| format!("failed to parse trust store '{}'", path.display()))?;
                Ok(store)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => {
                Err(err).with_context(|| format!("failed to read trust store '{}'", path.display()))
            }
        }
    }

    /// Load the default store ([`trust_store_path`]).
    pub fn load() -> Result<Self> {
        Self::load_at(&trust_store_path())
    }

    /// Save atomically; the file ends up mode `0600` on unix.
    pub fn save_at(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed to create trust store dir '{}'", parent.display())
            })?;
        }
        #[cfg(unix)]
        if !path.exists() {
            // Pre-create at the final mode so the 0600 guarantee never
            // depends on the umask; `write_atomic` preserves it.
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path)
                .with_context(|| format!("failed to create '{}'", path.display()))?;
            file.write_all(b"")?;
        }
        let mut sorted = self.clone();
        sorted
            .entries
            .sort_by(|a, b| a.canonical_path.cmp(&b.canonical_path));
        let text =
            serde_json::to_string_pretty(&sorted).context("failed to serialize trust store")?;
        crate::fsutil::write_atomic(path, format!("{text}\n").as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            drop(std::fs::set_permissions(
                path,
                std::fs::Permissions::from_mode(0o600),
            )); // best effort: permission hardening; real failures surface at use time
        }
        Ok(())
    }

    /// Save the default store ([`trust_store_path`]).
    pub fn save(&self) -> Result<()> {
        self.save_at(&trust_store_path())
    }

    /// Whether `canonical_path` is trusted for exactly this surface hash.
    pub fn is_trusted(&self, canonical_path: &str, surface_hash: &str) -> bool {
        self.entries.iter().any(|entry| {
            entry.canonical_path == canonical_path && entry.surface_hash == surface_hash
        })
    }

    /// Record (or refresh) trust for one canonical path + surface hash.
    pub fn record(&mut self, canonical_path: &str, surface_hash: &str) {
        let entry = TrustEntry {
            canonical_path: canonical_path.to_string(),
            surface_hash: surface_hash.to_string(),
            trusted_at: trust_timestamp(),
        };
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|existing| existing.canonical_path == canonical_path)
        {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        self.entries
            .sort_by(|a, b| a.canonical_path.cmp(&b.canonical_path));
    }

    /// Drop the entry for `canonical_path`; true when one was removed.
    pub fn revoke(&mut self, canonical_path: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.canonical_path != canonical_path);
        self.entries.len() != before
    }
}

/// `$XDG_STATE_HOME/podbox/trust.json`.
pub fn trust_store_path() -> PathBuf {
    state_base_dir().join("podbox").join("trust.json")
}

/// One project-box registry record: where the box's definition lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRegistryEntry {
    pub root: String,
    pub file: String,
}

/// `$XDG_STATE_HOME/podbox/projects/` — one `<runtime-name>.json` per
/// project box created or brought up.
pub fn projects_dir_path() -> PathBuf {
    state_base_dir().join("podbox").join("projects")
}

/// Registry file for one runtime name.
pub fn project_registry_path(runtime_name: &str) -> PathBuf {
    projects_dir_path().join(format!("{runtime_name}.json"))
}

/// Record (atomically) that `runtime_name` is defined by the project file
/// at `file` in project root `root`.
pub fn record_project(runtime_name: &str, root: &Path, file: &Path) -> Result<()> {
    super::validate_container_name("container", runtime_name)?;
    let path = project_registry_path(runtime_name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create projects registry dir '{}'",
                parent.display()
            )
        })?;
    }
    let entry = ProjectRegistryEntry {
        root: canonical_project_path(root).to_string_lossy().into_owned(),
        file: canonical_project_path(file).to_string_lossy().into_owned(),
    };
    let text = serde_json::to_string_pretty(&entry)
        .context("failed to serialize project registry entry")?;
    crate::fsutil::write_atomic(&path, format!("{text}\n").as_bytes())
}

/// Remove the registry entry for `runtime_name`; true when one existed.
pub fn remove_project(runtime_name: &str) -> Result<bool> {
    let path = project_registry_path(runtime_name);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => {
            Err(err).with_context(|| format!("failed to remove registry file '{}'", path.display()))
        }
    }
}

/// The registry record for `runtime_name`, when one exists and parses.
pub fn project_registry_entry(runtime_name: &str) -> Option<ProjectRegistryEntry> {
    let text = std::fs::read_to_string(project_registry_path(runtime_name)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Every registry record as `(runtime name, entry)`, sorted by name.
pub fn project_registry_entries() -> Vec<(String, ProjectRegistryEntry)> {
    let dir = projects_dir_path();
    let Ok(read_dir) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, ProjectRegistryEntry)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
        else {
            continue;
        };
        if let Some(record) = project_registry_entry(&stem) {
            out.push((stem, record));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// SHA-256 hex digest helper shared by the risk surface and name hashing.
fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The canonical risk-surface serialization of a resolved project config.
///
/// One `key=value` line per risk-bearing value, in a fixed order with
/// sorted collections wherever order is not semantic, so the string (and
/// therefore [`risk_surface_hash`]) is a pure function of the resolved
/// values: cosmetic edits and comment-only changes hash identically,
/// while any change to a value that can reach the host changes the hash.
pub fn risk_surface(config: &Config, project_root: &Path) -> Result<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut push = |line: String| lines.push(line);

    push(format!("image.base={}", config.image.base));
    push(format!(
        "image.image={}",
        config.image.image_ref.as_deref().unwrap_or("-")
    ));
    push(format!(
        "project.mount={}",
        config.project.effective_mount(true)
    ));
    for (index, command) in config.image.run.commands.iter().enumerate() {
        push(format!("image.run.commands[{index}]={command}"));
    }
    for (index, step) in config.provision.iter().enumerate() {
        push(format!("provision[{index}].name={}", step.name));
        push(format!("provision[{index}].run={}", step.run));
        push(format!(
            "provision[{index}].verify={}",
            step.verify.as_deref().unwrap_or("-")
        ));
        push(format!("provision[{index}].root={}", step.root));
    }
    if let Some(dotfiles) = &config.dotfiles {
        push(format!("dotfiles.source={}", dotfiles.source));
        push(format!("dotfiles.target={}", dotfiles.target));
        push(format!(
            "dotfiles.install={}",
            dotfiles.install.as_deref().unwrap_or("-")
        ));
        push(format!(
            "dotfiles.clone_on={}",
            match dotfiles.clone_on {
                super::types::DotfilesCloneOn::Host => "host",
                super::types::DotfilesCloneOn::Container => "container",
            }
        ));
    }
    let mut mounts = config.container.mounts.extra.clone();
    mounts.sort();
    for mount in &mounts {
        push(format!("container.mounts.extra={mount}"));
    }
    let mut forwarded_env = config.container.env.forward.clone();
    forwarded_env.sort();
    for var in &forwarded_env {
        push(format!("container.env.forward={var}"));
    }

    // Security posture: capabilities, isolation relaxations, and secrets.
    // Secret sources can read host files/env or run a host command, so each
    // entry's full definition is part of the surface.
    let security = &config.security;
    push(format!(
        "security.cap_preset={}",
        cap_preset_token(security.cap_preset)
    ));
    let mut cap_add = security.cap_add.clone();
    cap_add.sort();
    for cap in &cap_add {
        push(format!("security.cap_add={cap}"));
    }
    push(format!(
        "security.no_new_privileges={}",
        security.no_new_privileges
    ));
    push(format!(
        "security.security_label_disable={}",
        security.security_label_disable
    ));
    push(format!(
        "security.read_only_rootfs={}",
        security.read_only_rootfs
    ));
    push(format!(
        "security.userns={}",
        security.userns.map_or("-", |mode| mode.as_str())
    ));
    push(format!(
        "security.seccomp={}",
        security.seccomp.as_deref().unwrap_or("-")
    ));
    push(format!(
        "security.apparmor={}",
        security.apparmor.as_deref().unwrap_or("-")
    ));
    let mut secrets: Vec<String> = security.secrets.iter().map(secret_surface_token).collect();
    secrets.sort();
    for secret in &secrets {
        push(format!("security.secrets={secret}"));
    }

    // Desktop boundaries: D-Bus rules and the Wayland firewall.
    push(format!(
        "dbus.preset={}",
        dbus_preset_token(config.dbus.preset)
    ));
    let mut dbus_talk = config.dbus.talk.clone();
    dbus_talk.sort();
    for svc in &dbus_talk {
        push(format!("dbus.talk={svc}"));
    }
    let mut dbus_own = config.dbus.own.clone();
    dbus_own.sort();
    for name in &dbus_own {
        push(format!("dbus.own={name}"));
    }
    push(format!("wayland.firewall={}", config.wayland.firewall));
    let mut blocked_interfaces = config.wayland.blocked_interfaces.clone();
    blocked_interfaces.sort();
    for iface in &blocked_interfaces {
        push(format!("wayland.blocked_interfaces={iface}"));
    }

    // Storage: host caches grant real host directories; shared caches are
    // volumes, but their toggles are hashed too so enabling one is a
    // visible trust change rather than a silent one.
    let host = &config.storage.host_caches;
    push(format!(
        "storage.host_caches.enabled={}",
        enabled_cache_names(&host.builtins)
    ));
    let mut host_custom: Vec<_> = host.custom.iter().collect();
    host_custom.sort_by(|a, b| a.name.cmp(&b.name));
    for custom in host_custom {
        push(format!(
            "storage.host_caches.custom.{}={}->{}",
            custom.name, custom.host_path, custom.container_path
        ));
    }
    let shared = &config.storage.shared_caches;
    push(format!(
        "storage.shared_caches.enabled={}",
        enabled_cache_names(&shared.builtins)
    ));
    let mut shared_custom: Vec<_> = shared.custom.iter().collect();
    shared_custom.sort_by(|a, b| a.name.cmp(&b.name));
    for custom in shared_custom {
        push(format!(
            "storage.shared_caches.custom.{}={}",
            custom.name, custom.container_path
        ));
    }

    push(format!("network.mode={}", config.network.effective_mode()));
    push(format!("network.offline={}", config.network.offline));
    let mut ports = config.network.ports.clone();
    ports.sort();
    for port in &ports {
        push(format!("network.ports={port}"));
    }

    let integration = &config.integration;
    push(format!(
        "integration.git_identity={}",
        integration.git_identity
    ));
    push(format!("integration.wayland={}", integration.wayland));
    push(format!("integration.x11={}", integration.x11));
    push(format!("integration.audio={}", integration.audio));
    push(format!("integration.gpu={}", gpu_token(integration.gpu)));
    push(format!("integration.dbus={}", integration.dbus));
    push(format!("integration.notify={}", integration.notify));
    push(format!(
        "integration.clipboard={}",
        integration.clipboard.as_str()
    ));
    push(format!(
        "integration.xdg_open.enabled={}",
        integration.xdg_open.enabled
    ));
    let mut schemes = integration.xdg_open.allowed_schemes.clone();
    schemes.sort();
    push(format!(
        "integration.xdg_open.allowed_schemes={}",
        schemes.join(",")
    ));
    push(format!("integration.ssh_agent={}", integration.ssh_agent));
    push(format!("integration.gpg_agent={}", integration.gpg_agent));
    let mut export_apps = integration.export.apps.clone();
    export_apps.sort();
    for app in &export_apps {
        push(format!("integration.export.apps={app}"));
    }
    let mut export_bins = integration.export.bins.clone();
    export_bins.sort();
    for bin in &export_bins {
        push(format!("integration.export.bins={bin}"));
    }
    push(format!("integration.sync_fonts={}", integration.sync_fonts));
    push(format!("integration.sync_icons={}", integration.sync_icons));
    push(format!(
        "integration.sync_themes={}",
        integration.sync_themes
    ));
    let hardware = &integration.hardware;
    push(format!("integration.hardware.kvm={}", hardware.kvm));
    push(format!(
        "integration.hardware.joystick={}",
        hardware.joystick
    ));
    push(format!("integration.hardware.webcam={}", hardware.webcam));
    push(format!("integration.hardware.yubikey={}", hardware.yubikey));
    push(format!("integration.hardware.serial={}", hardware.serial));
    push(format!("integration.hardware.usb={}", hardware.usb));
    for (name, value) in [
        ("documents", &integration.xdg_dirs.documents),
        ("downloads", &integration.xdg_dirs.downloads),
        ("pictures", &integration.xdg_dirs.pictures),
        ("music", &integration.xdg_dirs.music),
        ("videos", &integration.xdg_dirs.videos),
        ("desktop", &integration.xdg_dirs.desktop),
        ("projects", &integration.xdg_dirs.projects),
    ] {
        push(format!(
            "integration.xdg_dirs.{name}={}",
            xdg_dir_token(value)
        ));
    }

    let host_exec = &integration.host_exec;
    push(format!(
        "integration.host_exec.enabled={}",
        host_exec.enabled
    ));
    push(format!(
        "integration.host_exec.cwd={}",
        host_exec_cwd_token(host_exec.cwd)
    ));
    push(format!(
        "integration.host_exec.approval={}",
        host_exec.approval.as_str()
    ));
    if let Some(allowlist) = &host_exec.allowlist {
        // BTreeMap iteration is alias-sorted by construction.
        for (alias, entry) in allowlist {
            let policy = entry.args_policy().map_or_else(String::new, |p| {
                format!(
                    "|allow={}|deny={}",
                    p.allow.join("\x1f"),
                    p.deny.join("\x1f")
                )
            });
            push(format!(
                "integration.host_exec.allowlist.{alias}={}|filter={}|shim={}|refuse_home={}|timeout={}{policy}",
                entry.path(),
                entry.filter_enabled(),
                entry.shim_enabled(),
                entry.refuse_home_enabled(),
                entry
                    .timeout_secs()
                    .map_or_else(|| "-".to_string(), |secs| secs.to_string())
            ));
        }
    }

    lines.extend(extends_surface_lines(project_root));
    Ok(lines.join("\n"))
}

/// SHA-256 hex of the canonical risk-surface string.
pub fn risk_surface_hash(config: &Config, project_root: &Path) -> Result<String> {
    Ok(sha256_hex(risk_surface(config, project_root)?.as_bytes()))
}

/// The `extends` portion of the risk surface: the token list plus a
/// content hash per extended file, followed by the `.podbox.local.toml`
/// override (its own hash and extends chain) when one is present.
fn extends_surface_lines(project_root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let project_file = project_root.join(".podbox.toml");
    if let Ok(content) = std::fs::read_to_string(&project_file) {
        collect_extends_lines(&content, project_root, &mut visited, &mut lines);
    }
    let local = local_override_path(&project_file);
    if local.is_file()
        && let Ok(content) = std::fs::read_to_string(&local)
    {
        lines.push(format!(
            "local_override={}:{}",
            canonical_project_path(&local).display(),
            sha256_hex(content.as_bytes())
        ));
        let local_dir = local
            .parent()
            .map_or_else(|| project_root.to_path_buf(), Path::to_path_buf);
        collect_extends_lines(&content, &local_dir, &mut visited, &mut lines);
    }
    lines
}

/// Follow one file's `extends` token, recording each target's hash and
/// recursing into path-like targets relative to their own directory.
fn collect_extends_lines(
    content: &str,
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    lines: &mut Vec<String>,
) {
    let Ok(value) = toml::from_str::<toml::Value>(content) else {
        return;
    };
    let Some(target) = value
        .get("extends")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|target| !target.is_empty())
    else {
        return;
    };
    if let Some(name) = target.strip_prefix("builtin:") {
        let name = name.trim().to_lowercase();
        match crate::profiles::find_builtin(&name) {
            Some(profile) => {
                lines.push(format!(
                    "extends=builtin:{name}:{}",
                    sha256_hex(profile.toml.as_bytes())
                ));
                collect_extends_lines(&profile.toml, dir, visited, lines);
            }
            None => lines.push(format!("extends=builtin:{name}:unresolved")),
        }
        return;
    }
    if let Some(name) = target.strip_prefix("system:") {
        let name = name.trim().to_lowercase();
        match crate::profiles::find_system(&name) {
            Some(profile) => {
                lines.push(format!(
                    "extends=system:{name}:{}",
                    sha256_hex(profile.toml.as_bytes())
                ));
                collect_extends_lines(&profile.toml, dir, visited, lines);
            }
            None => lines.push(format!("extends=system:{name}:unresolved")),
        }
        return;
    }
    if let Some(name) = target.strip_prefix("profile:") {
        let name = name.trim();
        match crate::profiles::find(name) {
            Some(profile) => {
                lines.push(format!(
                    "extends=profile:{name}:{}",
                    sha256_hex(profile.toml.as_bytes())
                ));
                collect_extends_lines(&profile.toml, dir, visited, lines);
            }
            None => lines.push(format!("extends=profile:{name}:unresolved")),
        }
        return;
    }
    let is_path_like = target.starts_with("./")
        || target.starts_with("../")
        || target.starts_with('/')
        || Path::new(target)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        || target.contains('/');
    let candidate = if is_path_like {
        if Path::new(target).is_absolute() {
            PathBuf::from(target)
        } else {
            dir.join(target)
        }
    } else {
        match super::find_config_path(target) {
            Some(path) => path,
            None => {
                lines.push(format!("extends={target}:unresolved"));
                return;
            }
        }
    };
    let canonical = canonical_project_path(&candidate);
    let Ok(parent_content) = std::fs::read_to_string(&candidate) else {
        lines.push(format!("extends={}:unreadable", canonical.display()));
        return;
    };
    lines.push(format!(
        "extends={}:{}",
        canonical.display(),
        sha256_hex(parent_content.as_bytes())
    ));
    if !visited.insert(canonical) {
        return;
    }
    let parent_dir = candidate
        .parent()
        .map_or_else(|| dir.to_path_buf(), Path::to_path_buf);
    collect_extends_lines(&parent_content, &parent_dir, visited, lines);
}

/// Enabled builtin cache names in engine declaration order (CSV).
fn enabled_cache_names(caches: &super::types::BuiltinCaches) -> String {
    caches
        .enabled_paths()
        .iter()
        .map(|path| path.cache)
        .collect::<Vec<_>>()
        .join(",")
}

/// The TOML token a `GpuMode` serializes to.
fn gpu_token(gpu: super::GpuMode) -> &'static str {
    match gpu {
        super::GpuMode::Auto => "auto",
        super::GpuMode::Enabled => "true",
        super::GpuMode::Disabled => "false",
        super::GpuMode::Nvidia => "nvidia",
    }
}

/// The TOML token a `CapPreset` serializes to.
fn cap_preset_token(preset: super::CapPreset) -> &'static str {
    match preset {
        super::CapPreset::None => "none",
        super::CapPreset::Default => "default",
        super::CapPreset::Monitoring => "monitoring",
        super::CapPreset::Admin => "admin",
    }
}

/// The TOML token a `DbusPreset` serializes to.
fn dbus_preset_token(preset: super::DbusPreset) -> &'static str {
    match preset {
        super::DbusPreset::Flatpak => "flatpak",
        super::DbusPreset::Gnome => "gnome",
        super::DbusPreset::Kde => "kde",
        super::DbusPreset::Portal => "portal",
        super::DbusPreset::None => "none",
    }
}

/// The TOML token a `SecretType` serializes to.
fn secret_type_token(secret_type: super::SecretType) -> &'static str {
    match secret_type {
        super::SecretType::Env => "env",
        super::SecretType::Mount => "mount",
    }
}

/// Canonical single-line token for one `[security.secrets]` entry: every
/// field that changes what touches the host or the container is included.
fn secret_surface_token(secret: &super::SecretEntry) -> String {
    match secret {
        super::SecretEntry::Simple(name) => format!("simple:{name}"),
        super::SecretEntry::Detailed {
            name,
            secret_type,
            target,
            mode,
            source,
            path,
            encrypted,
            env,
        } => format!(
            "detailed|name={name}|type={}|target={}|mode={}|source={}|path={}|encrypted={encrypted}|env={}",
            secret_type_token(*secret_type),
            target.as_deref().unwrap_or("-"),
            mode.as_deref().unwrap_or("-"),
            source.as_str(),
            path.as_deref().unwrap_or("-"),
            env.as_deref().unwrap_or("-"),
        ),
    }
}

/// The TOML token a `HostExecCwd` serializes to.
fn host_exec_cwd_token(cwd: super::types::HostExecCwd) -> &'static str {
    match cwd {
        super::types::HostExecCwd::Map => "map",
        super::types::HostExecCwd::Home => "home",
        super::types::HostExecCwd::Refuse => "refuse",
    }
}

/// Canonical token for one `xdg_dirs` entry.
fn xdg_dir_token(value: &super::XdgDirValue) -> String {
    match value {
        super::XdgDirValue::Simple(enabled) => {
            if *enabled {
                "ro".to_string()
            } else {
                "off".to_string()
            }
        }
        super::XdgDirValue::Detailed {
            enabled,
            read_write,
        } => {
            if !*enabled {
                "off".to_string()
            } else if *read_write {
                "rw".to_string()
            } else {
                "ro".to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectLocator;
    use std::fs;
    use std::path::PathBuf;

    fn write_file(dir: &std::path::Path, name: &str) {
        fs::write(dir.join(name), "").unwrap();
    }

    #[test]
    fn nested_walk_up_finds_the_root_file() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a/b/c");
        fs::create_dir_all(&nested).unwrap();
        write_file(root.path(), ".podbox.toml");

        let found = ProjectLocator::find_from(&nested, None)
            .expect("the root .podbox.toml must be found from a nested dir");
        assert_eq!(found.path, root.path().join(".podbox.toml"));
        assert_eq!(found.root, root.path());
    }

    #[test]
    fn the_nearest_definition_wins() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a");
        fs::create_dir_all(&nested).unwrap();
        write_file(root.path(), ".podbox.toml");
        write_file(&nested, ".podbox.toml");

        let found = ProjectLocator::find_from(&nested, None).unwrap();
        assert_eq!(found.root, nested);
    }

    #[test]
    fn the_walk_stops_at_home() {
        // A definition above $HOME must not be reached from inside it.
        let outer = tempfile::tempdir().unwrap();
        let home = outer.path().join("home");
        let nested = home.join("work/project");
        fs::create_dir_all(&nested).unwrap();
        write_file(outer.path(), ".podbox.toml");

        assert_eq!(ProjectLocator::find_from(&nested, Some(&home)), None);

        // …but a definition in $HOME itself is still checked before stopping.
        write_file(&home, ".podbox.toml");
        let found = ProjectLocator::find_from(&nested, Some(&home)).unwrap();
        assert_eq!(found.root, home);
    }

    #[test]
    fn the_walk_stops_at_a_git_root() {
        let outer = tempfile::tempdir().unwrap();
        let repo = outer.path().join("repo");
        let nested = repo.join("src/deep");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir(repo.join(".git")).unwrap();
        write_file(outer.path(), ".podbox.toml");

        assert_eq!(ProjectLocator::find_from(&nested, None), None);

        // The repo root itself is checked before the stop.
        write_file(&repo, ".podbox.toml");
        let found = ProjectLocator::find_from(&nested, None).unwrap();
        assert_eq!(found.root, repo);
    }

    #[test]
    fn a_git_file_also_stops_the_walk() {
        // Worktrees and submodules carry `.git` as a file, not a directory.
        let outer = tempfile::tempdir().unwrap();
        let repo = outer.path().join("repo");
        let nested = repo.join("src");
        fs::create_dir_all(&nested).unwrap();
        write_file(&repo, ".git");
        write_file(outer.path(), ".podbox.toml");

        assert_eq!(ProjectLocator::find_from(&nested, None), None);
    }

    #[test]
    fn no_definition_anywhere_is_none() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("a/b");
        fs::create_dir_all(&nested).unwrap();
        // Home is the tempdir root, so the walk stops there instead of
        // wandering into whatever definitions the test host may carry.
        assert_eq!(ProjectLocator::find_from(&nested, Some(root.path())), None);
    }

    #[test]
    fn the_starting_directory_itself_is_checked() {
        let root = tempfile::tempdir().unwrap();
        write_file(root.path(), ".podbox.toml");
        let found = ProjectLocator::find_from(root.path(), None).unwrap();
        assert_eq!(found.root, PathBuf::from(root.path()));
    }

    fn minimal_config(tail: &str) -> crate::config::Config {
        crate::config::Config::parse(
            &(String::from(
                "[image]\nbase = \"fedora:44\"\nname = \"env\"\n\
                 [container]\nname = \"env\"\nhome = \"~/env\"\n",
            ) + tail),
        )
        .unwrap()
    }

    #[test]
    fn risk_surface_is_deterministic_and_mount_order_insensitive() {
        use super::{risk_surface, risk_surface_hash};
        let root = tempfile::tempdir().unwrap();
        let cfg = minimal_config(
            "[container.mounts]\nextra = [\"/b:/b:ro\", \"/a:/a:ro\"]\n\
             [integration]\nwayland = true\n",
        );
        let first = risk_surface(&cfg, root.path()).unwrap();
        let second = risk_surface(&cfg, root.path()).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            risk_surface_hash(&cfg, root.path()).unwrap(),
            risk_surface_hash(&cfg, root.path()).unwrap()
        );
        // Reordered mounts are the same surface.
        let reordered = minimal_config(
            "[container.mounts]\nextra = [\"/a:/a:ro\", \"/b:/b:ro\"]\n\
             [integration]\nwayland = true\n",
        );
        assert_eq!(
            risk_surface(&reordered, root.path()).unwrap(),
            first,
            "mount order must not change the surface"
        );
    }

    #[test]
    fn risk_surface_changes_with_provision_and_clears_with_cosmetics() {
        use super::risk_surface_hash;
        let root = tempfile::tempdir().unwrap();
        let base = minimal_config("");
        let provisioned = minimal_config("[[provision]]\nname = \"x\"\nrun = \"./setup.sh\"\n");
        assert_ne!(
            risk_surface_hash(&base, root.path()).unwrap(),
            risk_surface_hash(&provisioned, root.path()).unwrap(),
            "a provision step is host-reachable behaviour and must re-prompt"
        );
        // A memory bump is not part of the surface: no re-prompt.
        let mut bigger = minimal_config("");
        bigger.container.memory = Some("8G".to_string());
        assert_eq!(
            risk_surface_hash(&base, root.path()).unwrap(),
            risk_surface_hash(&bigger, root.path()).unwrap()
        );
    }

    #[test]
    fn risk_surface_tracks_security_desktop_forwarding_and_export_fields() {
        use super::risk_surface_hash;
        let root = tempfile::tempdir().unwrap();
        let base = minimal_config("");
        let base_hash = risk_surface_hash(&base, root.path()).unwrap();
        let variants: [(&str, &str); 13] = [
            ("security secret", "[security]\nsecrets = [\"api-token\"]\n"),
            (
                "security cmd secret",
                "[[security.secrets]]\nname = \"tok\"\nsource = \"cmd\"\npath = \"printf hi\"\n",
            ),
            (
                "security cap_preset",
                "[security]\ncap_preset = \"admin\"\n",
            ),
            (
                "security cap_add",
                "[security]\ncap_add = [\"SYS_ADMIN\"]\n",
            ),
            (
                "security no_new_privileges",
                "[security]\nno_new_privileges = false\n",
            ),
            (
                "security security_label_disable",
                "[security]\nsecurity_label_disable = false\n",
            ),
            (
                "security read_only_rootfs",
                "[security]\nread_only_rootfs = true\n",
            ),
            ("security userns", "[security]\nuserns = \"keep-id\"\n"),
            ("security seccomp", "[security]\nseccomp = \"strict\"\n"),
            ("security apparmor", "[security]\napparmor = \"podbox\"\n"),
            (
                "container env forward",
                "[container.env]\nforward = [\"AWS_SECRET_ACCESS_KEY\"]\n",
            ),
            (
                "integration export apps",
                "[integration.export]\napps = [\"firefox.desktop\"]\n",
            ),
            (
                "integration export bins",
                "[integration.export]\nbins = [\"git\"]\n",
            ),
        ];
        for (label, tail) in variants {
            let hash = risk_surface_hash(&minimal_config(tail), root.path()).unwrap();
            assert_ne!(base_hash, hash, "{label} must change the surface");
        }

        // D-Bus rules require the bus switch; compare against a bus-enabled base.
        let bus_base = minimal_config("[integration]\ndbus = true\n");
        let bus_hash = risk_surface_hash(&bus_base, root.path()).unwrap();
        for (label, tail) in [
            ("dbus preset", "[dbus]\npreset = \"gnome\"\n"),
            ("dbus talk", "[dbus]\ntalk = [\"org.gnome.Shell\"]\n"),
            ("dbus own", "[dbus]\nown = [\"org.example.App\"]\n"),
        ] {
            let hash = risk_surface_hash(
                &minimal_config(&format!("[integration]\ndbus = true\n{tail}")),
                root.path(),
            )
            .unwrap();
            assert_ne!(bus_hash, hash, "{label} must change the surface");
        }

        // Wayland firewall and blocklist are both part of the surface.
        for (label, tail) in [
            ("wayland firewall", "[wayland]\nfirewall = false\n"),
            (
                "wayland blocked_interfaces",
                "[wayland]\nblocked_interfaces = [\"wlr-screencopy-unstable-v1\"]\n",
            ),
        ] {
            let hash = risk_surface_hash(&minimal_config(tail), root.path()).unwrap();
            assert_ne!(base_hash, hash, "{label} must change the surface");
        }
    }

    #[test]
    fn risk_surface_orders_sorted_collections_by_content() {
        use super::risk_surface_hash;
        let root = tempfile::tempdir().unwrap();
        let a = minimal_config(
            "[security]\ncap_add = [\"SYS_ADMIN\", \"NET_ADMIN\"]\n\
             [integration]\ndbus = true\n\
             [dbus]\ntalk = [\"a.Service\", \"b.Service\"]\n",
        );
        let b = minimal_config(
            "[security]\ncap_add = [\"NET_ADMIN\", \"SYS_ADMIN\"]\n\
             [integration]\ndbus = true\n\
             [dbus]\ntalk = [\"b.Service\", \"a.Service\"]\n",
        );
        assert_eq!(
            risk_surface_hash(&a, root.path()).unwrap(),
            risk_surface_hash(&b, root.path()).unwrap(),
            "order-insensitive collections must hash identically"
        );
    }

    #[test]
    fn risk_surface_hashes_extended_files() {
        use super::{load_project_file, risk_surface_hash};
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("base.toml"),
            "[image]\nbase = \"fedora:44\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n",
        )
        .unwrap();
        fs::write(
            root.path().join(".podbox.toml"),
            "extends = \"./base.toml\"\n",
        )
        .unwrap();
        let project = root.path().join(".podbox.toml");
        let before = risk_surface_hash(&load_project_file(&project).unwrap(), root.path()).unwrap();
        // Editing only the parent's base image changes BOTH the resolved
        // value and the content hash; either alone must move the surface.
        fs::write(
            root.path().join("base.toml"),
            "[image]\nbase = \"fedora:45\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n",
        )
        .unwrap();
        let after = risk_surface_hash(&load_project_file(&project).unwrap(), root.path()).unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn derived_names_are_valid_stable_and_distinct() {
        use super::derived_project_name;
        let a = std::path::Path::new("/home/user/work/myrepo");
        let b = std::path::Path::new("/home/user/other/myrepo");
        let name_a = derived_project_name(a);
        assert_eq!(name_a, derived_project_name(a), "derivation is stable");
        assert_ne!(
            name_a,
            derived_project_name(b),
            "same dir name, different root"
        );
        assert!(name_a.starts_with("myrepo-"), "{name_a}");
        assert_eq!(name_a.len(), "myrepo-".len() + 6);
        assert!(crate::config::validate_container_name("container", &name_a).is_ok());
        // A very long directory name still fits the 63-byte rule.
        let long = format!("/tmp/{}", "x".repeat(90));
        let long_name = derived_project_name(std::path::Path::new(&long));
        assert!(long_name.len() <= 63, "{long_name}");
        assert!(crate::config::validate_container_name("container", &long_name).is_ok());
    }

    #[test]
    fn load_project_file_derives_a_missing_name_and_merges_local() {
        use super::load_project_file;
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("boxed-home");
        fs::write(
            root.path().join(".podbox.toml"),
            format!(
                "[image]\nbase = \"fedora:44\"\n\
                 [container]\nhome = \"{}\"\nmemory = \"2G\"\n",
                home.display()
            ),
        )
        .unwrap();
        fs::write(
            root.path().join(".podbox.local.toml"),
            "[container]\nmemory = \"6G\"\n",
        )
        .unwrap();
        let cfg = load_project_file(&root.path().join(".podbox.toml")).unwrap();
        assert_eq!(cfg.container.name, super::derived_project_name(root.path()));
        assert_eq!(
            cfg.container.memory.as_deref(),
            Some("6G"),
            "local override wins"
        );
    }

    #[test]
    fn same_path_deny_list_covers_system_prefixes_only() {
        use super::same_path_denied_prefix;
        assert_eq!(
            same_path_denied_prefix(std::path::Path::new("/")),
            Some("/")
        );
        assert_eq!(
            same_path_denied_prefix(std::path::Path::new("/usr")),
            Some("/usr")
        );
        assert_eq!(
            same_path_denied_prefix(std::path::Path::new("/etc/podbox")),
            Some("/etc")
        );
        // Component-wise matching: /usr2 is not /usr.
        assert_eq!(
            same_path_denied_prefix(std::path::Path::new("/usr2/work")),
            None
        );
        assert_eq!(
            same_path_denied_prefix(std::path::Path::new("/home/user/work/repo")),
            None
        );
    }

    #[test]
    fn trust_store_round_trips_and_revokes() {
        use super::TrustStore;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trust.json");
        let mut store = TrustStore::load_at(&path).unwrap();
        assert!(store.entries.is_empty(), "missing file loads empty");
        assert!(!store.is_trusted("/work/app/.podbox.toml", "abc"));
        store.record("/work/app/.podbox.toml", "abc");
        assert!(store.is_trusted("/work/app/.podbox.toml", "abc"));
        assert!(!store.is_trusted("/work/app/.podbox.toml", "changed"));
        store.save_at(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "trust store must be private");
        }
        let reloaded = TrustStore::load_at(&path).unwrap();
        assert!(reloaded.is_trusted("/work/app/.podbox.toml", "abc"));
        let mut reloaded = reloaded;
        assert!(reloaded.revoke("/work/app/.podbox.toml"));
        assert!(!reloaded.revoke("/work/app/.podbox.toml"));
    }
}
