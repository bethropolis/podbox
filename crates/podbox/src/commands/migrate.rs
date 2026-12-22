use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config;

use crate::ui;

/// Root-level `*.toml` configs in the config dir that have no counterpart
/// in `profiles/` yet. This scan lives here (rather than in config
/// discovery) because discovery no longer knows about the legacy root
/// layout — `migrate` is the one-shot path off it.
fn root_configs(root: &Path, profiles: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return vec![];
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().is_some_and(|ext| ext == "toml")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && !profiles.join(format!("{stem}.toml")).is_file()
        {
            out.push(path);
        }
    }
    out.sort();
    out
}

#[derive(Clone, Copy)]
pub struct MigrateOpts {
    pub dry_run: bool,
    pub force: bool,
}

pub fn run_migrate(opts: MigrateOpts) -> Result<()> {
    let root = config::config_dir();
    let target_dir = config::profiles_dir();

    let legacy_files = root_configs(&root, &target_dir);

    if legacy_files.is_empty() {
        ui::ok("No legacy configs found. All configs are in ~/.config/podbox/profiles/.");
        return Ok(());
    }

    ui::step(&format!(
        "Found {} legacy config(s) in {}",
        legacy_files.len(),
        root.display()
    ));

    if !opts.dry_run {
        std::fs::create_dir_all(&target_dir)
            .with_context(|| format!("failed to create directory {}", target_dir.display()))?;
    }

    let mut migrated_count = 0;

    for src in legacy_files {
        let file_name = src.file_name().ok_or_else(|| {
            anyhow::anyhow!("legacy config path {} has no file name", src.display())
        })?;
        let dst = target_dir.join(file_name);
        let name_str = src
            .file_stem()
            .ok_or_else(|| {
                anyhow::anyhow!("legacy config path {} has no file stem", src.display())
            })?
            .to_string_lossy();

        if dst.exists() && !opts.force {
            ui::warn(&format!(
                "Skipping {}: target '{}' already exists (use --force to overwrite)",
                src.display(),
                dst.display()
            ));
            continue;
        }

        if opts.dry_run {
            println!("Would move: {} → {}", src.display(), dst.display());
        } else {
            std::fs::rename(&src, &dst).with_context(|| {
                format!("failed to move {} to {}", src.display(), dst.display())
            })?;
            ui::ok(&format!(
                "Moved {} → profiles/{}",
                name_str,
                file_name.to_string_lossy()
            ));

            drop(crate::history::record(
                &name_str,
                "migrate",
                "moved to profiles/ directory",
            )); // best effort: history is telemetry; a failed write must not fail the operation it records
            migrated_count += 1;
        }
    }

    if opts.dry_run {
        println!("\n(Dry run: no files moved)");
    } else {
        ui::ok(&format!(
            "Migration complete. {migrated_count} config(s) moved to profiles/."
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_configs_finds_root_toml_not_yet_in_profiles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("podbox");
        let profiles = root.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        std::fs::write(root.join("a.toml"), "").unwrap();
        std::fs::write(root.join("b.toml"), "").unwrap();
        std::fs::write(profiles.join("b.toml"), "").unwrap();
        std::fs::write(profiles.join("c.toml"), "").unwrap();
        std::fs::write(root.join("notes.txt"), "").unwrap();

        let found = root_configs(&root, &profiles);
        assert_eq!(found, vec![root.join("a.toml")]);
    }
}
