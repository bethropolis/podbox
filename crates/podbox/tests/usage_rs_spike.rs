#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Phase-1 spike for the Usage-RS 7.5.0 migration.
//!
//! This is deliberately independent of Podbox's production `Cli`. It pins
//! the parser and completion behaviours the migration needs before the
//! declarations are rewritten.

use std::path::PathBuf;

use usage_rs::complete::{Candidate, CandidateKind, CompleteCtx};
use usage_rs::spec::CommandArgs;
use usage_rs::{Args, Cli, Subcommands, ValueEnum};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Output {
    Text,
    Json,
}

const MANAGED: &[&str] = &["dev", "fedora", "firefox", "rust-dev"];

fn managed_names() -> Vec<Candidate<'static>> {
    MANAGED
        .iter()
        .map(|name| Candidate::new(*name).with_kind(CandidateKind::Command))
        .collect()
}

fn complete_root_container(
    _partial: &<RootArgs as CommandArgs>::Partial,
    _ctx: &CompleteCtx<'_>,
) -> Vec<Candidate<'static>> {
    managed_names()
}

fn complete_status_name(
    _partial: &<StatusArgs as CommandArgs>::Partial,
    _ctx: &CompleteCtx<'_>,
) -> Vec<Candidate<'static>> {
    managed_names()
}

fn complete_exec(
    _partial: &<ExecArgs as CommandArgs>::Partial,
    _ctx: &CompleteCtx<'_>,
) -> Vec<Candidate<'static>> {
    managed_names()
}

fn complete_run_app(
    _partial: &<RunArgs as CommandArgs>::Partial,
    _ctx: &CompleteCtx<'_>,
) -> Vec<Candidate<'static>> {
    managed_names()
}

#[derive(Debug, Cli)]
#[usage(
    bin = "podbox",
    version = "0.0.0",
    unknown_flags = "error",
    completion,
    args_override_self = false
)]
struct SpikeCli {
    #[usage(flatten)]
    global: RootArgs,

    #[usage(subcommand)]
    command: SpikeCommand,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct RootArgs {
    #[usage(long, short = 'c', global)]
    config: Option<PathBuf>,

    #[usage(long, short = 'C', global, complete = complete_root_container)]
    container: Option<String>,

    #[usage(long, global)]
    dry_run: bool,

    #[usage(long, short = 'v', count, global)]
    verbose: u8,
}

#[derive(Debug, Subcommands)]
enum SpikeCommand {
    Status(StatusArgs),
    Exec(ExecArgs),
    ExecHint(ExecHintArgs),
    Run(RunArgs),
    RunHint(RunHintArgs),
    Start(StartArgs),
    Loose(LooseArgs),
    Strict(StrictArgs),
    Cache(CacheArgs),
}

#[derive(Debug, Args)]
struct StatusArgs {
    #[usage(arg, complete = complete_status_name)]
    name: Option<String>,

