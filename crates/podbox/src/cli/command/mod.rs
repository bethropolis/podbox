//! The `podbox` command tree: typed Usage-RS command and argument
//! declarations shared by parsing, help, completions, and the KDL spec.

use usage_rs::Subcommands;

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

mod config;
mod lifecycle;
mod misc;
mod publish;
mod runtime;

pub use self::config::{
    CacheArgs, CacheCommand, CachePruneArgs, ConfigArgs, ConfigCommand, ConfigGetArgs,
    ConfigSetArgs, ConfigValidateArgs, DotfilesArgs, DotfilesCommand, DotfilesStatusArgs,
    DotfilesSyncArgs, ProfileArgs, ProfileCommand, ProfileExportArgs, ProfileImportArgs,
    ProfileShowArgs, ProvisionArgs, ProvisionCommand, ProvisionStatusArgs, ProvisionSyncArgs,
};
pub use self::lifecycle::{
    BuildArgs, CloneArgs, CreateArgs, DisableArgs, DownArgs, EditArgs, EnableArgs, EnterArgs,
    InitArgs, PullArgs, RemoveArgs, RestartArgs, StartArgs, StopArgs, TrustArgs, UpArgs,
    UpdateArgs,
};
pub use self::misc::{
    CompletionsArgs, DoctorArgs, RecoverArgs, RestoreArgs, RollbackArgs, SnapshotArgs,
    SnapshotCommand, SnapshotCreateArgs, SnapshotListArgs, SnapshotPruneArgs, UseArgs,
};
pub use self::publish::{
    ExportAppArgs, ExportArgs, ExportBinArgs, ExportCommand, ExportListArgs, ExportRemoveArgs,
    ExportTarget, MigrateArgs, PublishArgs, PublishEngine,
};
pub use self::runtime::{
    CompositorArgs, DebugArgs, DiffArgs, EventsArgs, ExecArgs, FindDefinitionArgs, HistoryArgs,
    InfoArgs, InspectArgs, InternalStdinWatchdogArgs, ListArgs, LogsArgs, RunArgs, ServeArgs,
    StatsArgs, StatusArgs, TopArgs, TranslatePathArgs, WatchArgs,
};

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
