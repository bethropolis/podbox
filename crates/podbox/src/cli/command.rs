//! The `podbox` command tree: typed Usage-RS command and argument
//! declarations shared by parsing, help, completions, and the KDL spec.

use std::path::PathBuf;

use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;
use usage_rs::{Args, Subcommands, ValueEnum};

use super::{PublishFormat, Shell, StreamFormat, TextJson};

#[derive(Debug, Subcommands)]
// Every command's typed argument payload is intentionally inline here; boxing
// one variant would obscure the declaration surface for no runtime benefit.
pub enum Command {
    /// Manage persistent shared cache volumes.
    #[usage(
        display_order = 60,
        example("podbox cache list"),
        example("podbox cache prune --yes")
    )]
    Cache(CacheArgs),

    /// Internal stdin watchdog for interactive sessions. Not for direct use.
    #[usage(hide, example("podbox internal-stdin-watchdog 4242"))]
    InternalStdinWatchdog(InternalStdinWatchdogArgs),

    /// Build the container image from the definition.
    #[usage(
        display_order = 31,
        example("podbox build"),
        example("podbox build dev --rebuild"),
        example("podbox build dev --output ndjson")
    )]
    Build(BuildArgs),

    /// Install Quadlet systemd files and enable the container.
    #[usage(
        display_order = 32,
        example("podbox enable"),
        example("podbox enable dev"),
        example("podbox enable dev --yes")
    )]
    Enable(EnableArgs),

    /// Disable and remove Quadlet systemd files.
    #[usage(
        display_order = 33,
        example("podbox disable"),
        example("podbox disable dev"),
        example("podbox disable dev --force")
    )]
    Disable(DisableArgs),

    /// Start the container.
    #[usage(
        display_order = 23,
        example("podbox start"),
        example("podbox start dev"),
        example("podbox start dev --timeout 60")
    )]
    Start(StartArgs),

    /// Stop the container.
    #[usage(
        display_order = 24,
        example("podbox stop"),
        example("podbox stop dev"),
        example("podbox stop --all")
    )]
    Stop(StopArgs),

    /// Restart the container (systemd unit, or `podman restart` without one).
    #[usage(
        display_order = 25,
        example("podbox restart"),
        example("podbox restart dev")
    )]
    Restart(RestartArgs),

    /// Execute a command in the container.
    #[usage(
        display_order = 21,
        example("podbox exec -C dev -- htop"),
        example("podbox exec dev htop   # leading name is promoted when dev is a managed config"),
        example("podbox exec -C dev -e DEBUG=1 -- ./run.sh")
    )]
    Exec(ExecArgs),

    /// Run a GUI application in the container (detached).
    #[usage(
        display_order = 22,
        example("podbox run -C dev firefox"),
        example(
            "podbox run dev firefox   # leading name is promoted when dev is a managed config"
        ),
        example("podbox run -C dev gedit ~/notes.txt"),
        example("podbox run -C dev firefox -- --new-window")
    )]
    Run(RunArgs),

    /// Show container status.
    #[usage(
        display_order = 26,
        example("podbox status"),
        example("podbox status dev"),
        example("podbox status --output json")
    )]
    Status(StatusArgs),

    /// Show container logs.
    #[usage(
        display_order = 40,
        example("podbox logs"),
        example("podbox logs dev --follow"),
        example("podbox logs dev --tail 200 --since 1h")
    )]
    Logs(LogsArgs),

    /// Export a .desktop app or binary shim to the host.
    #[usage(
        display_order = 53,
        example("podbox export app firefox"),
        example("podbox export bin rg"),
        example("podbox export list")
    )]
    Export(ExportArgs),

    /// Show resource usage for the container (wraps podman stats).
    #[usage(
        display_order = 42,
        example("podbox stats"),
        example("podbox stats dev --no-stream"),
        example("podbox stats --output json"),
        example("podbox stats --watch --interval 1s"),
        example("podbox stats dev --output ndjson")
    )]
    Stats(StatsArgs),

    /// Collect a redacted evidence dump for a bug report.
    #[usage(
        display_order = 44,
        example("podbox debug"),
        example("podbox debug dev"),
        example("podbox debug dev --bundle podbox-debug.tar.gz"),
        example("podbox debug last"),
        example("podbox debug --output json")
    )]
    Debug(DebugArgs),

    /// Show host-side audit events from the journal (podbox-host).
    #[usage(
        display_order = 48,
        example("podbox events"),
        example("podbox events --follow"),
        example("podbox events --since today")
    )]
    Events(EventsArgs),

    /// Show processes running in the container (podman top passthrough).
    #[usage(display_order = 49, example("podbox top dev"))]
    Top(TopArgs),

    /// Remove the container.
    #[usage(
        alias = "rm",
        display_order = 60,
        example("podbox remove"),
        example("podbox rm dev --force"),
        example("podbox remove dev --home --remove-config"),
        example("podbox remove --stale")
    )]
    Remove(RemoveArgs),

    /// Inspect container configuration, generated Quadlet, or computed environment.
    #[usage(
        display_order = 41,
        example("podbox inspect"),
        example("podbox inspect dev --toml"),
        example("podbox inspect dev --quadlet"),
        example("podbox inspect dev --env --output json")
    )]
    Inspect(InspectArgs),

    /// Run the host socket server (socket-activated by systemd).
    #[usage(hide, example("podbox serve dev"))]
    Serve(ServeArgs),

    /// Run the Wayland firewall proxy (systemd companion service).
    #[usage(hide, example("podbox compositor dev"))]
    Compositor(CompositorArgs),

    /// Open an interactive shell in the container.
    #[usage(
        alias = "shell",
        display_order = 20,
        example("podbox enter"),
        example("podbox enter dev"),
        example("podbox enter dev --here"),
        example("podbox enter dev -e TERM=xterm-256color")
    )]
    Enter(EnterArgs),

    /// Create and start a container from a profile, image, or imported TOML in one step.
    ///
    /// An on-disk `profiles/<name>.toml` always wins over a bundled profile
    /// of the same name.
    #[usage(
        display_order = 10,
        example("podbox create fedora"),
        example("podbox create fedora --name work"),
        example("podbox create fedora --packages fastfetch,btop"),
        example("podbox create --import ~/env.toml"),
        example("podbox create ghcr.io/bethropolis/podbox:fedora-latest")
    )]
    Create(CreateArgs),

    /// Open the container config in your preferred editor.
    #[usage(
        display_order = 30,
        example("podbox edit"),
        example("podbox edit dev"),
        example("podbox edit dev --rebuild")
    )]
    Edit(EditArgs),

    /// List all managed containers.
    #[usage(
        alias = "ls",
        display_order = 25,
        example("podbox list"),
        example("podbox ls --output json")
    )]
    List(ListArgs),

    /// Show podbox/podman versions and client-contract capabilities.
    #[usage(
        display_order = 27,
        example("podbox info"),
        example("podbox info --output json")
    )]
    Info(InfoArgs),

    /// Clone an existing container config to a new name.
    #[usage(
        display_order = 50,
        example("podbox clone dev dev-copy"),
        example("podbox clone dev dev-copy --copy-home")
    )]
    Clone(CloneArgs),

    /// Initialize a new container config.
    #[usage(
        display_order = 11,
        example("podbox init"),
        example("podbox init fedora:44 --name dev"),
        example("podbox init --interactive"),
        example("podbox init --interactive --ephemeral --print-url"),
        example("podbox init --interactive --print-url"),
        example("podbox init --profile cachy")
    )]
    Init(InitArgs),

    /// Pull the latest image and restart the container.
    #[usage(
        display_order = 34,
        example("podbox update"),
        example("podbox update dev"),
        example("podbox update dev --no-restart")
    )]
    Update(UpdateArgs),

    /// Pull a prebuilt image without building.
    #[usage(
        display_order = 35,
        example("podbox pull"),
        example("podbox pull fedora"),
        example("podbox pull ghcr.io/bethropolis/podbox:fedora-latest")
    )]
    Pull(PullArgs),

    /// Manage container profiles.
    #[usage(
        display_order = 12,
        example("podbox profile list"),
        example("podbox profile show fedora"),
        example("podbox profile export fedora --output fedora.toml"),
        example("podbox profile import ~/my-profile.toml --name mine")
    )]
    Profile(ProfileArgs),

    /// Provision or inspect configured dotfiles.
    #[usage(
        example("podbox dotfiles status"),
        example("podbox dotfiles sync"),
        example("podbox dotfiles sync dev")
    )]
    Dotfiles(DotfilesArgs),

    /// Run one-shot guest provisioning steps.
    #[usage(
        example("podbox provision status"),
        example("podbox provision sync"),
        example("podbox provision sync dev --step packages --force")
    )]
    Provision(ProvisionArgs),

    /// Run diagnostic checks.
    #[usage(
        display_order = 43,
        example("podbox doctor"),
        example("podbox doctor dev --fix --yes"),
        example("podbox doctor --output json")
    )]
    Doctor(DoctorArgs),

    /// Generate shell completions.
    #[usage(
        display_order = 80,
        example("podbox completions bash"),
        example("podbox completions zsh"),
        example("podbox completions fish --abbrs")
    )]
    Completions(CompletionsArgs),

    /// Compare declared packages against the running container.
    #[usage(
        display_order = 36,
        example("podbox diff"),
        example("podbox diff dev"),
        example("podbox diff dev --apply")
    )]
    Diff(DiffArgs),

    /// Snapshot the current container state as a tagged image.
    #[usage(
        display_order = 51,
        example("podbox snapshot create"),
        example("podbox snapshot list"),
        example("podbox snapshot prune --keep 3")
    )]
    Snapshot(SnapshotArgs),

    /// Restore a container from a snapshot.
    #[usage(
        display_order = 52,
        example("podbox restore pre-upgrade"),
        example("podbox restore pre-upgrade dev")
    )]
    Restore(RestoreArgs),

    /// Roll back to the image captured before the last update or rebuild.
    #[usage(
        display_order = 52,
        example("podbox rollback"),
        example("podbox rollback dev")
    )]
    Rollback(RollbackArgs),

    /// Set or show active context.
    #[usage(
        display_order = 70,
        example("podbox use"),
        example("podbox use dev"),
        example("podbox use --clear")
    )]
    Use(UseArgs),

    /// Find the definition file that would be used.
    #[usage(
        display_order = 44,
        example("podbox find-definition"),
        example("podbox find-definition dev")
    )]
    FindDefinition(FindDefinitionArgs),

    /// Guided repair for a container that won't start.
    #[usage(
        display_order = 45,
        example("podbox recover"),
        example("podbox recover dev --yes")
    )]
    Recover(RecoverArgs),

    /// Show the recent lifecycle action history.
    #[usage(
        display_order = 46,
        example("podbox history"),
        example("podbox history dev --limit 100"),
        example("podbox history --output json")
    )]
    History(HistoryArgs),

    /// Stream container status changes as newline-delimited JSON.
    ///
    /// Runs in the foreground: prints the current state once, then one line
    /// per change until stopped. Nothing runs in the background, so the
    /// no-daemon promise holds — the client owns the child process.
    #[usage(
        display_order = 47,
        example("podbox watch"),
        example("podbox watch dev"),
        example("podbox watch --output text")
    )]
    Watch(WatchArgs),

    /// Translate a path between host and container.
    #[usage(
        display_order = 81,
        example("podbox translate-path --to-container /home/me/notes"),
        example("podbox translate-path --to-host /home/me/notes")
    )]
    TranslatePath(TranslatePathArgs),

    /// Migrate legacy config files from ~/.config/podbox/ to ~/.config/podbox/profiles/
    #[usage(
        display_order = 75,
        example("podbox migrate"),
        example("podbox migrate --force")
    )]
    Migrate(MigrateArgs),

    /// Build prebuilt OCI images from a manifest.
    ///
    /// Reads `images.toml` (or discovers `envs/*.toml` / `podbox.toml`),
    /// builds each selected image, tags it, and pushes only with `--push`.
    /// Images whose inputs have not changed are skipped.
    #[usage(
        display_order = 65,
        example("podbox publish"),
        example("podbox publish fedora-dev"),
        example("podbox publish --list"),
        example("podbox publish --push --output ndjson")
    )]
    Publish(PublishArgs),

    /// Trust a project definition's risk surface (direnv-style).
    ///
    /// Without arguments, trusts the `.podbox.toml` enclosing the current
    /// directory. `--list` shows every trusted path; `--revoke [PATH]`
    /// removes trust again.
    #[usage(
        display_order = 72,
        example("podbox trust"),
        example("podbox trust ~/work/repo"),
        example("podbox trust --list"),
        example("podbox trust --revoke")
    )]
    Trust(TrustArgs),

    /// Bring the project (or named) container up: build if stale, start, enter.
    ///
    /// With no name, the project `.podbox.toml` enclosing the current
    /// directory is used (and must be trusted first — see `podbox trust`).
    #[usage(
        display_order = 22,
        example("podbox up"),
        example("podbox up --no-enter"),
        example("podbox up dev")
    )]
    Up(UpArgs),

    /// Stop the project (or named) container; `--rm` also removes it.
    #[usage(
        display_order = 24,
        example("podbox down"),
        example("podbox down --rm"),
        example("podbox down dev")
    )]
    Down(DownArgs),

    /// Read and change container configuration without hand-editing TOML.
    #[usage(
        display_order = 76,
        example("podbox config get container.memory"),
        example("podbox config set container.memory 4g"),
        example("podbox config validate")
    )]
    Config(ConfigArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct CacheArgs {
    #[usage(subcommand)]
    pub cache_cmd: CacheCommand,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct InternalStdinWatchdogArgs {
    /// PID of the process to terminate when stdin hangs up.
    pub parent_pid: u32,
}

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
#[usage(effect = "write", args_override_self = false)]
pub struct ExecArgs {
    /// Run as root inside the container (omit -u flag).
    #[usage(long)]
    pub root: bool,
    /// Set an environment variable in the container (KEY=VALUE). Repeatable.
    #[usage(short = 'e', long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
    /// Use the current directory when it is already shared with the container.
    #[usage(long)]
    pub here: bool,
    /// Command and arguments to execute.
    #[usage(arg, required, double_dash = "automatic", value_hint = usage_rs::ValueHint::CommandWithArguments)]
    pub args: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(effect = "write", args_override_self = false)]
pub struct RunArgs {
    /// Application to run.
    #[usage(arg, value_hint = usage_rs::ValueHint::CommandString)]
    pub app: String,
    /// Set an environment variable in the container (KEY=VALUE). Repeatable.
    #[usage(short = 'e', long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
    /// Additional arguments for the application.
    #[usage(arg, trailing_var_arg, value_hint = usage_rs::ValueHint::AnyPath)]
    pub app_args: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct StatusArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_status_name)]
    pub name: Option<String>,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct LogsArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_logs_name)]
    pub name: Option<String>,
    /// Follow log output.
    #[usage(short, long)]
    pub follow: bool,
    /// Number of lines to show from the end (default: 50).
    #[usage(short, long)]
    pub tail: Option<u32>,
    /// Show logs since this duration (e.g. "5m", "1h", "2024-01-01").
    #[usage(long)]
    pub since: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ExportArgs {
    #[usage(subcommand)]
    pub export_cmd: ExportCommand,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct StatsArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_stats_name)]
    pub name: Option<String>,
    /// Only show one snapshot, don't stream (accepted for compatibility;
    /// stats is one-shot unless `--watch` is given).
    #[usage(long)]
    pub no_stream: bool,
    /// Refresh the table repeatedly until Ctrl-C (text mode redraws in
    /// place; json/ndjson emit one sample per line per tick).
    #[usage(long)]
    pub watch: bool,
    /// Seconds between samples in `--watch` mode (e.g. `1s`, `500ms`,
    /// or a bare number of seconds). Default: `1s`.
    #[usage(long, value_name = "INTERVAL")]
    pub interval: Option<String>,
    /// Also append every sample (ndjson) to this file while the command
    /// runs. Nothing is kept after the command exits.
    #[usage(long, value_name = "FILE", value_hint = usage_rs::ValueHint::FilePath)]
    pub record: Option<PathBuf>,
    /// Output format (text, json, or ndjson; ndjson is one sample per line).
    #[usage(long, value_enum, default = "text")]
    pub output: PublishFormat,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct DebugArgs {
    /// Container name (overrides auto-detection / active context).
    /// The special name `last` prints the captured `last-error.log`
    /// instead of collecting sections.
    #[usage(arg, complete = complete_debug_name)]
    pub name: Option<String>,
    /// Write a redacted `tar.gz` evidence bundle to FILE instead of
    /// printing the summary.
    #[usage(long, value_name = "FILE", value_hint = usage_rs::ValueHint::FilePath)]
    pub bundle: Option<PathBuf>,
    /// Only collect these sections (repeatable or comma-separated):
    /// versions, cgroup, subuid, config, units, state, inspect,
    /// socket, journal, exposure, env, last-error.
    #[usage(long = "only", value_name = "SECTION")]
    pub only: Vec<String>,
    /// Skip these sections (repeatable or comma-separated).
    #[usage(long = "skip", value_name = "SECTION")]
    pub skip: Vec<String>,
    /// Keep home-directory paths verbatim instead of collapsing them
    /// to `~` in the redacted output.
    #[usage(long = "no-redact-paths")]
    pub no_redact_paths: bool,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct EventsArgs {
    /// Follow new audit events as they arrive (`-f`).
    #[usage(short, long)]
    pub follow: bool,
    /// Only show events since this time (`today`, `1h ago`, a date, … —
    /// whatever `journalctl --since` accepts).
    #[usage(long)]
    pub since: Option<String>,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct TopArgs {
    /// Container name whose processes to show.
    #[usage(arg, complete = complete_top_name)]
    pub name: String,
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
#[usage(effect = "read")]
pub struct InspectArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_inspect_name)]
    pub name: Option<String>,
    /// Show the resolved TOML config.
    // Spelled `--toml` rather than `--config` so the global
    // `--config <PATH>` override stays reachable on this subcommand.
    #[usage(long)]
    pub toml: bool,
    /// Show the generated Quadlet (.container file).
    #[usage(long)]
    pub quadlet: bool,
    /// Show the computed environment variables.
    #[usage(long)]
    pub env: bool,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ServeArgs {
    /// Container name to serve.
    pub name: String,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct CompositorArgs {
    /// Container name to proxy.
    pub name: String,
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
#[usage(effect = "read", args_override_self = false)]
pub struct ListArgs {
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
    /// Add a resource-usage column (one sampling pass over the running
    /// boxes; json gains an additive `stats` object per running row).
    #[usage(long)]
    pub stats: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct InfoArgs {
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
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

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ProfileArgs {
    #[usage(subcommand)]
    pub profile_cmd: ProfileCommand,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct DotfilesArgs {
    #[usage(subcommand)]
    pub dotfiles_cmd: DotfilesCommand,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ProvisionArgs {
    #[usage(subcommand)]
    pub provision_cmd: ProvisionCommand,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct DoctorArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_doctor_name)]
    pub name: Option<String>,
    /// Auto-fix common issues (e.g. corrupted Wayland socket ownership).
    #[usage(long, effect = "write")]
    pub fix: bool,
    /// Apply `--fix` actions without prompting.
    #[usage(long, requires("--fix"))]
    pub yes: bool,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct CompletionsArgs {
    /// Shell to generate completions for.
    #[usage(value_enum)]
    pub shell: Shell,
    /// Also print daily-driver `abbr` shorthand (fish only).
    #[usage(long)]
    pub abbrs: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct DiffArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_diff_name)]
    pub name: Option<String>,
    /// Update the config TOML's install list to match the container.
    #[usage(long, effect = "write")]
    pub apply: bool,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct SnapshotArgs {
    #[usage(subcommand)]
    pub snapshot_cmd: SnapshotCommand,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct RestoreArgs {
    /// Tag of the snapshot to restore.
    pub tag: String,
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_restore_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct RollbackArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_rollback_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct UseArgs {
    /// Container name to set as active (omit to show current context).
    #[usage(arg, complete = complete_use_name)]
    pub name: Option<String>,
    /// Clear the active context.
    #[usage(long, conflicts("name"))]
    pub clear: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read")]
pub struct FindDefinitionArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_find_definition_name)]
    pub name: Option<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct RecoverArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_recover_name)]
    pub name: Option<String>,
    /// Run every step without prompting.
    #[usage(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct HistoryArgs {
    /// Container name filter (leave empty for all containers).
    #[usage(arg, complete = complete_history_name)]
    pub name: Option<String>,
    /// Maximum number of entries to show (0 = no limit).
    #[usage(long, default = "25")]
    pub limit: usize,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct WatchArgs {
    /// Container name to watch (default: all managed containers).
    #[usage(arg, complete = complete_watch_name)]
    pub name: Option<String>,
    /// Seconds between polls.
    #[usage(long, default = "2")]
    pub interval: u64,
    /// Output format (ndjson or text).
    #[usage(long, value_enum, default = "ndjson")]
    pub output: StreamFormat,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "read", group("direction", required))]
pub struct TranslatePathArgs {
    /// Translate a host path into the container.
    #[usage(long, group = "direction")]
    pub to_container: bool,
    /// Translate a container path onto the host.
    #[usage(long, group = "direction")]
    pub to_host: bool,
    /// Path to translate.
    #[usage(arg, value_hint = usage_rs::ValueHint::AnyPath)]
    pub path: String,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct MigrateArgs {
    /// Overwrite files in target profiles/ directory if they exist.
    #[usage(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
#[usage(effect = "write", args_override_self = false)]
pub struct PublishArgs {
    /// Image keys to publish (from the manifest). Omit to publish all.
    pub keys: Vec<String>,
    /// Use this manifest (default: discovery).
    #[usage(long, help_heading = "Manifest", value_hint = usage_rs::ValueHint::FilePath)]
    pub manifest: Option<PathBuf>,
    /// Repo root; manifest and config paths resolve from here.
    #[usage(long, default = ".", help_heading = "Manifest", value_hint = usage_rs::ValueHint::DirPath)]
    pub dir: PathBuf,
    /// Registry host (default: ghcr.io, or the manifest's `registry`).
    #[usage(long, help_heading = "Manifest")]
    pub registry: Option<String>,
    /// Name of the generated build file in the context (default:
    /// `Containerfile`). Overrides `images.toml`.
    #[usage(long, help_heading = "Manifest")]
    pub containerfile: Option<String>,
    /// Push results to the registry (default: safe `--no-push`).
    #[usage(long, help_heading = "Build")]
    pub push: bool,
    /// Do not push (default).
    #[usage(long, conflicts("--push"), help_heading = "Build")]
    pub no_push: bool,
    /// Ignore the up-to-date shortcut and rebuild everything.
    #[usage(long, help_heading = "Build")]
    pub force: bool,
    /// Print the plan only. No network, no build, no registry reads.
    // The conflict with global --dry-run is enforced post-parse: Usage
    // cannot express a relation that crosses the flattened global boundary.
    #[usage(long, help_heading = "Build")]
    pub list: bool,
    /// Build engine: `buildx` or `podman`.
    #[usage(long, value_enum, help_heading = "Build")]
    pub engine: Option<PublishEngine>,
    /// Fill the context from `GITHUB_*` variables.
    #[usage(long, help_heading = "CI context")]
    pub ci: Option<String>,
    /// Registry owner (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub owner: Option<String>,
    /// Registry repo (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub repo: Option<String>,
    /// Commit SHA (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub sha: Option<String>,
    /// Ref name (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub ref_name: Option<String>,
    /// Ref type: `branch` or `tag` (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub ref_type: Option<String>,
    /// Event name (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub event: Option<String>,
    /// Default branch (overrides `--ci github`).
    #[usage(long, help_heading = "CI context")]
    pub default_branch: Option<String>,
    /// Output format (text, json, or ndjson).
    #[usage(long, value_enum, default = "text", help_heading = "Output")]
    pub output: PublishFormat,
}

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

#[derive(Debug, Subcommands)]
pub enum ExportCommand {
    /// Export a .desktop application.
    #[usage(
        example("podbox export app firefox"),
        example("podbox export app --all")
    )]
    App(ExportAppArgs),
    /// Export a binary shim.
    #[usage(example("podbox export bin rg"), example("podbox export bin --all"))]
    Bin(ExportBinArgs),
    /// Remove all exports for the container.
    #[usage(effect = "destructive", example("podbox export clean"))]
    Clean,
    /// Remove one exported app or bin shim from the host.
    #[usage(
        example("podbox export remove app firefox"),
        example("podbox export remove bin rg")
    )]
    Remove(ExportRemoveArgs),
    /// List apps and bins exported to the host for the container.
    #[usage(example("podbox export list --output json"))]
    List(ExportListArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct ExportAppArgs {
    /// Application name to export (omit with --all).
    pub name: Option<String>,
    /// Export all apps listed in the config.
    #[usage(long, conflicts("name"))]
    pub all: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct ExportBinArgs {
    /// Binary name to export (omit with --all).
    pub name: Option<String>,
    /// Export all bins listed in the config.
    #[usage(long, conflicts("name"))]
    pub all: bool,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct ExportRemoveArgs {
    /// Whether to remove an app launcher or a bin shim.
    #[usage(value_enum)]
    pub target: ExportTarget,
    /// Exported item name (the app id or bin name).
    pub item: String,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct ExportListArgs {
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportTarget {
    /// A `.desktop` application launcher.
    App,
    /// A binary shim.
    Bin,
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

#[derive(Debug, Subcommands)]
pub enum SnapshotCommand {
    /// Take a snapshot of the current container state.
    #[usage(
        example("podbox snapshot create"),
        example("podbox snapshot create dev --tag before-upgrade")
    )]
    Create(SnapshotCreateArgs),
    /// List snapshots for a container.
    #[usage(
        example("podbox snapshot list"),
        example("podbox snapshot list dev --output json")
    )]
    List(SnapshotListArgs),
    /// Prune old snapshots, keeping the newest N.
    #[usage(
        example("podbox snapshot prune"),
        example("podbox snapshot prune dev --keep 3 --yes")
    )]
    Prune(SnapshotPruneArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "write")]
pub struct SnapshotCreateArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_snapshot_create_name)]
    pub name: Option<String>,
    /// Snapshot tag (defaults to timestamp).
    #[usage(long, short)]
    pub tag: Option<String>,
}