    #[usage(long, default = "text", value_enum)]
    output: Output,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct ExecArgs {
    #[usage(long)]
    root: bool,

    #[usage(short = 'e', long = "env", value_name = "KEY=VALUE")]
    env: Vec<String>,

    #[usage(arg, required, double_dash = "automatic", complete = complete_exec)]
    args: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct ExecHintArgs {
    #[usage(long)]
    root: bool,

    #[usage(short = 'e', long = "env", value_name = "KEY=VALUE")]
    env: Vec<String>,

    #[usage(
        arg,
        required,
        double_dash = "automatic",
        value_hint = ValueHint::CommandWithArguments
    )]
    args: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct RunArgs {
    #[usage(arg, complete = complete_run_app)]
    app: String,

    #[usage(arg, trailing_var_arg, value_hint = ValueHint::AnyPath)]
    app_args: Vec<String>,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct RunHintArgs {
    #[usage(arg, value_hint = ValueHint::CommandString)]
    app: String,

    #[usage(arg, trailing_var_arg, value_hint = ValueHint::AnyPath)]
    app_args: Vec<String>,
}

#[derive(Debug, Args)]
struct StartArgs {
    #[usage(long, default = "30")]
    timeout: u64,
}

#[derive(Debug, Args)]
struct LooseArgs {
    #[usage(long, default = "1")]
    limit: u64,
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct StrictArgs {
    #[usage(long, default = "1")]
    limit: u64,
}

#[derive(Debug, Args)]
struct CacheArgs {
    #[usage(subcommand)]
    command: CacheCommand,
}

#[derive(Debug, Subcommands)]
enum CacheCommand {
    Prune(PruneArgs),
}

#[derive(Debug, Args)]
#[usage(args_override_self = false)]
struct PruneArgs {
    #[usage(long, default = "5")]
    keep: u64,
}

fn parse(args: &[&str]) -> Result<SpikeCli, String> {
    let words = usage_rs::test::argv(args);
    usage_rs::test::parse(SpikeCli::spec(), &words.words(), SpikeCli::parse_from)
}

#[test]
fn root_unknown_flags_error_but_globals_still_work_anywhere() {
    assert!(parse(&["--bogus"]).is_err());
    assert!(parse(&["status", "--bogus"]).is_err());

    let before = parse(&["-c", "a.toml", "-C", "dev", "--dry-run", "-vv", "status"]).unwrap();
    let after = parse(&["status", "-c", "a.toml", "-C", "dev", "--dry-run", "-vv"]).unwrap();
    for cli in [before, after] {
        assert_eq!(cli.global.config, Some(PathBuf::from("a.toml")));
        assert_eq!(cli.global.container.as_deref(), Some("dev"));
        assert!(cli.global.dry_run);
        assert_eq!(cli.global.verbose, 2);
    }
}

#[test]
fn repeated_scalar_policy_is_per_command() {
    // Root setting covers the root's own globals.
    assert!(parse(&["-c", "a.toml", "-c", "b.toml", "status"]).is_err());

    // It does not automatically reach child commands.
    assert!(parse(&["loose", "--limit", "1", "--limit", "2"]).is_ok());
    assert!(parse(&["strict", "--limit", "1", "--limit", "2"]).is_err());

    // Nor a grandchild, unless that Args type opts in.
    assert!(parse(&["cache", "prune", "--keep", "1", "--keep", "2"]).is_err());
}

#[test]
fn count_and_repeatable_flags_keep_their_semantics() {
    let cli = parse(&["-v", "-v", "status"]).unwrap();
    assert_eq!(cli.global.verbose, 2);

    let cli = parse(&["exec", "-e", "A=1", "-e", "B=2", "--", "true"]).unwrap();
    let SpikeCommand::Exec(exec) = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(exec.env, ["A=1", "B=2"]);
}

#[test]
fn exec_double_dash_and_trailing_unknown_flags() {
    let cli = parse(&["exec", "--", "ls", "--color=never"]).unwrap();
    let SpikeCommand::Exec(exec) = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(exec.args, ["ls", "--color=never"]);

    // The compatibility question: does an unknown flag after the command
    // still belong to the forwarded command without an explicit `--`?
    let after_command = parse(&["exec", "dev", "ls", "-la"]);
    assert!(
        after_command.is_ok(),
        "exec should forward unknown flags after the command: {after_command:?}"
    );
}

#[test]
fn run_preserves_application_arguments() {
    // Same as Clap today: app arguments that look like flags need `--`.
    assert!(parse(&["run", "firefox", "--new-window"]).is_err());

    let cli = parse(&["run", "--", "firefox", "--new-window"]).unwrap();
    let SpikeCommand::Run(run) = cli.command else {
        panic!("expected run");
    };
    assert_eq!(run.app, "firefox");
    assert_eq!(run.app_args, ["--new-window"]);

    let cli = parse(&["run", "firefox", "notes.txt"]).unwrap();
    let SpikeCommand::Run(run) = cli.command else {
        panic!("expected run");
    };
    assert_eq!(run.app, "firefox");
    assert_eq!(run.app_args, ["notes.txt"]);
}

#[test]
fn completion_offers_managed_names_and_executable_fallback() {
    assert!(
        usage_rs::test::candidates(SpikeCli::spec(), "podbox st")
            .iter()
            .any(|candidate| candidate == "status")
    );

    assert!(
        usage_rs::test::candidates(SpikeCli::spec(), "podbox -C fe")
            .iter()
            .any(|candidate| candidate == "fedora")
    );

    assert!(
        usage_rs::test::candidates(SpikeCli::spec(), "podbox status fe")
            .iter()
            .any(|candidate| candidate == "fedora")
    );

    let exec = usage_rs::test::completion(SpikeCli::spec(), "podbox exec fi");
    assert!(
        exec.candidates
            .iter()
            .any(|candidate| candidate.value == "firefox"),
        "{exec:?}"
    );
    assert_eq!(
        exec.files, None,
        "a custom completer suppresses executable fallback"
    );

    let exec_hint = usage_rs::test::completion(SpikeCli::spec(), "podbox exec-hint ls");
    assert_eq!(
        exec_hint.files,
        Some(usage_rs::test::Files::Commands),
        "CommandWithArguments retains executable completion without a custom completer"
    );

    let run = usage_rs::test::completion(SpikeCli::spec(), "podbox run fi");
    assert!(
        run.candidates
            .iter()
            .any(|candidate| candidate.value == "firefox"),
        "{run:?}"
    );
    assert_eq!(
        run.files, None,
        "a custom completer suppresses executable fallback"
    );

    let run_hint = usage_rs::test::completion(SpikeCli::spec(), "podbox run-hint fi");
    assert_eq!(
        run_hint.files,
        Some(usage_rs::test::Files::Commands),
        "CommandString retains executable completion without a custom completer"
    );

    let answer = usage_rs::test::completion_at(
        SpikeCli::spec(),
        "podbox exec fi --color",
        "podbox exec fi".len(),
        usage_rs::test::Shell::Bash,
    );
    assert!(
        answer
            .candidates
            .iter()
            .any(|candidate| candidate.value == "firefox"),
        "{answer:?}"
    );
}

#[test]
fn spec_endpoint_is_generated_from_the_same_declarations() {
    let kdl = SpikeCli::to_kdl();
    assert!(kdl.contains("cmd exec"));
    assert!(kdl.contains("cmd run"));
    assert!(kdl.contains("unknown_flags"));
}
