#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Parser contract kept stable across the Usage-RS migration.

use std::path::PathBuf;

use usage_rs::test;

use podbox::cli::{
    Cli, Command, ConfigCommand, ExportCommand, ExportTarget, OutputFormat, ProfileCommand,
    ProvisionCommand, PublishEngine, PublishFormat, Shell, SnapshotCommand, StreamFormat, TextJson,
};

fn parse(args: &[&str]) -> Result<Cli, String> {
    let words = test::argv(args);
    test::parse(Cli::spec(), &words.words(), Cli::parse_from)
}

fn parsed(args: &[&str]) -> Cli {
    parse(args).unwrap_or_else(|e| panic!("{args:?} should parse: {e}"))
}

fn rejected(args: &[&str]) -> String {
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
        assert_eq!(cli.global.config, Some(PathBuf::from("custom.toml")));
        assert!(cli.global.dry_run);
        assert_eq!(cli.global.container.as_deref(), Some("dev"));
        assert!(cli.global.quiet);
        assert_eq!(cli.global.verbose, 2);
        assert!(matches!(
            cli.command,
            Command::Status(args) if args.output == TextJson::Text
        ));
    }
}

#[test]
fn unknown_flags_are_rejected_at_root_and_subcommands() {
    rejected(&["--bogus"]);
    rejected(&["status", "--bogus"]);
    rejected(&["exec", "--bogus"]);
}

#[test]
fn verbose_accepts_repeated_short_and_long_flags() {
    for args in [
        vec!["-v", "-v", "info"],
        vec!["-vv", "info"],
        vec!["--verbose", "--verbose", "info"],
    ] {
        let cli = parsed(&args);
        assert_eq!(cli.global.verbose, 2, "{args:?}");
    }
}

#[test]
fn exec_preserves_arbitrary_command_arguments() {
    let cli = parsed(&["exec", "-C", "dev", "--", "htop", "--sort-key=CPU"]);
    let Command::Exec(args) = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(args.args, ["htop", "--sort-key=CPU"]);

    let cli = parsed(&["exec", "dev", "ls", "-la"]);
    let Command::Exec(args) = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(args.args, ["dev", "ls", "-la"]);
}

#[test]
fn run_preserves_application_arguments() {
    // Today app arguments that look like flags require the `--` boundary.
    rejected(&["run", "-C", "dev", "firefox", "--new-window"]);

    let cli = parsed(&["run", "-C", "dev", "firefox", "--", "--new-window"]);
    let Command::Run(args) = cli.command else {
        panic!("expected run");
    };
    assert_eq!(args.app, "firefox");
    assert_eq!(args.app_args, ["--new-window"]);

    let cli = parsed(&["run", "--", "firefox", "--new-window"]);
    let Command::Run(args) = cli.command else {
        panic!("expected run");
    };
    assert_eq!(args.app, "firefox");
    assert_eq!(args.app_args, ["--new-window"]);

    let cli = parsed(&["run", "dev", "gedit", "~/notes.txt"]);
    let Command::Run(args) = cli.command else {
        panic!("expected run");
    };
    assert_eq!(args.app, "dev");
    assert_eq!(args.app_args, ["gedit", "~/notes.txt"]);
}

#[test]
fn repeatable_flags_still_collect_every_value() {
    let cli = parsed(&["exec", "-e", "A=1", "-e", "B=2", "--", "true"]);
    let Command::Exec(args) = cli.command else {
        panic!("expected exec");
    };
    assert_eq!(args.env, ["A=1", "B=2"]);

    let cli = parsed(&["provision", "sync", "--step", "one", "--step", "two"]);
    let Command::Provision(args) = cli.command else {
        panic!("expected provision");
    };
    let ProvisionCommand::Sync(sync) = args.provision_cmd else {
        panic!("expected provision sync");
    };
    assert_eq!(sync.steps, ["one", "two"]);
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
}

