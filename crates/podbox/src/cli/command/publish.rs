use std::path::PathBuf;

use usage_rs::{Args, Subcommands, ValueEnum};

use crate::cli::{PublishFormat, TextJson};

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct ExportArgs {
    #[usage(subcommand)]
    pub export_cmd: ExportCommand,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PublishEngine {
    /// Docker Buildx (CI default; registry cache).
    Buildx,
    /// Podman (local default).
    Podman,
}
