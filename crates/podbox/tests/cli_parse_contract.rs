//! Pre-migration parser contract.
//!
//! These tests pin the Clap-era command shape before the Usage-RS migration.
//! Phase 2 will port them to `usage_rs::test` while keeping the same cases.

use std::path::PathBuf;

use clap::Parser;

use podbox::cli::{
    Cli, Command, ConfigCommand, ExportCommand, ExportTarget, OutputFormat, ProfileCommand,
    ProvisionCommand, PublishEngine, PublishFormat, Shell, SnapshotCommand, StreamFormat, TextJson,
};

fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(std::iter::once("podbox").chain(args.iter().copied()))
}

fn parsed(args: &[&str]) -> Cli {
    parse(args).unwrap_or_else(|e| panic!("{args:?} should parse: {e}"))
}

fn rejected(args: &[&str]) -> clap::Error {
    match parse(args) {
        Ok(_) => panic!("{args:?} should be rejected"),
        Err(error) => error,
    }
}

#[test]
fn global_options_work_before_and_after_the_subcommand() {
    let before = parsed(&[
        "--config",
        "custom.toml",
        "--dry-run",
        "-C",
        "dev",
        "--quiet",
        "-vv",
        "status",
    ]);
    let after = parsed(&[
        "status",
        "--config",
        "custom.toml",
        "--dry-run",
        "-C",
        "dev",
        "--quiet",
        "-vv",
    ]);

    for cli in [before, after] {
        assert_eq!(cli.config, Some(PathBuf::from("custom.toml")));
        assert!(cli.dry_run);
        assert_eq!(cli.container.as_deref(), Some("dev"));
        assert!(cli.quiet);
        assert_eq!(cli.verbose, 2);
        assert!(matches!(
            cli.command,
            Command::Status {
                output: TextJson::Text,
                ..
            }
        ));
    }
}

#[test]
fn verbose_accepts_repeated_short_and_long_flags() {
    for args in [
        vec!["-v", "-v", "info"],
        vec!["-vv", "info"],
        vec!["--verbose", "--verbose", "info"],
    ] {
        let cli = parsed(&args);
        assert_eq!(cli.verbose, 2, "{args:?}");
    }
}

#[test]
fn exec_preserves_arbitrary_command_arguments() {
    let cli = parsed(&["exec", "-C", "dev", "--", "htop", "--sort-key=CPU"]);
    let Command::Exec { args, .. } = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(args, ["htop", "--sort-key=CPU"]);

    let cli = parsed(&["exec", "dev", "ls", "-la"]);
    let Command::Exec { args, .. } = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(args, ["dev", "ls", "-la"]);
}

#[test]
fn run_preserves_application_arguments() {
    // Today app arguments that look like flags require the `--` boundary.
    rejected(&["run", "-C", "dev", "firefox", "--new-window"]);

    let cli = parsed(&["run", "-C", "dev", "firefox", "--", "--new-window"]);
    let Command::Run { app, app_args, .. } = cli.command else {
        panic!("expected run");
    };
    assert_eq!(app, "firefox");
    assert_eq!(app_args, ["--new-window"]);

    let cli = parsed(&["run", "--", "firefox", "--new-window"]);
    let Command::Run { app, app_args, .. } = cli.command else {
        panic!("expected run");
    };
    assert_eq!(app, "firefox");
    assert_eq!(app_args, ["--new-window"]);

    let cli = parsed(&["run", "dev", "gedit", "~/notes.txt"]);
    let Command::Run { app, app_args, .. } = cli.command else {
        panic!("expected run");
    };
    assert_eq!(app, "dev");
    assert_eq!(app_args, ["gedit", "~/notes.txt"]);
}

