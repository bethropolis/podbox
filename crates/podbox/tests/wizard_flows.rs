#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Wizard flow tests driven by `ScriptedPrompter` (no TTY, no podman).
//!
//! The lib-level flows run the whole wizard against a fake profile with
//! fabricated host facts; the CLI flows use the sandbox harness. Scripts
//! are written against the prompt order in `wizard::run_wizard_with`;
//! `ScriptedPrompter::finish` asserts the script and the flow agree.

mod sandbox;

use std::path::PathBuf;

use podbox::config::project::derived_project_name;
use podbox::config::types::project::ProjectMount;
use podbox::config::{ClipboardAccess, Config, GpuMode};
use podbox::env::HostFacts;
use podbox::profiles::Profile;
use podbox::wizard::{
    ScriptedAnswer, ScriptedPrompter, ShellInfo, WizardOptions, WizardResult, run_wizard_with,
};

/// Build-source profile (so the packages prompt fires) with a little
/// integration surface the Isolated posture must switch off again.
fn fake_profile() -> Profile {
    Profile {
        name: "walrus-test".to_string(),
        label: "Walrus Test".to_string(),
        description: "scripted wizard fixture".to_string(),
        toml: "\
[image]\nbase = \"fedora:44\"\nname = \"walrus-test\"\n\
[container]\nname = \"walrus-test\"\nhome = \"~/containers/walrus-test\"\nshell = \"/usr/bin/fish\"\n\
[integration]\nwayland = true\naudio = true\nssh_agent = true\n"
            .to_string(),
        origin: podbox::profiles::ProfileOrigin::User,
    }
}

fn fish_shell() -> ShellInfo {
    ShellInfo {
        bin_name: "fish".to_string(),
        full_path: "/usr/bin/fish".to_string(),
        package_name: "fish".to_string(),
        detected: true,
    }
}

fn full_facts() -> HostFacts {
    HostFacts {
        wayland_display: Some("wayland-0".to_string()),
        x11_display: Some(":0".to_string()),
        has_dri: true,
        pipewire_socket: true,
        has_dbus_proxy: true,
        has_xwayland_satellite: true,
        ssh_agent_sock: Some(PathBuf::from("/run/user/1000/keyring/ssh")),
        gpg_agent_sock: Some(PathBuf::from("/home/user/.gnupg/S.gpg-agent")),
        git_identity_present: true,
        existing_xdg_dirs: vec!["Documents", "Downloads"],
        ..HostFacts::default()
    }
}

/// Script for: [project question] → profile → name → posture → shell →
/// packages → section-menu Finish → write → no create.
fn posture_script(posture_index: usize, project_question: bool) -> Vec<ScriptedAnswer> {
    let mut script = Vec::new();
    if project_question {
        script.push(ScriptedAnswer::Select(0)); // project environment
    }
    script.extend([
        ScriptedAnswer::Select(1),            // our fake profile (0 = Custom)
        ScriptedAnswer::Input(String::new()), // name: accept default
        ScriptedAnswer::Select(posture_index),
        ScriptedAnswer::Confirm(true), // detected shell (fish == current)
        ScriptedAnswer::Input(String::new()), // packages: accept default
        ScriptedAnswer::Select(6),     // section menu: Finish
        ScriptedAnswer::Confirm(true), // write the config
        ScriptedAnswer::Confirm(false), // do not create now
    ]);
    script
}

fn run_flow(posture_index: usize, cwd: &std::path::Path) -> WizardResult {
    let profiles = [fake_profile()];
    let mut prompter = ScriptedPrompter::new(posture_script(posture_index, false));
    let result = run_wizard_with(
        &mut prompter,
        &profiles,
        &fish_shell(),
        &full_facts(),
        cwd,
        &WizardOptions {
            ephemeral: false,
            draft_path: None,
        },
    )
    .expect("scripted wizard flow");
    prompter.finish().expect("script consumed exactly");
    result
}

fn reparsed(result: &WizardResult) -> Config {
    let text = podbox::config::toml_string(&result.config).expect("serialize");
    Config::parse(&text).expect("wizard output must re-parse")
}

#[test]
fn profile_fast_path_keeps_profile_defaults() {
    let cwd = tempfile::tempdir().unwrap();
    let result = run_flow(1, cwd.path()); // Desktop posture
    let cfg = reparsed(&result);
    assert_eq!(cfg.container.name, "walrus-test");
    assert_eq!(cfg.image.name, "walrus-test");
    assert_eq!(cfg.image.base, "fedora:44");
    assert_eq!(cfg.container.shell, "/usr/bin/fish");
    assert!(result.confirmed);
    assert!(!result.create_now);
    assert!(result.project_root.is_none());
}

#[test]
fn posture_isolated_turns_the_surface_off() {
    let cwd = tempfile::tempdir().unwrap();
    let cfg = reparsed(&run_flow(0, cwd.path()));
    assert!(!cfg.integration.wayland);
    assert!(!cfg.integration.audio);
    assert_eq!(cfg.integration.gpu, GpuMode::Disabled);
    assert_eq!(cfg.integration.clipboard, ClipboardAccess::Off);
    assert!(!cfg.integration.ssh_agent);
    assert!(!cfg.integration.host_exec.enabled);
}

