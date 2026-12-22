use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;
use usage_rs::{Args, Subcommands};

use crate::cli::{Shell, TextJson};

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
#[usage(args_override_self = false)]
pub struct SnapshotArgs {
    #[usage(subcommand)]
    pub snapshot_cmd: SnapshotCommand,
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
#[usage(effect = "write")]
pub struct RecoverArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_recover_name)]
    pub name: Option<String>,
    /// Run every step without prompting.
    #[usage(long)]
    pub yes: bool,
}

container_completers! {
    complete_doctor_name => DoctorArgs,
    complete_restore_name => RestoreArgs,
    complete_rollback_name => RollbackArgs,
    complete_use_name => UseArgs,
    complete_recover_name => RecoverArgs,
    complete_snapshot_create_name => SnapshotCreateArgs,
    complete_snapshot_list_name => SnapshotListArgs,
    complete_snapshot_prune_name => SnapshotPruneArgs,
}
