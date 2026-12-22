use std::path::PathBuf;

use usage_rs::Args;
use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;

use crate::cli::StreamFormat;

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct BuildArgs {
    /// Container name to build (overrides auto-detection).
    #[usage(arg, complete = complete_build_name)]
    pub name: Option<String>,
    /// Force rebuild even if definition hasn't changed.
    #[usage(long)]
    pub rebuild: bool,
    /// Skip post-build drift check.
    #[usage(long)]
    pub no_diff: bool,
    /// Open config in editor before building.
    #[usage(long)]
    pub edit: bool,
    /// Output format (text, or ndjson for streamed progress events).
    #[usage(long, value_enum, default = "text")]
    pub output: StreamFormat,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct EnableArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_enable_name)]
    pub name: Option<String>,
    /// Skip confirmation when reinstalling Quadlet on a running container.
    #[usage(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct DisableArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_disable_name)]
    pub name: Option<String>,
    /// Skip config loading and remove Quadlet files by name only.
    #[usage(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct StartArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_start_name)]
    pub name: Option<String>,
    /// Maximum seconds to wait for the container to become ready.
    #[usage(long, default = "30")]
    pub timeout: u64,
    /// Open config in editor before starting.
    #[usage(long)]
    pub edit: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct StopArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, conflicts("--all"), complete = complete_stop_name)]
    pub name: Option<String>,
    /// Stop every running managed container.
    #[usage(long)]
    pub all: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct RestartArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_restart_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct RemoveArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_remove_name)]
    pub name: Option<String>,
    /// Also remove the home directory.
    #[usage(long = "home", alias = "all")]
    pub home: bool,
    /// Skip confirmation prompt.
    #[usage(long)]
    pub force: bool,
    /// Remove stale/orphaned containers (no valid config, not running).
    #[usage(long)]
    pub stale: bool,
    /// Also delete the TOML definition file.
    #[usage(long)]
    pub remove_config: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct EnterArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_enter_name)]
    pub name: Option<String>,
    /// Open config in editor before entering shell.
    #[usage(long)]
    pub edit: bool,
    /// Use the current directory when it is already shared with the container.
    #[usage(long)]
    pub here: bool,
    /// Set an environment variable in the container (KEY=VALUE). Repeatable.
    #[usage(short = 'e', long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct CreateArgs {
    /// Profile name (fedora, cachy) or full image reference.
    #[usage(arg, required_unless("--import"))]
    pub image: Option<String>,
    /// Override the container name.
    #[usage(long, short)]
    pub name: Option<String>,
    /// Comma-separated list of packages to install (e.g. "fastfetch,btop").
    #[usage(long, short)]
    pub packages: Option<String>,
    /// Import a TOML file into profiles/ and create from it.
    #[usage(long, value_name = "PATH", conflicts("image"), value_hint = usage_rs::ValueHint::FilePath)]
    pub import: Option<PathBuf>,
    /// Skip starting the container after setup.
    #[usage(long)]
    pub no_start: bool,
    /// Open config in editor before creating (writes the file first when
    /// missing, re-reads it after the editor closes).
    #[usage(long)]
    pub edit: bool,
    /// Never prompt: derive the container name when `--name` is omitted.
    /// Without it, an unnamed raw-image create stops with a suggestion.
    #[usage(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct EditArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_edit_name)]
    pub name: Option<String>,
    /// After saving, rebuild the image if image config changed.
    #[usage(long)]
    pub rebuild: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct CloneArgs {
    /// Source container name.
    #[usage(arg, complete = complete_clone_name)]
    pub src: String,
    /// Destination container name.
    #[usage(arg, complete = complete_clone_name)]
    pub dst: String,
    /// Also copy the home directory contents.
    #[usage(long)]
    pub copy_home: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct InitArgs {
    /// Base image reference (e.g. "fedora:44") for a non-prebuilt container.
    /// If omitted, defaults to "fedora:44".
    #[usage(arg)]
    pub image: Option<String>,
    /// Container name (defaults to the image name).
    #[usage(long)]
    pub name: Option<String>,
    /// Run an interactive wizard to build the config.
    #[usage(long, short = 'i', conflicts("--profile"))]
    pub interactive: bool,
    /// Use a named profile (cachy, fedora, dev) as template.
    #[usage(long)]
    pub profile: Option<String>,
    /// Print the web Studio URL instead of offering to open it.
    #[usage(long)]
    pub print_url: bool,
    /// Build the config without writing it to disk (for testing).
    #[usage(long)]
    pub ephemeral: bool,
    /// Write `.podbox.toml` into the current directory (a project-local
    /// definition) instead of the profiles directory. Picks a base hint
    /// from repo markers (Cargo.toml, package.json, pyproject.toml) and
    /// adds `.podbox.local.toml` to `.git/info/exclude`.
    #[usage(long)]
    pub local: bool,
    /// Accept defaults without prompting (the non-interactive twin of
    /// `-i`): builds from `--profile` or `--base`/the positional image
    /// (default `fedora:44`), applies `--posture` when given, and writes
    /// the config. Pair with `--name` for a fixed name.
    #[usage(long)]
    pub yes: bool,
    /// Base image reference for `--yes`/`--answers` forms (same value as
    /// the positional image; giving both must agree).
    #[usage(long)]
    pub base: Option<String>,
    /// Wizard posture preset to apply without prompting:
    /// `isolated`, `desktop`, `dev`, or `custom` (no overlay). Posture
    /// is a wizard-time preset, never written as a config key.
    #[usage(long)]
    pub posture: Option<String>,
    /// Answers file: a podbox config TOML fragment (same tables as a
    /// profile) merged over the `--profile`/embedded base, then written
    /// without prompting. Scalars override, lists union.
    #[usage(long, value_name = "FILE", value_hint = usage_rs::ValueHint::FilePath)]
    pub answers: Option<PathBuf>,
    /// Import a config from a Studio share URL (`#c=` payload) and write
    /// it as a named profile without opening the browser.
    #[usage(long = "from-link", value_name = "URL")]
    pub from_link: Option<String>,
    /// Import a config from a bare Studio `#c=` hash payload.
    #[usage(long = "from-studio-hash", value_name = "HASH")]
    pub from_studio_hash: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct TrustArgs {
    /// Project directory or `.podbox.toml` to trust (default: the project
    /// enclosing the current directory).
    #[usage(arg, value_hint = usage_rs::ValueHint::AnyPath)]
    pub path: Option<PathBuf>,
    /// List every trusted project path and its surface hash.
    #[usage(long, conflicts("--revoke"))]
    pub list: bool,
    /// Remove trust for PATH (or the enclosing project when omitted).
    #[usage(long)]
    pub revoke: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct UpArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_up_name)]
    pub name: Option<String>,
    /// Stop before entering the shell.
    #[usage(long)]
    pub no_enter: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct DownArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_down_name)]
    pub name: Option<String>,
    /// Also remove the container (and its project registry entry).
    #[usage(long)]
    pub rm: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct UpdateArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_update_name)]
    pub name: Option<String>,
    /// Skip restart after update.
    #[usage(long)]
    pub no_restart: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct PullArgs {
    /// Distro shorthand or full image reference.
    #[usage(arg)]
    pub image: Option<String>,
}

container_completers! {
    complete_build_name => BuildArgs,
    complete_enable_name => EnableArgs,
    complete_disable_name => DisableArgs,
    complete_start_name => StartArgs,
    complete_stop_name => StopArgs,
    complete_restart_name => RestartArgs,
    complete_remove_name => RemoveArgs,
    complete_enter_name => EnterArgs,
    complete_edit_name => EditArgs,
    complete_update_name => UpdateArgs,
    complete_clone_name => CloneArgs,
    complete_up_name => UpArgs,
    complete_down_name => DownArgs,
}
