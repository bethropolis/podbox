use anyhow::Result;

use super::super::handlers;
use podbox::cli::{
    CacheCommand, Cli, Command, ConfigCommand, DotfilesCommand, ExportCommand, OutputFormat,
    ProfileCommand, ProvisionCommand, SnapshotCommand,
};
use podbox::config;

/// How a command reaches its definition.
///
/// The payload of [`ConfigNeed::Named`] is the command's own positional
/// container name, if any; it seeds the global name chain the same way the
/// positional name always did.
#[derive(Debug)]
pub(crate) enum ConfigNeed {
    /// Self-contained: no shared definition, either because the command
    /// needs none or because it resolves (and can repair) the file itself.
    None,
    /// Needs exactly one container's definition. `Some(name)` when the
    /// command takes a positional name, `None` when the name lives in a
    /// subcommand or comes only from the global chain. The payload documents
    /// the shape of each classified command (and is how `Named` with a name
    /// is distinguished in the exhaustive match); `target_name` keeps
    /// gathering the full global chain for every command, so the value
    /// itself is not read again.
    #[allow(dead_code)]
    Named(Option<String>),
    /// Needs a definition but has no name of its own: the global chain
    /// (with its machine-level auto-detection fallback) is the only source.
    All,
}

/// Classify how a command reaches a definition file.
///
/// Exhaustive on purpose: adding a `Command` variant breaks this match and
/// forces the command to declare its config needs.
pub(crate) fn needs_config(cmd: &Command) -> ConfigNeed {
    match cmd {
        // Handlers that load (or repair) a definition themselves for
        // special error handling, or that need no definition at all.
        Command::Cache(_)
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
        | Command::History(_)
        | Command::Edit(_)
        | Command::Serve(_)
        | Command::Compositor(_)
        | Command::FindDefinition(_)
        | Command::Doctor(_)
        | Command::Publish(_) => ConfigNeed::None,

        // Arg-flagged modes that must not depend on shared resolution:
        // `--force` disables by name only, `--stale` removes containers
        // whose config is already gone, `--all` needs no target at all.
        Command::Disable(args) if args.force => ConfigNeed::None,
        Command::Remove(_) => ConfigNeed::None,
        Command::Stop(args) if args.all => ConfigNeed::None,
        Command::Config(args) => match &args.config_cmd {
            ConfigCommand::Set(_) | ConfigCommand::Validate(_) => ConfigNeed::None,
            ConfigCommand::Get(_) => ConfigNeed::Named(None),
        },

        // One definition, whose name comes from the command line
        // (positional or subcommand) or the global chain.
        Command::Build(args) => ConfigNeed::Named(args.name.clone()),
        Command::Enable(args) => ConfigNeed::Named(args.name.clone()),
        Command::Start(args) => ConfigNeed::Named(args.name.clone()),
        Command::Restart(args) => ConfigNeed::Named(args.name.clone()),
        Command::Status(args) => ConfigNeed::Named(args.name.clone()),
        Command::Logs(args) => ConfigNeed::Named(args.name.clone()),
        Command::Update(args) => ConfigNeed::Named(args.name.clone()),
        Command::Diff(args) => ConfigNeed::Named(args.name.clone()),
        Command::Restore(args) => ConfigNeed::Named(args.name.clone()),
        Command::Rollback(args) => ConfigNeed::Named(args.name.clone()),
        Command::Inspect(args) => ConfigNeed::Named(args.name.clone()),
        Command::Recover(args) => ConfigNeed::Named(args.name.clone()),
        Command::Stats(args) => ConfigNeed::Named(args.name.clone()),
        Command::Enter(args) => ConfigNeed::Named(args.name.clone()),
        Command::Disable(args) => ConfigNeed::Named(args.name.clone()),
        Command::Stop(args) => ConfigNeed::Named(args.name.clone()),

        Command::Snapshot(_)
        | Command::Export(_)
        | Command::Dotfiles(_)
        | Command::Provision(_)
        | Command::Pull(_) => ConfigNeed::Named(None),

        // No name of any kind in the command: only the global chain.
        Command::Exec(_) | Command::Run(_) | Command::TranslatePath(_) => ConfigNeed::All,
    }
}

/// Whether the command forks `podman` (directly or through the guest/tooling).
///
/// Straight-edged default: a command not listed here requires `podman`, so
/// new commands get the early clean error rather than a cryptic spawn
/// failure deep in the stack.
pub(crate) fn needs_podman(cmd: &Command) -> bool {
    match cmd {
        Command::Dotfiles(args) if matches!(args.dotfiles_cmd, DotfilesCommand::Status(_)) => false,
        Command::Provision(args) if matches!(args.provision_cmd, ProvisionCommand::Status(_)) => {
            false
        }
        _ => !matches!(
            cmd,
            Command::Completions(_)
                | Command::Profile(_)
                | Command::Serve(_)
                | Command::Compositor(_)
                | Command::History(_)
                | Command::Info(_)
                | Command::Watch(_)
                | Command::Cache(_)
                | Command::InternalStdinWatchdog(_)
                | Command::Migrate(_)
                | Command::Publish(_)
        ),
    }
}