#[test]
fn repeatable_flags_still_collect_every_value() {
    let cli = parsed(&["exec", "-e", "A=1", "-e", "B=2", "--", "true"]);
    let Command::Exec { env, .. } = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(env, ["A=1", "B=2"]);

    let cli = parsed(&["provision", "sync", "--step", "one", "--step", "two"]);
    let Command::Provision {
        provision_cmd: ProvisionCommand::Sync { steps, .. },
    } = cli.command
    else {
        panic!("expected provision sync");
    };
    assert_eq!(steps, ["one", "two"]);
}

#[test]
fn repeated_scalar_flags_are_rejected() {
    rejected(&["start", "--timeout", "1", "--timeout", "2"]);
    rejected(&["status", "--output", "text", "--output", "json"]);
    rejected(&["history", "--limit", "1", "--limit", "2"]);
    rejected(&["-c", "a.toml", "-c", "b.toml", "status"]);
}

#[test]
fn create_requires_image_unless_importing_and_keeps_them_exclusive() {
    rejected(&["create"]);
    parsed(&["create", "fedora"]);
    parsed(&["create", "--import", "env.toml"]);
    rejected(&["create", "fedora", "--import", "env.toml"]);
}

#[test]
fn argument_relationships_are_enforced() {
    rejected(&["doctor", "--yes"]);
    parsed(&["doctor", "--fix", "--yes"]);

    rejected(&["stop", "dev", "--all"]);
    parsed(&["stop", "--all"]);
    parsed(&["stop", "dev"]);

    rejected(&["use", "--clear", "dev"]);
    parsed(&["use", "--clear"]);
    parsed(&["use", "dev"]);

    rejected(&["init", "-i", "--profile", "fedora"]);
    parsed(&["init", "-i"]);
    parsed(&["init", "--profile", "fedora"]);

    rejected(&["translate-path", "/tmp/x"]);
    rejected(&["translate-path", "--to-host", "--to-container", "/tmp/x"]);
    parsed(&["translate-path", "--to-host", "/tmp/x"]);
    parsed(&["translate-path", "--to-container", "/tmp/x"]);

    rejected(&["export", "app", "--all", "firefox"]);
    rejected(&["export", "bin", "--all", "rg"]);
    parsed(&["export", "app", "--all"]);
    parsed(&["export", "bin", "--all"]);

    rejected(&["publish", "--push", "--no-push"]);
    // Today Clap accepts this pair because the conflict is declared on the
    // subcommand and `--dry-run` is a root global. Usage will need a
    // post-parse check to enforce the documented relationship.
    parsed(&["--dry-run", "publish", "--list"]);
}

#[test]
fn defaults_and_narrow_output_enums_are_unchanged() {
    let cli = parsed(&["start"]);
    let Command::Start { timeout, .. } = cli.command else {
        panic!("expected start");
    };
    assert_eq!(timeout, 30);

    let cli = parsed(&["history"]);
    let Command::History { limit, output, .. } = cli.command else {
        panic!("expected history");
    };
    assert_eq!(limit, 25);
    assert!(matches!(output, TextJson::Text));

    let cli = parsed(&["snapshot", "prune"]);
    let Command::Snapshot {
        snapshot_cmd: SnapshotCommand::Prune { keep, .. },
    } = cli.command
    else {
        panic!("expected snapshot prune");
    };
    assert_eq!(keep, 5);

    let cli = parsed(&["status"]);
    let Command::Status { output, .. } = cli.command else {
        panic!("expected status");
    };
    assert!(matches!(output, TextJson::Text));

    let cli = parsed(&["stats"]);
    let Command::Stats { output, .. } = cli.command else {
        panic!("expected stats");
    };
    assert!(matches!(output, TextJson::Text));

    let cli = parsed(&["inspect"]);
    let Command::Inspect { output, .. } = cli.command else {
        panic!("expected inspect");
    };
    assert!(matches!(output, TextJson::Text));

    let cli = parsed(&["doctor"]);
    let Command::Doctor { output, .. } = cli.command else {
        panic!("expected doctor");
    };
    assert!(matches!(output, TextJson::Text));

    let cli = parsed(&["build"]);
    let Command::Build { output, .. } = cli.command else {
        panic!("expected build");
    };
    assert!(matches!(output, StreamFormat::Text));

    let cli = parsed(&["watch"]);
    let Command::Watch { output, .. } = cli.command else {
        panic!("expected watch");
    };
    assert!(matches!(output, StreamFormat::Ndjson));

    let cli = parsed(&["publish"]);
    let Command::Publish { output, .. } = cli.command else {
        panic!("expected publish");
    };
    assert!(matches!(output, PublishFormat::Text));
}