#[test]
fn publish_list_and_global_dry_run_are_rejected_by_application_validation() {
    // Usage cannot express this across the flattened global boundary; the
    // relationship is preserved by `validate_cli_names`.
    let out = assert_cmd::Command::cargo_bin("podbox")
        .unwrap()
        .args(["--dry-run", "publish", "--list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("either --list or --dry-run"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn defaults_and_narrow_output_enums_are_unchanged() {
    let cli = parsed(&["start"]);
    let Command::Start(args) = cli.command else {
        panic!("expected start");
    };
    assert_eq!(args.timeout, 30);

    let cli = parsed(&["history"]);
    let Command::History(args) = cli.command else {
        panic!("expected history");
    };
    assert_eq!(args.limit, 25);
    assert!(matches!(args.output, TextJson::Text));

    let cli = parsed(&["snapshot", "prune"]);
    let Command::Snapshot(args) = cli.command else {
        panic!("expected snapshot");
    };
    let SnapshotCommand::Prune(prune) = args.snapshot_cmd else {
        panic!("expected snapshot prune");
    };
    assert_eq!(prune.keep, 5);

    let cli = parsed(&["status"]);
    let Command::Status(args) = cli.command else {
        panic!("expected status");
    };
    assert!(matches!(args.output, TextJson::Text));

    let cli = parsed(&["stats"]);
    let Command::Stats(args) = cli.command else {
        panic!("expected stats");
    };
    assert!(matches!(args.output, PublishFormat::Text));

    let cli = parsed(&["inspect"]);
    let Command::Inspect(args) = cli.command else {
        panic!("expected inspect");
    };
    assert!(matches!(args.output, TextJson::Text));

    let cli = parsed(&["doctor"]);
    let Command::Doctor(args) = cli.command else {
        panic!("expected doctor");
    };
    assert!(matches!(args.output, TextJson::Text));

    let cli = parsed(&["build"]);
    let Command::Build(args) = cli.command else {
        panic!("expected build");
    };
    assert!(matches!(args.output, StreamFormat::Text));

    let cli = parsed(&["watch"]);
    let Command::Watch(args) = cli.command else {
        panic!("expected watch");
    };
    assert!(matches!(args.output, StreamFormat::Ndjson));

    let cli = parsed(&["publish"]);
    let Command::Publish(args) = cli.command else {
        panic!("expected publish");
    };
    assert!(matches!(args.output, PublishFormat::Text));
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
    assert!(matches!(parsed(&["rm"]).command, Command::Remove(_)));
    assert!(matches!(parsed(&["shell"]).command, Command::Enter(_)));
    assert!(matches!(parsed(&["ls"]).command, Command::List(_)));

    assert!(matches!(
        parsed(&["serve", "dev"]).command,
        Command::Serve(_)
    ));
    assert!(matches!(
        parsed(&["compositor", "dev"]).command,
        Command::Compositor(_)
    ));
    assert!(matches!(
        parsed(&["internal-stdin-watchdog", "42"]).command,
        Command::InternalStdinWatchdog(args) if args.parent_pid == 42
    ));
}

#[test]
fn hidden_remove_alias_still_sets_home() {
    let cli = parsed(&["remove", "--all"]);
    let Command::Remove(args) = cli.command else {
        panic!("expected remove");
    };
    assert!(args.home);
}

#[test]
fn nested_command_shapes_are_stable() {
    let cli = parsed(&["config", "get", "container.memory", "--output", "json"]);
    let Command::Config(args) = cli.command else {
        panic!("expected config");
    };
    let ConfigCommand::Get(get) = args.config_cmd else {
        panic!("expected config get");
    };
    assert_eq!(get.key, "container.memory");
    assert!(matches!(get.output, TextJson::Json));

    let cli = parsed(&["export", "remove", "bin", "rg"]);
    let Command::Export(args) = cli.command else {
        panic!("expected export");
    };
    let ExportCommand::Remove(remove) = args.export_cmd else {
        panic!("expected export remove");
    };
    assert_eq!(remove.target, ExportTarget::Bin);
    assert_eq!(remove.item, "rg");

    let cli = parsed(&["profile", "export", "fedora", "--output", "fedora.toml"]);
    let Command::Profile(args) = cli.command else {
        panic!("expected profile");
    };
    let ProfileCommand::Export(export) = args.profile_cmd else {
        panic!("expected profile export");
    };
    assert_eq!(export.name, "fedora");
    assert_eq!(export.output, Some(PathBuf::from("fedora.toml")));

    let cli = parsed(&["completions", "fish"]);
    let Command::Completions(args) = cli.command else {
        panic!("expected completions");
    };
    assert_eq!(args.shell, Shell::Fish);
    assert!(!args.abbrs);

    let cli = parsed(&["init", "--interactive", "--print-url", "--ephemeral"]);
    let Command::Init(args) = cli.command else {
        panic!("expected init");
    };
    assert!(args.interactive);
    assert!(args.print_url);
    assert!(args.ephemeral);
    assert!(args.profile.is_none());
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
    let Command::Publish(args) = cli.command else {
        panic!("expected publish");
    };
    assert_eq!(args.engine, Some(PublishEngine::Buildx));
}