/// The `--output` format the invoked command was asked for, including the
/// nested readers. Used once so machine-mode failures can print the
/// structured error envelope.
pub(crate) fn command_output_format(cmd: &Command) -> Option<OutputFormat> {
    let is_machine =
        |output: &OutputFormat| matches!(output, OutputFormat::Json | OutputFormat::Ndjson);
    let format = match cmd {
        Command::Status(args) => args.output.into(),
        Command::Stats(args) => args.output.into(),
        Command::Inspect(args) => args.output.into(),
        Command::List(args) => args.output.into(),
        Command::Info(args) => args.output.into(),
        Command::Doctor(args) => args.output.into(),
        Command::Diff(args) => args.output.into(),
        Command::History(args) => args.output.into(),
        Command::Config(args) => match &args.config_cmd {
            ConfigCommand::Get(get) => get.output.into(),
            ConfigCommand::Set(set) => set.output.into(),
            ConfigCommand::Validate(validate) => validate.output.into(),
        },
        Command::Export(args) => match &args.export_cmd {
            ExportCommand::List(list) => list.output.into(),
            _ => return None,
        },
        Command::Provision(args) => match &args.provision_cmd {
            ProvisionCommand::Status(status) => status.output.into(),
            ProvisionCommand::Sync(_) => return None,
        },
        Command::Snapshot(args) => match &args.snapshot_cmd {
            SnapshotCommand::List(list) => list.output.into(),
            _ => return None,
        },
        Command::Build(args) => args.output.into(),
        Command::Watch(args) => args.output.into(),
        Command::Publish(args) => args.output.into(),
        Command::Cache(_)
        | Command::InternalStdinWatchdog(_)
        | Command::Enable(_)
        | Command::Disable(_)
        | Command::Start(_)
        | Command::Stop(_)
        | Command::Restart(_)
        | Command::Exec(_)
        | Command::Run(_)
        | Command::Logs(_)
        | Command::Remove(_)
        | Command::Serve(_)
        | Command::Compositor(_)
        | Command::Enter(_)
        | Command::Create(_)
        | Command::Edit(_)
        | Command::Clone(_)
        | Command::Init(_)
        | Command::Update(_)
        | Command::Pull(_)
        | Command::Profile(_)
        | Command::Dotfiles(_)
        | Command::Completions(_)
        | Command::Restore(_)
        | Command::Rollback(_)
        | Command::Use(_)
        | Command::FindDefinition(_)
        | Command::Recover(_)
        | Command::TranslatePath(_)
        | Command::Migrate(_) => return None,
    };
    is_machine(&format).then_some(format)
}

/// Reject unsafe names before any command touches the filesystem or podman.
pub(crate) fn validate_cli_names(cli: &Cli) -> Result<()> {
    use podbox::config::validate_container_name as check;

    if let Some(name) = &cli.global.container {
        check("container", name)?;
    }
    if let Some(name) = handlers::extract_positional_name(&cli.command) {
        check("container", &name)?;
    }
    match &cli.command {
        Command::Create(args) => {
            if let Some(name) = &args.name {
                check("container", name)?;
            }
        }
        Command::Init(args) => {
            if let Some(name) = &args.name {
                check("container", name)?;
            }
        }
        Command::Clone(args) => {
            check("container", &args.src)?;
            check("container", &args.dst)?;
        }
        Command::Restore(args) => check("snapshot tag", &args.tag)?,
        Command::Cache(args) => {
            if let CacheCommand::Prune(prune) = &args.cache_cmd
                && let Some(name) = &prune.name
            {
                check("cache", name)?;
            }
        }
        Command::Profile(args) => match &args.profile_cmd {
            ProfileCommand::Show(show) => check("profile", &show.name)?,
            ProfileCommand::Export(export) => check("profile", &export.name)?,
            ProfileCommand::Import(import) => {
                if let Some(name) = &import.name {
                    check("profile", name)?;
                }
            }
            ProfileCommand::List => {}
        },
        Command::Snapshot(args) => {
            if let SnapshotCommand::Create(create) = &args.snapshot_cmd
                && let Some(tag) = &create.tag
            {
                check("snapshot tag", tag)?;
            }
        }
        _ => {}
    }

    // Cross-boundary relationship: Usage cannot express a relation between a
    // subcommand flag and a flattened global, so keep Clap's intended rule
    // explicit here. It maps through the existing argument-error exit code.
    if let Command::Publish(args) = &cli.command
        && args.list
        && cli.global.dry_run
    {
        return Err(podbox::error::PodboxError::InvalidOptionValue {
            option: "--list",
            value: "with --dry-run".to_string(),
            expected: "either --list or --dry-run, not both",
        }
        .into());
    }

    Ok(())
}

/// The container name a command targets: its positional name first, then
/// `-C`, `$PODBOX_CONTAINER`, and the active context. The single seed for
/// both the path-only lookups and full definition resolution.
pub(crate) fn target_name(command: &Command, container: Option<&str>) -> Option<String> {
    handlers::extract_positional_name(command)
        .or_else(|| container.map(str::to_string))
        .or_else(|| std::env::var("PODBOX_CONTAINER").ok())
        .or_else(config::read_active_context)
}
