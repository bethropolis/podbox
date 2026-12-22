//! Orphaned project registry and snapshot checks.

use super::super::Check;

/// Project-registry entries whose recorded root or definition file is
/// gone (spec 13): the project moved or was deleted, so the runtime
/// name it owns now resolves nowhere. Emits nothing when every entry
/// is intact, like `check_orphaned_snapshots`.
pub(crate) fn check_orphaned_projects() -> Vec<Check> {
    let mut out = Vec::new();
    for (name, entry) in crate::config::project::project_registry_entries() {
        let orphaned = !std::path::Path::new(&entry.file).is_file()
            || !std::path::Path::new(&entry.root).is_dir();
        if orphaned {
            out.push(Check::new(
                "project registry",
                "warn",
                format!(
                    "orphaned project definition {} (move it back or `podbox rm {name}`)",
                    entry.root
                ),
            ));
        }
    }
    out
}

pub(crate) fn check_orphaned_snapshots() -> Vec<Check> {
    let mut out = Vec::new();
    // ── Orphaned snapshot images ──
    let snapshot_filter = format!("reference={}*:snapshot-*", crate::config::IMAGE_REPO_PREFIX);
    if let Ok(output) = crate::process::run_piped(
        "podman",
        &crate::process::args(&[
            "images",
            "--filter",
            &snapshot_filter,
            "--format",
            "{{.Repository}}:{{.Tag}}",
        ]),
    ) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines().filter(|l| !l.is_empty()) {
            if let Some((repo, full_tag)) = line.rsplit_once(':') {
                if let Some(box_name) = repo.strip_prefix(crate::config::IMAGE_REPO_PREFIX) {
                    if let Some(tag) = full_tag.strip_prefix("snapshot-") {
                        let meta_path = crate::config::config_dir()
                            .join("snapshots")
                            .join(box_name)
                            .join(format!("{tag}.toml"));
                        if !meta_path.exists() {
                            out.push(Check::new(
                                "orphaned snapshot",
                                "warn",
                                format!("{line} (no metadata)"),
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}