#[derive(Debug, Args)]
#[usage(effect = "read", args_override_self = false)]
pub struct SnapshotListArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_snapshot_list_name)]
    pub name: Option<String>,
    /// Output format (text or json).
    #[usage(long, value_enum, default = "text")]
    pub output: TextJson,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
#[usage(effect = "destructive")]
pub struct SnapshotPruneArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_snapshot_prune_name)]
    pub name: Option<String>,
    /// Number of snapshots to keep (default: 5).
    #[usage(long, default = "5")]
    pub keep: usize,
    /// Skip the confirmation prompt.
    #[usage(long)]
    pub yes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PublishEngine {
    /// Docker Buildx (CI default; registry cache).
    Buildx,
    /// Podman (local default).
    Podman,
}

macro_rules! container_completers {
    ($($function:ident => $args:ty),+ $(,)?) => {
        $(
            fn $function(
                _partial: &<$args as CommandArgs>::Partial,
                _ctx: &CompleteCtx<'_>,
            ) -> Vec<Candidate<'static>> {
                crate::cli::completion::managed_container_names()
            }
        )+
    };
}

container_completers! {
    complete_build_name => BuildArgs,
    complete_enable_name => EnableArgs,
    complete_disable_name => DisableArgs,
    complete_start_name => StartArgs,
    complete_stop_name => StopArgs,
    complete_restart_name => RestartArgs,
    complete_status_name => StatusArgs,
    complete_logs_name => LogsArgs,
    complete_stats_name => StatsArgs,
    complete_debug_name => DebugArgs,
    complete_top_name => TopArgs,
    complete_remove_name => RemoveArgs,
    complete_inspect_name => InspectArgs,
    complete_enter_name => EnterArgs,
    complete_edit_name => EditArgs,
    complete_update_name => UpdateArgs,
    complete_clone_name => CloneArgs,
    complete_doctor_name => DoctorArgs,
    complete_diff_name => DiffArgs,
    complete_restore_name => RestoreArgs,
    complete_rollback_name => RollbackArgs,
    complete_use_name => UseArgs,
    complete_find_definition_name => FindDefinitionArgs,
    complete_recover_name => RecoverArgs,
    complete_history_name => HistoryArgs,
    complete_watch_name => WatchArgs,
    complete_config_validate_name => ConfigValidateArgs,
    complete_dotfiles_sync_name => DotfilesSyncArgs,
    complete_dotfiles_status_name => DotfilesStatusArgs,
    complete_provision_sync_name => ProvisionSyncArgs,
    complete_provision_status_name => ProvisionStatusArgs,
    complete_snapshot_create_name => SnapshotCreateArgs,
    complete_snapshot_list_name => SnapshotListArgs,
    complete_snapshot_prune_name => SnapshotPruneArgs,
    complete_up_name => UpArgs,
    complete_down_name => DownArgs,
}
