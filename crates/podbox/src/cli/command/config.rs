use std::path::PathBuf;

use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;
use usage_rs::{Args, Subcommands};

use crate::cli::TextJson;

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ConfigArgs {
    #[usage(subcommand)]
    pub config_cmd: ConfigCommand,
}

#[derive(Debug, Subcommands)]
pub enum ConfigCommand {
    /// Print one effective configuration value (dotted `table.key` path).
    /// Target via `-C`, active context, or `--config` (`KEY` is positional,
    /// so there is no positional `NAME` here).
    #[usage(
        example("podbox config get container.memory"),
        example("podbox config get image.base --output json")
    )]
    Get(ConfigGetArgs),
    /// Set one configuration value, preserving comments and formatting.
    /// Values parse as TOML (`4`, `true`, `["a"]`); anything else becomes a
    /// string. Keys under `image.` report that a rebuild is needed.
    #[usage(
        example("podbox config set container.memory 4g"),
        example("podbox config set network.mode host")
    )]
    Set(ConfigSetArgs),
    /// Validate the configuration file, reporting errors with line numbers.
    #[usage(
        example("podbox config validate"),
        example("podbox config validate dev --output json")
    )]
    Validate(ConfigValidateArgs),
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct ConfigGetArgs {
    /// Dotted key path, e.g. `container.memory`.
    pub key: String,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(effect = "write", args_override_self = false)]
pub struct ConfigSetArgs {
    /// Dotted key path, e.g. `container.memory`.
    pub key: String,
    /// New value.
    pub value: String,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct ConfigValidateArgs {
    /// Container to validate (defaults to the active context).
    #[usage(arg, value_name = "NAME", complete = complete_config_validate_name)]
    pub name: Option<String>,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct CacheArgs {
    #[usage(subcommand)]
    pub cache_cmd: CacheCommand,
}

#[derive(Debug, Subcommands)]
pub enum CacheCommand {
    /// List provisioned shared caches and their attachments.
    #[usage(effect = "read", example("podbox cache list"))]
    List,
    /// Remove one cache volume, or prompt before removing all caches
    /// (`--yes` skips the prompt, also for stdin that is not a terminal).
    #[usage(example("podbox cache prune"), example("podbox cache prune npm --yes"))]
    Prune(CachePruneArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct CachePruneArgs {
    /// Restrict pruning to this shared cache (omit for all of them).
    pub name: Option<String>,
    /// Skip the confirmation prompt.
    #[usage(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ProfileArgs {
    #[usage(subcommand)]
    pub profile_cmd: ProfileCommand,
}

#[derive(Debug, Subcommands)]
pub enum ProfileCommand {
    /// List all available profiles (built-in and custom).
    #[usage(effect = "read", example("podbox profile list"))]
    List,
    /// Show the configuration of a specific profile.
    #[usage(example("podbox profile show cachy"))]
    Show(ProfileShowArgs),
    /// Print a profile's TOML to stdout, or write it to a file with `--output`.
    #[usage(
        example("podbox profile export cachy"),
        example("podbox profile export cachy --output cachy.toml")
    )]
    Export(ProfileExportArgs),
    /// Install a TOML file into profiles/ as a new user profile.
    #[usage(
        example("podbox profile import ~/profiles/dev.toml"),
        example("podbox profile import - --name dev < dev.toml")
    )]
    Import(ProfileImportArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct ProfileShowArgs {
    /// Name of the profile to display.
    pub name: String,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct ProfileExportArgs {
    /// Name of the profile to export.
    pub name: String,
    /// Write to this file instead of stdout.
    #[usage(long, short, effect = "write", value_hint = usage_rs::ValueHint::FilePath)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct ProfileImportArgs {
    /// TOML file to import (`-` reads stdin, requires `--name`).
    #[usage(value_hint = usage_rs::ValueHint::FilePath)]
    pub path: PathBuf,
    /// Profile name (defaults to the file stem).
    #[usage(long, short)]
    pub name: Option<String>,
    /// Overwrite profiles/<name>.toml when it already exists.
    #[usage(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct DotfilesArgs {
    #[usage(subcommand)]
    pub dotfiles_cmd: DotfilesCommand,
}

#[derive(Debug, Subcommands)]
pub enum DotfilesCommand {
    /// Acquire dotfiles and run the configured install command.
    #[usage(example("podbox dotfiles sync"), example("podbox dotfiles sync dev"))]
    Sync(DotfilesSyncArgs),
    /// Show dotfiles provisioning state.
    #[usage(
        example("podbox dotfiles status"),
        example("podbox dotfiles status dev")
    )]
    Status(DotfilesStatusArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct DotfilesSyncArgs {
    /// Container name (overrides active context).
    #[usage(arg, complete = complete_dotfiles_sync_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct DotfilesStatusArgs {
    /// Container name (overrides active context).
    #[usage(arg, complete = complete_dotfiles_status_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ProvisionArgs {
    #[usage(subcommand)]
    pub provision_cmd: ProvisionCommand,
}

#[derive(Debug, Subcommands)]
pub enum ProvisionCommand {
    /// Run pending or stale provisioning steps.
    #[usage(
        example("podbox provision sync"),
        example("podbox provision sync dev --step packages")
    )]
    Sync(ProvisionSyncArgs),
    /// Show provisioning step states.
    #[usage(
        example("podbox provision status"),
        example("podbox provision status dev --check")
    )]
    Status(ProvisionStatusArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct ProvisionSyncArgs {
    /// Container name (overrides active context).
    #[usage(arg, complete = complete_provision_sync_name)]
    pub name: Option<String>,
    /// Only run these named steps (repeatable).
    #[usage(long = "step")]
    pub steps: Vec<String>,
    /// Re-run applied steps too.
    #[usage(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct ProvisionStatusArgs {
    /// Container name (overrides active context).
    #[usage(arg, complete = complete_provision_status_name)]
    pub name: Option<String>,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
    /// Exit 1 when any step is pending or stale (for scripting).
    #[usage(long)]
    pub check: bool,
}

container_completers! {
    complete_config_validate_name => ConfigValidateArgs,
    complete_dotfiles_sync_name => DotfilesSyncArgs,
    complete_dotfiles_status_name => DotfilesStatusArgs,
    complete_provision_sync_name => ProvisionSyncArgs,
    complete_provision_status_name => ProvisionStatusArgs,
}
