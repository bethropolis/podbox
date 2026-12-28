//! Shared command handlers for the `podbox` binary.
//!
//! Positional-name classification, the leading-name promotion for
//! `exec`/`run`, and a few small multi-branch command flows. Config
//! resolution itself lives in `resolve`; the dispatch in `dispatch`. Items
//! here are `pub(crate)` because only the crate's CLI consumes them.
//
use anyhow::{Context, Result};

use crate::cli::Command;
use crate::config::Config;
use crate::editor;
use crate::error::PodboxError;

use crate::commands;

pub(crate) fn extract_positional_name(cmd: &Command) -> Option<String> {
    match cmd {
        Command::Build(args) => args.name.clone(),
        Command::Enable(args) => args.name.clone(),
        Command::Disable(args) => args.name.clone(),
        Command::Start(args) => args.name.clone(),
        Command::Stop(args) => args.name.clone(),
        Command::Restart(args) => args.name.clone(),
        Command::Watch(args) => args.name.clone(),
        Command::Enter(args) => args.name.clone(),
        Command::Status(args) => args.name.clone(),
        Command::Remove(args) => args.name.clone(),
        Command::Logs(args) => args.name.clone(),
        Command::Update(args) => args.name.clone(),
        Command::Diff(args) => args.name.clone(),
        Command::Snapshot(args) => match &args.snapshot_cmd {
            crate::cli::SnapshotCommand::Create(create) => create.name.clone(),
            crate::cli::SnapshotCommand::List(list) => list.name.clone(),
            crate::cli::SnapshotCommand::Prune(prune) => prune.name.clone(),
        },
        Command::Restore(args) => args.name.clone(),
        Command::Rollback(args) => args.name.clone(),
        Command::Inspect(args) => args.name.clone(),
        Command::FindDefinition(args) => args.name.clone(),
        Command::Recover(args) => args.name.clone(),
        Command::Up(args) => args.name.clone(),
        Command::Down(args) => args.name.clone(),
        Command::Edit(args) => args.name.clone(),
        Command::Doctor(args) => args.name.clone(),
        Command::Stats(args) => args.name.clone(),
        Command::Debug(args) => args.name.clone(),
        Command::Top(args) => Some(args.name.clone()),
        // Always named; dispatched before generic resolution (see `run`), but
        // listed here so `validate_cli_names` checks the name too.
        Command::Serve(args) => Some(args.name.clone()),
        Command::Compositor(args) => Some(args.name.clone()),
        Command::Dotfiles(args) => match &args.dotfiles_cmd {
            crate::cli::DotfilesCommand::Sync(sync) => sync.name.clone(),
            crate::cli::DotfilesCommand::Status(status) => status.name.clone(),
        },
        Command::Provision(args) => match &args.provision_cmd {
            crate::cli::ProvisionCommand::Sync(sync) => sync.name.clone(),
            crate::cli::ProvisionCommand::Status(status) => status.name.clone(),
        },
        Command::Config(args) => match &args.config_cmd {
            crate::cli::ConfigCommand::Validate(validate) => validate.name.clone(),
            _ => None,
        },
        _ => None,
    }
}

/// True when a config for `name` exists (canonical or legacy), i.e. `name`
/// is a managed container. Used to disambiguate the optional leading
/// container name on `exec` / `run`.
fn is_known_config(name: &str) -> bool {
    !name.is_empty() && crate::config::find_config_path(name).is_some()
}

/// Promote an optional leading container name on `exec` / `run`, matching
/// `podman exec [CONTAINER] COMMAND`. The name is only taken when it refers to
/// a known config AND more arguments follow (`podbox exec fedora ls`), so a
/// bare `podbox exec fedora` still runs the `fedora` binary in the resolved
/// container. An explicit `-C` always wins.
pub(crate) fn promote_leading_container_name(
    command: &mut Command,
    explicit_container: &mut Option<String>,
) {
    if explicit_container.is_some() {
        return;
    }
    match command {
        Command::Exec(args) if args.args.len() > 1 && is_known_config(&args.args[0]) => {
            *explicit_container = Some(args.args.remove(0));
        }
        Command::Run(args) if !args.app_args.is_empty() && is_known_config(&args.app) => {
            let name = std::mem::take(&mut args.app);
            args.app = args.app_args.remove(0);
            *explicit_container = Some(name);
        }
        _ => {}
    }
}

/// Hash the `[image]` section of a config file — used to detect changes.
fn hash_image_section(path: &std::path::Path) -> Result<String> {
    let raw = std::fs::read_to_string(path)?;
    let table: toml::Value = raw.parse()?;
    let image_str = table
        .get("image")
        .map(std::string::ToString::to_string)
        .unwrap_or_default();
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(image_str.as_bytes())))
}

