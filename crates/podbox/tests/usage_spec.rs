//! Usage-RS metadata and help-tree coverage.

use std::ffi::OsStr;

use podbox::cli::Cli;
use usage_rs::test::{self, Page};

#[test]
fn help_tree_snapshot() {
    insta::assert_snapshot!("cli_help_tree", test::help_tree(Cli::spec(), Page::Long));
}

#[test]
fn spec_endpoint_matches_the_compiled_spec() {
    let argv = [OsStr::new("__usage_spec__")];
    let kdl = Cli::to_kdl();
    assert_eq!(Cli::spec_request(&argv).as_deref(), Some(kdl.as_str()));
}

#[test]
fn spec_carries_hidden_commands_aliases_examples_effects_and_completion() {
    let kdl = Cli::to_kdl();
    assert!(kdl.contains("cmd internal-stdin-watchdog"), "{kdl}");
    assert!(kdl.contains("hide=#true"), "{kdl}");
    assert!(kdl.contains("alias rm"), "{kdl}");
    assert!(kdl.contains("alias shell"), "{kdl}");
    assert!(kdl.contains("alias ls"), "{kdl}");
    assert!(kdl.contains("podbox exec -C dev -- htop"), "{kdl}");
    assert!(kdl.contains("effect=destructive"), "{kdl}");
    assert!(kdl.contains("effect=write"), "{kdl}");
    assert!(kdl.contains("complete container"), "{kdl}");
    assert!(kdl.contains("unknown_flags error"), "{kdl}");
    assert!(kdl.contains("args_override_self #false"), "{kdl}");
}

#[test]
fn binary_spec_endpoint_matches_the_in_process_spec() {
    let out = assert_cmd::Command::cargo_bin("podbox")
        .unwrap()
        .arg("__usage_spec__")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), Cli::to_kdl());
}

#[test]
fn completion_candidates_cover_values_subcommands_and_paths() {
    assert!(
        test::candidates(Cli::spec(), "podbox stat")
            .iter()
            .any(|candidate| candidate == "status")
    );
    assert!(
        test::candidates(Cli::spec(), "podbox status --output j")
            .iter()
            .any(|candidate| candidate == "json")
    );
    assert!(
        test::candidates(Cli::spec(), "podbox completions ")
            .iter()
            .any(|candidate| candidate == "fish")
    );

    assert_eq!(
        test::completion(Cli::spec(), "podbox --config ").files,
        Some(test::Files::Any)
    );
    assert_eq!(
        test::completion(Cli::spec(), "podbox publish --dir ").files,
        Some(test::Files::Dirs)
    );
    assert_eq!(
        test::completion(Cli::spec(), "podbox exec ").files,
        Some(test::Files::Commands)
    );
    assert_eq!(
        test::completion(Cli::spec(), "podbox run ").files,
        Some(test::Files::Commands)
    );
}

#[test]
fn effect_audit_survives_in_nested_commands() {
    let kdl = Cli::to_kdl();
    for command in [
        "cmd restore",
        "cmd rollback",
        "cmd disable",
        "cmd export",
        "cmd clean",
        "cmd prune",
    ] {
        assert!(kdl.contains(command), "missing {command}");
    }
    assert!(kdl.contains("effect=destructive"), "{kdl}");
}
