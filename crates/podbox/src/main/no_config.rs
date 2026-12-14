use anyhow::{Context, Result};

use super::super::ctx::Ctx;
use super::super::handlers;
use super::super::resolve::{self, ConfigResolveError};
use crate::commands;
use podbox::cli::{CacheCommand, Cli, Command, ConfigCommand};

use super::doctor::dispatch_doctor;
use super::publish;

/// Run a command that does not go through shared definition resolution.
///
/// Handlers here either need no definition, or resolve the file themselves
/// because their error handling must survive a broken/unreadable config
/// (`config set`, `doctor`), or are flagged modes that must not depend on a
/// target that could be gone (`disable --force`, `remove --stale`,
/// `stop --all`).
pub(crate) fn dispatch_no_config(ctx: &Ctx, cli: &Cli, target: Option<String>) -> Result<()> {
    let dry = ctx.dry_run;
    match &cli.command {
        Command::InternalStdinWatchdog(args) => {
            commands::runtime::run_stdin_watchdog(args.parent_pid)
        }

        Command::Completions(args) => commands::definition::run_completions(args.shell, args.abbrs),

        Command::History(args) => {
            commands::history::run_history(args.name.clone(), args.limit, args.output.into())
        }

        Command::Cache(args) => {
            let yes = matches!(&args.cache_cmd, CacheCommand::Prune(prune) if prune.yes);
            commands::cache::run(&args.cache_cmd, dry, yes)
        }

        Command::Init(args) => {
            commands::create_init::run_init_with_options(commands::create_init::InitOptions {
                dry_run: dry,
                image: args.image.clone(),
                name: args.name.clone(),
                interactive: args.interactive,
                profile: args.profile.clone(),
                print_url: args.print_url,
                ephemeral: args.ephemeral,
                local: args.local,
                yes: args.yes,
                base: args.base.clone(),
                posture: args.posture.clone(),
                answers: args.answers.clone(),
                from_link: args.from_link.clone(),
                from_studio_hash: args.from_studio_hash.clone(),
            })
        }

        Command::Trust(args) => commands::trust::run_trust(args, dry),

        Command::Create(args) => {
            // `create --import <project file>` acts on a repo definition:
            // gate it like any other project-origin build/create.
            if let Some(import) = args.import.as_deref() {
                commands::trust::ensure_path_trusted(import, dry)?;
            }
            commands::create::run_create(
                dry,
                args.image.as_deref(),
                args.import.as_deref(),
                args.name.as_deref(),
                args.packages.as_deref(),
                args.no_start,
                args.edit,
                args.yes,
            )
        }

        Command::Profile(args) => handlers::run_profile_command(&args.profile_cmd, dry),

        Command::List(args) => commands::definition::run_list(args.output.into(), args.stats),

        // `debug`/`events`/`top`/`stats` are self-contained evidence and
        // sampling surfaces: they resolve names themselves (best-effort,
        // so a broken definition still yields a bundle) instead of going
        // through shared resolution. `target` already carries the
        // positional → -C → env → active-context chain.
        Command::Debug(args) => commands::debug::run_debug(commands::debug::DebugOpts {
            name: target.clone(),
            bundle: args.bundle.clone(),
            only: args.only.clone(),
            skip: args.skip.clone(),
            no_redact_paths: args.no_redact_paths,
            output: args.output.into(),
            config_path: cli.global.config.clone(),
            dry_run: dry,
        }),

        Command::Events(args) => {
            commands::events::run_events(args.follow, args.since.as_deref(), dry)
        }

        Command::Top(args) => commands::stats::run_top(&args.name),

        Command::Stats(args) => commands::stats::run_stats(commands::stats::StatsOpts {
            name: target.clone(),
            no_stream: args.no_stream,
            watch: args.watch,
            interval: args.interval.clone(),
            record: args.record.clone(),
            output: args.output.into(),
        }),

        Command::Info(args) => commands::info::run_info(args.output.into()),

        Command::Watch(args) => commands::watch::run_watch(
            args.name.clone().or_else(|| cli.global.container.clone()),
            cli.global.config.clone(),
            args.interval,
            args.output.into(),
            dry,
        ),

        // Set/validate work on the file and do their own loading, so a
        // broken config still gets a precise report (or a fix) instead of
        // dying in shared resolution. `--config` wins when given, otherwise
        // `-C` / active context / auto-detect.
        Command::Config(args) => match &args.config_cmd {
            ConfigCommand::Set(set) => {
                let path = match &cli.global.config {
                    Some(path) => path.clone(),
                    None => resolve::resolve_config_path(cli.global.container.as_deref())
                        .map_err(ConfigResolveError::into_report)?,
                };
                commands::config::run_set(&path, &set.key, &set.value, dry, set.output.into())
            }
            ConfigCommand::Validate(validate) => {
                let target = validate.name.as_deref().or(cli.global.container.as_deref());
                let path = match &cli.global.config {
                    Some(path) => path.clone(),
                    None => resolve::resolve_config_path(target)
                        .map_err(ConfigResolveError::into_report)?,
                };
                commands::config::run_validate(&path, validate.output.into())
            }
            ConfigCommand::Get(_) => Ok(()),
        },

        Command::Clone(args) => {
            commands::clone::run_clone(&args.src, &args.dst, args.copy_home, dry)
        }

        Command::Use(args) => commands::context::run_use(args.name.clone(), args.clear, dry),

        Command::Migrate(args) => commands::migrate::run_migrate(commands::migrate::MigrateOpts {
            dry_run: dry,
            force: args.force,
        }),

        Command::Edit(args) => handlers::run_edit(dry, target.as_deref(), args.rebuild),

        // Systemd runs these with the box name in the unit. They load that
        // config directly: generic resolution would ignore the name and
        // could fail on other boxes' configs (several configs, no `.active`).
        Command::Serve(args) => {
            commands::serve::run_serve(cli.global.config.as_ref(), &args.name, dry)
        }

        Command::Compositor(args) => {
            let config_path = podbox::config::find_by_runtime_or_stem(&args.name)
                .ok_or_else(|| podbox::config::missing_config_error(&args.name))?;
            let config = podbox::config::Config::load(&config_path)?;
            podbox::compositor::run_compositor(&config, &args.name)
        }

        Command::FindDefinition(_) => commands::definition::run_find_definition(target.as_deref()),

        Command::Disable(args) if args.force => {
            let name = target
                .as_deref()
                .context("--force requires a container name (positional, -C, PODBOX_CONTAINER env, or active context)")?
                .to_string();
            commands::lifecycle::run_disable(&name, dry)
        }

        Command::Remove(args) if args.stale => {
            commands::lifecycle::run_remove_stale(dry, args.force)
        }

        // A plain remove needs only the facts a definition carries (home,
        // quadlet flag), not a valid definition: load leniently so legacy
        // definitions that fail strict validation can still be deleted.
        Command::Remove(args) => {
            let (config, name) = resolve::resolve_config_lenient(cli, target)
                .map_err(ConfigResolveError::into_report)?;
            commands::lifecycle::run_remove(
                &config,
                &name,
                dry,
                args.home,
                args.force,
                args.remove_config,
            )
        }

        // `stop --all` needs no target: it enumerates running containers itself.
        Command::Stop(args) if args.all => commands::lifecycle::run_stop_all(dry),

        Command::Doctor(args) => {
            dispatch_doctor(ctx, cli, target, args.fix, args.yes, args.output.into())
        }

        Command::Publish(_) => publish::run_publish(cli, dry),

        // Mirror arms: these (arg-flagged) modes go through shared
        // resolution instead, see `needs_config`.
        Command::Disable(_)
        | Command::Stop(_)
        | Command::Build(_)
        | Command::Enable(_)
        | Command::Start(_)
        | Command::Restart(_)
        | Command::Exec(_)
        | Command::Run(_)
        | Command::Status(_)
        | Command::Logs(_)
        | Command::Diff(_)
        | Command::Snapshot(_)
        | Command::Restore(_)
        | Command::Rollback(_)
        | Command::Inspect(_)
        | Command::Export(_)
        | Command::Update(_)
        | Command::Pull(_)
        | Command::Enter(_)
        | Command::Dotfiles(_)
        | Command::Provision(_)
        | Command::Recover(_)
        | Command::Up(_)
        | Command::Down(_)
        | Command::TranslatePath(_) => Ok(()),
    }
}