pub(crate) fn run_snapshot_command(
    cmd: &crate::cli::SnapshotCommand,
    config: &Config,
    resolved_name: &str,
    dry_run: bool,
) -> Result<()> {
    // The config was already resolved from any positional name, so the
    // runtime name it carries is authoritative. The raw argument may be a
    // file name that differs from `container.name`.
    let name = resolved_name;
    match cmd {
        crate::cli::SnapshotCommand::Create(args) => {
            commands::lifecycle::run_snapshot(config, name, args.tag.as_deref(), dry_run)?;
        }
        crate::cli::SnapshotCommand::List(args) => {
            commands::lifecycle::run_snapshot_list(name, args.output.into())?;
        }
        crate::cli::SnapshotCommand::Prune(args) => {
            commands::lifecycle::run_snapshot_prune(name, args.keep, dry_run, args.yes)?;
        }
    }
    Ok(())
}

pub(crate) fn run_profile_command(cmd: &crate::cli::ProfileCommand, dry_run: bool) -> Result<()> {
    match cmd {
        crate::cli::ProfileCommand::List => {
            let list = crate::profiles::all();
            println!(
                "{:<10} {:<15} {:<8} DESCRIPTION",
                "PROFILE", "LABEL", "ORIGIN"
            );
            println!("{}", "─".repeat(78));
            for p in &list {
                println!(
                    "{:<10} {:<15} {:<8} {}",
                    p.name,
                    p.label,
                    p.origin.label(),
                    p.description
                );
            }
        }
        crate::cli::ProfileCommand::Show(args) => {
            let p = crate::profiles::find(&args.name)
                .ok_or_else(|| anyhow::anyhow!("Profile '{}' not found", args.name))?;
            println!("{}", p.toml);
        }
        crate::cli::ProfileCommand::Export(args) => {
            let p = crate::profiles::find(&args.name)
                .ok_or_else(|| anyhow::anyhow!("Profile '{}' not found", args.name))?;
            if let Some(path) = &args.output {
                if dry_run {
                    crate::ui::would(&format!(
                        "write profile '{}' to '{}'",
                        args.name,
                        path.display()
                    ));
                    return Ok(());
                }
                std::fs::write(path, &p.toml)
                    .with_context(|| format!("failed to write export '{}'", path.display()))?;
                println!("Exported profile '{}' -> {}", args.name, path.display());
            } else {
                print!("{}", p.toml);
            }
        }
        crate::cli::ProfileCommand::Import(args) => {
            // Import stages and, with `--force`, deletes the target first. Both
            // are real writes; `stage_import` honors dry_run, but the delete
            // below does not, so `--force` under dry-run would lose the profile.
            if dry_run && args.force {
                anyhow::bail!(
                    "--dry-run is not supported for `podbox profile import --force` (it deletes the existing profile first)"
                );
            }
            if args.force {
                // `--force` stages over an existing file: remove first so the
                // shared staging helper's clobber guard stays unconditional.
                let stem = args.name.clone().unwrap_or_else(|| {
                    args.path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                let target = crate::config::profiles_dir().join(format!("{stem}.toml"));
                if target.is_file() {
                    std::fs::remove_file(&target)?;
                }
            }
            commands::create::stage_import(&args.path, args.name.as_deref(), None, dry_run)?;
        }
    }
    Ok(())
}

/// Rebuild the definition the user just edited, applying the same
/// project-aware loading and trust gate as `podbox build`.
fn rebuild_edited(cli: &crate::cli::Cli, target: Option<&str>) -> Result<()> {
    let (config, _, origin) = super::resolve::resolve_config_with_origin(cli, target)
        .map_err(super::resolve::ConfigResolveError::into_report)?;
    commands::trust::ensure_trusted(&origin, &config, false)?;
    let env = crate::env::resolve_for(&config)?;
    let xdg = crate::xdg::resolve(&config.integration.xdg_dirs)?;
    commands::lifecycle::run_build(
        &config,
        &env,
        &xdg,
        false,
        false,
        false,
        crate::cli::OutputFormat::Text,
    )
}

/// Open the config in the user's editor, detect [image] changes, and offer to rebuild.
pub(crate) fn run_edit(
    dry_run: bool,
    cli: &crate::cli::Cli,
    container: Option<&str>,
    rebuild_after: bool,
) -> Result<()> {
    let config_path = match &cli.global.config {
        Some(path) => path.clone(),
        None => super::resolve::resolve_config_path(container)
            .map_err(super::resolve::ConfigResolveError::into_report)?,
    };

    if dry_run {
        crate::ui::would(&format!("open '{}' in $EDITOR", config_path.display()));
        return Ok(());
    }

    let pre_hash = hash_image_section(&config_path)?;

    let ed = editor::resolve()?;
    editor::open(&ed, &config_path)?;

    let post_hash = hash_image_section(&config_path)?;
    let image_changed = pre_hash != post_hash;

    if image_changed {
        println!("Image config changed.");
        if rebuild_after {
            rebuild_edited(cli, container)?;
        } else if crate::codegen::distros::is_tty() {
            let ctx = crate::ui::Ctx::new(false, false, dry_run);
            match crate::ui::confirm(&ctx, "Rebuild now?", true) {
                Ok(()) => rebuild_edited(cli, container)?,
                Err(PodboxError::ConfirmationRequired) => {
                    eprintln!("Run `podbox build` to apply changes.");
                }
                // Declined on purpose; stay quiet like before.
                Err(_) => {}
            }
        } else {
            eprintln!("Run `podbox build` to apply changes.");
        }
    }

    Ok(())
}