#[test]
fn value_enums_reject_values_a_command_does_not_support() {
    rejected(&["status", "--output", "xml"]);
    rejected(&["build", "--output", "json"]);
    rejected(&["watch", "--output", "json"]);
    rejected(&["completions", "nushell"]);
    rejected(&["publish", "--engine", "docker"]);
}

#[test]
fn aliases_and_hidden_internal_commands_still_resolve() {
    assert!(matches!(parsed(&["rm"]).command, Command::Remove { .. }));
    assert!(matches!(parsed(&["shell"]).command, Command::Enter { .. }));
    assert!(matches!(parsed(&["ls"]).command, Command::List { .. }));

    assert!(matches!(
        parsed(&["__complete-names"]).command,
        Command::CompleteNames
    ));
    assert!(matches!(
        parsed(&["serve", "dev"]).command,
        Command::Serve { .. }
    ));
    assert!(matches!(
        parsed(&["compositor", "dev"]).command,
        Command::Compositor { .. }
    ));
    assert!(matches!(
        parsed(&["internal-stdin-watchdog", "42"]).command,
        Command::InternalStdinWatchdog { parent_pid: 42 }
    ));
}

#[test]
fn hidden_remove_alias_still_sets_home() {
    let cli = parsed(&["remove", "--all"]);
    let Command::Remove { home, .. } = cli.command else {
        panic!("expected remove");
    };
    assert!(home);
}

#[test]
fn nested_command_shapes_are_stable() {
    let cli = parsed(&["config", "get", "container.memory", "--output", "json"]);
    let Command::Config {
        config_cmd: ConfigCommand::Get { key, output },
    } = cli.command
    else {
        panic!("expected config get");
    };
    assert_eq!(key, "container.memory");
    assert!(matches!(output, TextJson::Json));

    let cli = parsed(&["export", "remove", "bin", "rg"]);
    let Command::Export {
        export_cmd: ExportCommand::Remove { target, item },
    } = cli.command
    else {
        panic!("expected export remove");
    };
    assert_eq!(target, ExportTarget::Bin);
    assert_eq!(item, "rg");

    let cli = parsed(&["profile", "export", "fedora", "--output", "fedora.toml"]);
    let Command::Profile {
        profile_cmd: ProfileCommand::Export { name, output },
    } = cli.command
    else {
        panic!("expected profile export");
    };
    assert_eq!(name, "fedora");
    assert_eq!(output, Some(PathBuf::from("fedora.toml")));

    let cli = parsed(&["completions", "fish"]);
    let Command::Completions { shell, abbrs } = cli.command else {
        panic!("expected completions");
    };
    assert!(matches!(shell, Shell::Fish));
    assert!(!abbrs);
}

#[test]
fn broad_output_format_conversion_is_preserved() {
    assert!(matches!(
        OutputFormat::from(TextJson::Json),
        OutputFormat::Json
    ));
    assert!(matches!(
        OutputFormat::from(StreamFormat::Ndjson),
        OutputFormat::Ndjson
    ));
    assert!(matches!(
        OutputFormat::from(PublishFormat::Ndjson),
        OutputFormat::Ndjson
    ));

    let cli = parsed(&["publish", "--engine", "buildx"]);
    let Command::Publish { engine, .. } = cli.command else {
        panic!("expected publish");
    };
    assert_eq!(engine, Some(PublishEngine::Buildx));
}
