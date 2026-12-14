//! `podbox trust`: the direnv-style project trust gate.
//!
//! A project `.podbox.toml` may only drive host-reachable behaviour
//! (builds, mounts, host-exec, provisioning, …) once its risk surface —
//! the canonical serialization in `config::project::risk_surface` — has
//! been recorded in the trust store. Read-only commands and `--dry-run`
//! never consult the store.
//!
//! `PODBOX_TRUST` is the CI escape hatch: `all` proceeds for this run
//! only (nothing is recorded — recording stays the explicit `podbox
//! trust` command's job), `none` refuses without prompting.

use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result};

use podbox::cli::TrustArgs;
use podbox::config::project::{
    ConfigOrigin, TrustStore, canonical_project_path, load_project_file, project_file_for_path,
    risk_surface, risk_surface_hash,
};
use podbox::error::PodboxError;

/// Run `podbox trust` (`[PATH]`, `--list`, `--revoke [PATH]`).
pub fn run_trust(args: &TrustArgs, dry_run: bool) -> Result<()> {
    if args.list {
        let store = TrustStore::load()?;
        if store.entries.is_empty() {
            println!("No trusted projects.");
            return Ok(());
        }
        for entry in &store.entries {
            println!(
                "{}\t{}\t{}",
                entry.canonical_path, entry.surface_hash, entry.trusted_at
            );
        }
        return Ok(());
    }

    // `--revoke` with no path and no enclosing project clears the whole
    // store; with a path (or an enclosing project) it drops just that one.
    let resolved = resolve_project_target(args.path.as_deref());
    let project = match resolved {
        Ok(project) => project,
        Err(err) if args.revoke && args.path.is_none() => {
            let mut store = TrustStore::load()?;
            let count = store.entries.len();
            if dry_run {
                podbox::ui::would(&format!("revoke all {count} trust entr(y/ies)"));
                return Ok(());
            }
            store.entries.clear();
            store.save()?;
            println!("Revoked all trust entries ({count}).");
            let _ = err; // best effort: the revoke-all path does not need the resolution error; the store was cleared above
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    let canonical = canonical_project_path(&project.path)
        .to_string_lossy()
        .into_owned();

    if args.revoke {
        let mut store = TrustStore::load()?;
        if !store.revoke(&canonical) {
            println!("No trust entry for {}", project.path.display());
            return Ok(());
        }
        if dry_run {
            podbox::ui::would(&format!("revoke trust for {}", project.path.display()));
            return Ok(());
        }
        store.save()?;
        println!("Revoked trust for {}", project.path.display());
        return Ok(());
    }

    let config = load_project_file(&project.path)?;
    let surface = risk_surface(&config, &project.root)?;
    let hash = sha256_hex_of(&surface);
    if dry_run {
        podbox::ui::would(&format!(
            "trust {} (surface hash {})",
            project.path.display(),
            hash
        ));
        for line in surface.lines() {
            eprintln!("  {line}");
        }
        return Ok(());
    }
    let mut store = TrustStore::load()?;
    let already = store.is_trusted(&canonical, &hash);
    store.record(&canonical, &hash);
    store.save()?;
    if already {
        println!("Already trusted: {}", project.path.display());
    } else {
        println!(
            "Trusted {} (surface {})",
            project.path.display(),
            &hash[..12.min(hash.len())]
        );
    }
    Ok(())
}

/// The project file a trust command acts on: the given path (directory or
/// `.podbox.toml`), else the locator's answer from the current directory.
fn resolve_project_target(path: Option<&Path>) -> Result<podbox::config::project::ProjectFile> {
    let candidate = match path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir().context("cannot resolve the current directory")?,
    };
    project_file_for_path(&candidate).ok_or_else(|| {
        anyhow::anyhow!(
            "no project .podbox.toml found at '{}' — pass a project directory or file",
            candidate.display()
        )
    })
}

/// SHA-256 hex of a string (the risk-surface hash the store pins).
fn sha256_hex_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The trust gate for one resolved definition.
///
/// Only [`ConfigOrigin::Project`] definitions are gated, and `--dry-run`
/// is always allowed (plans write nothing). Returns `Ok` when the file
/// is trusted by definition, recorded with the current surface hash,
/// approved interactively, or waved through by `PODBOX_TRUST=all`.
pub fn ensure_trusted(
    origin: &ConfigOrigin,
    config: &podbox::config::Config,
    dry_run: bool,
) -> Result<()> {
    let Some(project) = origin.project_file() else {
        return Ok(());
    };
    if dry_run {
        return Ok(());
    }
    match std::env::var("PODBOX_TRUST").ok().as_deref().map(str::trim) {
        // CI session trust: proceed for this run, record nothing.
        Some("all") => return Ok(()),
        Some("none") => return Err(untrusted_error(&project.path)),
        _ => {}
    }
    let canonical = canonical_project_path(&project.path);
    let hash = risk_surface_hash(config, &project.root)?;
    let store = TrustStore::load()?;
    let canonical_text = canonical.to_string_lossy();
    if store.is_trusted(&canonical_text, &hash) {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() || !podbox::codegen::distros::is_tty() {
        return Err(untrusted_error(&project.path));
    }
    prompt_for_trust(&project.path, &canonical, config, &project.root)
}

/// Gate a project file named directly (e.g. `podbox create --import`):
/// load it the way resolution would, then apply the same checks.
pub fn ensure_path_trusted(path: &Path, dry_run: bool) -> Result<()> {
    if dry_run {
        return Ok(());
    }
    let Some(project) = project_file_for_path(path) else {
        return Ok(());
    };
    let config = load_project_file(&project.path)?;
    let origin = ConfigOrigin::Project {
        path: project.path.clone(),
        root: project.root.clone(),
    };
    ensure_trusted(&origin, &config, false)
}

fn untrusted_error(path: &Path) -> anyhow::Error {
    PodboxError::ProjectUntrusted {
        path: path.to_path_buf(),
    }
    .into()
}

/// Interactive approval: `[y]es once / [a]lways / [n]o / [d]iff`.
fn prompt_for_trust(
    path: &Path,
    canonical: &Path,
    config: &podbox::config::Config,
    root: &Path,
) -> Result<()> {
    let surface = risk_surface(config, root)?;
    let hash = sha256_hex_of(&surface);
    eprintln!(
        "Project definition {} is not trusted yet.\n\
         Its risk surface (host-exec, mounts, image runs, provision steps, extends…) is:",
        path.display()
    );
    loop {
        let selection = dialoguer::Select::with_theme(&dialoguer::theme::ColorfulTheme::default())
            .with_prompt("Trust this project?")
            .items(&[
                "Yes — trust once for this run",
                "Always — record this risk surface in the trust store",
                "No — refuse",
                "Diff — show the full risk surface",
            ])
            .default(2)
            .interact()
            .map_err(|_| untrusted_error(path))?;
        match selection {
            0 => return Ok(()),
            1 => {
                let mut store = TrustStore::load()?;
                store.record(&canonical.to_string_lossy(), &hash);
                store.save()?;
                return Ok(());
            }
            3 => {
                for line in surface.lines() {
                    eprintln!("  {line}");
                }
            }
            _ => return Err(untrusted_error(path)),
        }
    }
}
