use std::path::PathBuf;

use usage_rs::Args;
use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;

use crate::cli::{PublishFormat, StreamFormat, TextJson};

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct InternalStdinWatchdogArgs {
    /// PID of the process to terminate when stdin hangs up.
    pub parent_pid: u32,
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
#[usage(effect = "read")]
pub struct FindDefinitionArgs {
    /// Container name (overrides auto-detection / active context).
    #[usage(arg, complete = complete_find_definition_name)]
    pub name: Option<String>,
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

container_completers! {
    complete_status_name => StatusArgs,
    complete_logs_name => LogsArgs,
    complete_stats_name => StatsArgs,
    complete_debug_name => DebugArgs,
    complete_top_name => TopArgs,
    complete_inspect_name => InspectArgs,
    complete_diff_name => DiffArgs,
    complete_find_definition_name => FindDefinitionArgs,
    complete_history_name => HistoryArgs,
    complete_watch_name => WatchArgs,
}
