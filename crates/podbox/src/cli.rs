use std::path::PathBuf;

use usage_rs::complete::{Candidate, CompleteCtx};
use usage_rs::spec::CommandArgs;
use usage_rs::{Args, Cli as UsageCli, ValueEnum};

#[derive(Debug, UsageCli)]
#[usage(
    bin = "podbox",
    version = env!("CARGO_PKG_VERSION"),
    long_version = concat!(
        env!("CARGO_PKG_VERSION"),
        " (build ",
        env!("PODBOX_BUILD"),
        ")\nembedded guest: ",
        env!("PODBOX_GUEST_KIND"),
        " (`podbox info` for the full contract report)",
    ),
    about = "Podman-native container environment manager",
    after_help = "Common workflow:\n  \
        podbox create <profile>   Create and start a prebuilt environment\n  \
        podbox enter              Open a shell in the active container\n  \
        podbox list               Show managed containers\n  \
        podbox doctor             Diagnose host and container issues",
    unknown_flags = "error",
    completion,
    disable_help_subcommand,
    args_override_self = false
)]
pub struct Cli {
    #[usage(flatten)]
    pub global: GlobalArgs,

    #[usage(subcommand)]
    pub command: Command,
}

/// Global options, flattened into [`Cli`] so the `-C` value can use the
/// typed completion callback (the root `Cli` type itself does not implement
/// `CommandArgs`).
#[derive(Debug, Args)]
#[usage(args_override_self = false)]
pub struct GlobalArgs {
    /// Path to the definition TOML file.
    #[usage(long, short = 'c', global, help_heading = "Global options", value_hint = usage_rs::ValueHint::FilePath)]
    pub config: Option<PathBuf>,

    /// Print what would happen without executing.
    #[usage(long, global, help_heading = "Global options")]
    pub dry_run: bool,

    /// Container name to use for commands (overrides config file detection)
    #[usage(long, short = 'C', global, help_heading = "Global options", complete = complete_global_container)]
    pub container: Option<String>,

    /// Suppress progress output; errors and data are still printed.
    #[usage(long, global, help_heading = "Global options")]
    pub quiet: bool,

    /// Increase log verbosity (repeatable: -v debug, -vv trace).
    #[usage(long, short = 'v', count, global, help_heading = "Global options")]
    pub verbose: u8,

    /// Show raw error detail (alias of -v for error reporting).
    #[usage(long, global, help_heading = "Global options")]
    pub debug: bool,
}

fn complete_global_container(
    _partial: &<GlobalArgs as CommandArgs>::Partial,
    _ctx: &CompleteCtx<'_>,
) -> Vec<Candidate<'static>> {
    completion::managed_container_names()
}

pub mod command;
pub mod completion;

pub use command::{
    CacheCommand, Command, ConfigCommand, DotfilesCommand, ExportCommand, ExportTarget,
    ProfileCommand, ProvisionCommand, PublishEngine, SnapshotCommand, TrustArgs,
};

/// Catppuccin Macchiato-inspired semantic help colours. Usage still decides
/// whether the destination stream gets ANSI at all (`NO_COLOR`,
/// `CLICOLOR_FORCE`, TTY detection).
pub fn help_palette() -> usage_rs::help::Palette {
    usage_rs::help::Palette::DEFAULT
        .heading("bright-blue+bold")
        .command("magenta+bold")
        .option("cyan")
        .metavar("blue")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
    /// Newline-delimited JSON: one compact object per line, for streams
    /// (`watch`, `build`). Internal enum: each command declares the subset it
    /// accepts (`TextJson`, `StreamFormat`, `PublishFormat`) so help and
    /// validation stay accurate.
    Ndjson,
}

/// Single-document output: text or one JSON document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TextJson {
    Text,
    Json,
}

/// Streamed output: text or one compact JSON object per line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum StreamFormat {
    Text,
    Ndjson,
}

/// `publish` output: text, one JSON document, or an NDJSON event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PublishFormat {
    Text,
    Json,
    Ndjson,
}

impl From<TextJson> for OutputFormat {
    fn from(value: TextJson) -> Self {
        match value {
            TextJson::Text => Self::Text,
            TextJson::Json => Self::Json,
        }
    }
}

impl From<StreamFormat> for OutputFormat {
    fn from(value: StreamFormat) -> Self {
        match value {
            StreamFormat::Text => Self::Text,
            StreamFormat::Ndjson => Self::Ndjson,
        }
    }
}

impl From<PublishFormat> for OutputFormat {
    fn from(value: PublishFormat) -> Self {
        match value {
            PublishFormat::Text => Self::Text,
            PublishFormat::Json => Self::Json,
            PublishFormat::Ndjson => Self::Ndjson,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl From<Shell> for usage_rs::complete::Shell {
    fn from(value: Shell) -> Self {
        match value {
            Shell::Bash => Self::Bash,
            Shell::Zsh => Self::Zsh,
            Shell::Fish => Self::Fish,
        }
    }
}