#[test]
fn posture_desktop_enables_the_desktop_surface() {
    let cwd = tempfile::tempdir().unwrap();
    let cfg = reparsed(&run_flow(1, cwd.path()));
    assert!(cfg.integration.wayland);
    assert!(cfg.integration.audio);
    assert_eq!(cfg.integration.gpu, GpuMode::Auto);
    assert!(cfg.integration.notify);
    assert_eq!(cfg.integration.clipboard, ClipboardAccess::Full);
    assert!(cfg.integration.xdg_open.enabled);
}

#[test]
fn posture_dev_adds_agents_identity_caches_and_host_exec() {
    let cwd = tempfile::tempdir().unwrap();
    let cfg = reparsed(&run_flow(2, cwd.path()));
    assert!(cfg.integration.wayland);
    assert!(cfg.integration.ssh_agent);
    assert!(cfg.integration.gpg_agent);
    assert!(cfg.integration.git_identity);
    assert!(cfg.storage.shared_caches.builtins.cargo);
    let host_exec = &cfg.integration.host_exec;
    assert!(host_exec.enabled);
    let allowlist = host_exec.allowlist.as_ref().expect("dev allowlist");
    assert_eq!(
        allowlist.get("git").map(|entry| entry.path()),
        Some("/usr/bin/git")
    );
}

#[test]
fn project_mode_is_asked_first_and_names_from_the_directory() {
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    let profiles = [fake_profile()];
    let mut prompter = ScriptedPrompter::new(posture_script(0, true));
    let result = run_wizard_with(
        &mut prompter,
        &profiles,
        &fish_shell(),
        &full_facts(),
        repo.path(),
        &WizardOptions {
            ephemeral: false,
            draft_path: None,
        },
    )
    .expect("scripted project wizard flow");
    prompter.finish().expect("script consumed exactly");
    assert_eq!(result.project_root.as_deref(), Some(repo.path()));
    assert_eq!(result.config.project.mount, ProjectMount::SamePath);
    assert_eq!(
        result.config.container.name,
        derived_project_name(repo.path())
    );
}

#[test]
fn cli_local_yes_writes_project_file_and_trusts_it() {
    let sb = sandbox::Sandbox::new("wizard-project");
    let repo = sb.root.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let out = sb.run_in(
        &repo,
        &[
            "init",
            "--yes",
            "--local",
            "--name",
            "walrusproj",
            "--posture",
            "dev",
        ],
    );
    assert!(out.status.success(), "{}", sandbox::text(&out));
    let text = std::fs::read_to_string(repo.join(".podbox.toml")).expect("project file written");
    let cfg = Config::parse(&text).expect("project file parses");
    assert_eq!(cfg.container.name, "walrusproj");
    assert!(cfg.integration.ssh_agent, "dev posture applied");
    assert_eq!(cfg.project.mount, ProjectMount::SamePath);
    let trust = std::fs::read_to_string(sb.root.join("state/podbox/trust.json"))
        .expect("trust store written for the just-authored file");
    assert!(trust.contains(".podbox.toml"), "{trust}");
}

#[test]
fn cli_answers_overlay_writes_a_profile() {
    let sb = sandbox::Sandbox::new("wizard-answers");
    let answers = sb.root.join("answers.toml");
    std::fs::write(
        &answers,
        "[container]\nname = \"walrusans\"\n\n[integration]\nssh_agent = true\n",
    )
    .unwrap();
    let out = sb.run(&[
        "init",
        "--answers",
        answers.to_str().unwrap(),
        "--name",
        "walrusans",
    ]);
    assert!(out.status.success(), "{}", sandbox::text(&out));
    let text = std::fs::read_to_string(sb.profiles().join("walrusans.toml"))
        .expect("answers profile written");
    let cfg = Config::parse(&text).expect("written profile parses");
    assert_eq!(cfg.container.name, "walrusans");
    assert!(cfg.integration.ssh_agent, "answers overlay applied");
}

#[test]
fn cli_from_link_imports_a_studio_config() {
    let sb = sandbox::Sandbox::new("wizard-link");
    let toml = "[image]\nbase = \"fedora:44\"\nname = \"walruslink\"\n\
                [container]\nname = \"walruslink\"\nhome = \"~/containers/walruslink\"\n";
    let url = podbox::wizard::studio::share_url(toml);
    let out = sb.run(&["init", "--from-link", &url, "--name", "walruslink"]);
    assert!(out.status.success(), "{}", sandbox::text(&out));
    let text = std::fs::read_to_string(sb.profiles().join("walruslink.toml"))
        .expect("imported profile written");
    let cfg = Config::parse(&text).expect("written profile parses");
    assert_eq!(cfg.container.name, "walruslink");
    assert_eq!(cfg.image.base, "fedora:44");
}
