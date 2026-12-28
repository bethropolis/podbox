use anyhow::Result;

use super::super::ctx::Ctx;
use super::super::handlers;
use super::super::resolve::{self, ConfigResolveError};
use crate::cli::{Cli, Command, ConfigCommand, DotfilesCommand, ProvisionCommand};
use crate::commands;

use super::edit::edit_config_for_command;

/// Whether the invoked command asked to open the definition in `$EDITOR`.
fn wants_edit(command: &Command) -> bool {
    match command {
        Command::Build(args) => args.edit,
        Command::Start(args) => args.edit,
        Command::Enter(args) => args.edit,
        _ => false,
    }
}

/// Run a command that needs one merged definition.
///
/// Resolution happens exactly once through [`resolve::resolve_config`] — the
/// single chain, with typed errors so `main`'s exit mapping keeps its codes.
pub(crate) fn dispatch_with_config(ctx: &Ctx, cli: &Cli, target: Option<&str>) -> Result<()> {
    let dry = ctx.dry_run;
    // Apply `--edit` before resolving: the command must run against what the
    // user just saved, not the pre-edit snapshot.
    if wants_edit(&cli.command) {
        edit_config_for_command(ctx, cli, target)?;
    }
    let (config, name, origin) = resolve::resolve_config_with_origin(cli, target)
        .map_err(ConfigResolveError::into_report)?;
    let ctx = ctx.with_project_origin(origin.is_project());
    // Trust gate: commands classified `Trusted` may only act on a
    // project-origin definition once its risk surface is approved
    // (interactively, via the store, or by `PODBOX_TRUST`). `--dry-run`
    // and non-project origins pass inside `ensure_trusted`.
    if matches!(
        super::classification::needs_config(&cli.command),
        super::classification::ConfigNeed::Trusted
    ) && ctx.project_origin
    {
        commands::trust::ensure_trusted(&origin, &config, dry)?;
    }

    let env = crate::env::resolve_for(&config)?;
    let xdg = crate::xdg::resolve(&config.integration.xdg_dirs)?;

    match &cli.command {
        Command::Build(args) => {
            commands::lifecycle::run_build(
                &config,
                &env,
                &xdg,
                dry,
                args.rebuild,
                args.no_diff,
                args.output.into(),
            )?;
        }

        Command::Enable(args) => {
            commands::lifecycle::run_enable(&config, &env, &xdg, dry, args.yes)?;
        }

        Command::Disable(_) => {
            commands::lifecycle::run_disable(&name, dry)?;
        }

        Command::Start(args) => {
            commands::lifecycle::run_start(&config, &env, &xdg, &name, dry, args.timeout)?;
        }

        Command::Stop(_) => {
            commands::lifecycle::run_stop(&config, &name, dry)?;
        }

        Command::Restart(_) => {
            commands::lifecycle::run_restart(&config, &name, dry)?;
        }

        Command::Enter(args) => {
            let ctx = commands::runtime::RunContext {
                env: &env,
                config: &config,
                xdg: &xdg,
                name: &name,
                env_overrides: &args.env,
                dry_run: dry,
            };
            commands::runtime::run_shell_enter(ctx, args.here)?;
        }

        Command::Exec(args) => {
            let ctx = commands::runtime::RunContext {
                env: &env,
                config: &config,
                xdg: &xdg,
                name: &name,
                env_overrides: &args.env,
                dry_run: dry,
            };
            commands::runtime::run_exec(ctx, &args.args, args.root, args.here)?;
        }

        Command::Run(args) => {
            let ctx = commands::runtime::RunContext {
                env: &env,
                config: &config,
                xdg: &xdg,
                name: &name,
                env_overrides: &args.env,
                dry_run: dry,
            };
            commands::runtime::run_run(ctx, &args.app, &args.app_args)?;
        }

        Command::Status(args) => {
            commands::runtime::run_status(&config, &name, dry, args.output.into())?;
        }

        Command::Config(args) => {
            if let ConfigCommand::Get(get) = &args.config_cmd {
                commands::config::run_get(&config, &get.key, get.output.into())?;
            }
        }

        Command::Logs(args) => {
            commands::runtime::run_logs(&name, args.follow, args.tail, args.since.as_deref(), dry)?;
        }

        Command::Diff(args) => {
            commands::diff::run_diff(
                &config,
                &name,
                &env.username,
                args.apply,
                dry,
                args.output.into(),
            )?;
        }

        Command::Snapshot(args) => {
            handlers::run_snapshot_command(&args.snapshot_cmd, &config, &name, dry)?;
        }

        Command::Restore(args) => {
            commands::lifecycle::run_restore(&config, &name, &args.tag, dry)?;
        }

        Command::Rollback(_) => {
            commands::lifecycle::run_rollback(&config, &env, &xdg, &name, dry)?;
        }

        Command::Inspect(args) => {
            commands::inspect::run_inspect(
                &config,
                &name,
                &env,
                &xdg,
                args.toml,
                args.quadlet,
                args.env,
                args.output.into(),
            )?;
        }

        Command::Export(args) => {
            commands::export::run_export(&name, Some(&config), &args.export_cmd, dry)?;
        }

        Command::Update(args) => {
            commands::lifecycle::run_update(&config, &env, &xdg, &name, dry, args.no_restart)?;
        }

        Command::Pull(args) => {
            commands::pull::run_pull(&config, &args.image, dry)?;
        }

        Command::Dotfiles(args) => match &args.dotfiles_cmd {
            DotfilesCommand::Sync(_) => {
                commands::dotfiles::sync(&config, &env, dry)?;
            }
            DotfilesCommand::Status(_) => {
                commands::dotfiles::status(&config, &env)?;
            }
        },

        Command::Provision(args) => match &args.provision_cmd {
            ProvisionCommand::Sync(sync) => {
                commands::provision::sync(&config, &env, &sync.steps, sync.force, dry)?;
            }
            ProvisionCommand::Status(status) => {
                commands::provision::status(&config, status.output.into(), status.check)?;
            }
        },

        Command::Recover(args) => {
            commands::recover::run_recover(
                &config,
                &env,
                &xdg,
                &name,
                commands::recover::RecoverOpts {
                    yes: args.yes,
                    dry_run: dry,
                },
            )?;
        }

        Command::Up(args) => {
            commands::up::run_up(&config, &env, &xdg, &name, &origin, dry, args.no_enter)?;
        }

        Command::Down(args) => {
            commands::up::run_down(&config, &name, dry, args.rm)?;
        }

        Command::TranslatePath(args) => {
            commands::translate::run_translate_path(
                &config,
                &xdg,
                args.to_container,
                args.to_host,
                &args.path,
            )?;
        }

        // Mirror arms: these (arg-flagged or self-resolving) modes bypass
        // shared resolution and are dispatched by `dispatch_no_config`, see
        // `needs_config`.
        Command::Doctor(_)
        | Command::Edit(_)
        | Command::History(_)
        | Command::Cache(_)
        | Command::InternalStdinWatchdog(_)
        | Command::Completions(_)
        | Command::Init(_)
        | Command::Create(_)
        | Command::Profile(_)
        | Command::List(_)
        | Command::Info(_)
        | Command::Watch(_)
        | Command::Clone(_)
        | Command::Use(_)
        | Command::Migrate(_)
        | Command::Serve(_)
        | Command::Compositor(_)
        | Command::FindDefinition(_)
        | Command::Remove(_)
        | Command::Trust(_)
        | Command::Debug(_)
        | Command::Events(_)
        | Command::Top(_)
        | Command::Stats(_)
        | Command::Publish(_) => {}
    }

    Ok(())
}
