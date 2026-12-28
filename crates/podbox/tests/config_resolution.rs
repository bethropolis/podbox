#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Which config a command acts on. A wrong pick here can delete the wrong
//! box, so these tests pin the resolution rules with an isolated XDG tree.

mod sandbox;

use sandbox::{Sandbox, text};

#[test]
fn serve_targets_its_named_box_when_several_configs_exist() {
    let sb = Sandbox::new("serve-multi");
    sb.write_config("dev", "dev");
    sb.write_config("work", "work");

    // Without the fix, generic resolution bails with "Multiple container configs".
    let out = sb.run(&["--dry-run", "serve", "dev"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("podbox serve dev"));
}

#[test]
fn serve_ignores_a_broken_config_belonging_to_another_box() {
    let sb = Sandbox::new("serve-broken");
    sb.write_config("dev", "dev");
    std::fs::write(sb.profiles().join("work.toml"), "this is = not [valid").unwrap();

    let out = sb.run(&["--dry-run", "serve", "dev"]);
    assert!(out.status.success(), "{}", text(&out));
}

#[test]
fn stats_targets_the_named_box() {
    let sb = Sandbox::new("stats-name");
    sb.write_config("dev", "dev");
    sb.write_config("work", "work");

    // `foo` has no config. Before the fix the name was ignored and `stats`
    // silently picked a box, so this must be a missing-container error.
    let out = sb.run(&["stats", "foo", "--no-stream"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("foo"), "{}", text(&out));
}

#[test]
fn explicit_missing_config_is_a_hard_error_and_removes_nothing() {
    let sb = Sandbox::new("missing-config");
    sb.write_config("dev", "dev");
    let typo = sb.root.join("typo.toml");

    let out = sb.run(&[
        "--config",
        typo.to_str().unwrap(),
        "status",
        "--output",
        "json",
    ]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    let body = text(&out);
    assert!(body.contains("config_missing"), "{body}");
    assert!(sb.profiles().join("dev.toml").exists());
}

#[test]
fn explicit_missing_config_never_falls_back_to_the_default_box() {
    let sb = Sandbox::new("missing-rm");
    sb.write_config("dev", "dev");
    let typo = sb.root.join("typo.toml");

    let out = sb.run(&["--config", typo.to_str().unwrap(), "rm", "--force"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(sb.profiles().join("dev.toml").exists());
}

/// `remove` loads project definitions leniently through the project loader:
/// a nameless `.podbox.toml` gets its derived runtime name, `.podbox.local.toml`
/// supplies the home that `--home --dry-run` targets, and validation failures
/// are demoted so a legacy file can still be removed.
#[test]
fn remove_lenient_loads_project_file_local_override_and_derived_name() {
    let sb = Sandbox::new("remove-project");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("custom-home");
    let derived = podbox::config::project::derived_project_name(&dir);
    std::fs::write(
        dir.join(".podbox.toml"),
        "[image]\nbase = \"fedora:44\"\n\n[container]\nhome = \"placeholder\"\nmemory = \"bogus\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join(".podbox.local.toml"),
        format!("[container]\nhome = \"{}\"\n", home.display()),
    )
    .unwrap();

    let out = sb.run_in(&dir, &["--dry-run", "remove", "--home"]);
    assert!(out.status.success(), "{}", text(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(&format!("rm -rf {}", home.display())),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("podman stop {derived}")),
        "{stdout}"
    );
}

/// An explicit `--config path/.podbox.toml` still goes through the project
/// loader, so the local override and derived name apply there too.
#[test]
fn explicit_config_project_file_merges_local_override_and_derives_name() {
    let sb = Sandbox::new("explicit-project");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("custom-home");
    let derived = podbox::config::project::derived_project_name(&dir);
    let file = dir.join(".podbox.toml");
    std::fs::write(
        &file,
        "[image]\nbase = \"fedora:44\"\n\n[container]\nhome = \"placeholder\"\nmemory = \"2G\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join(".podbox.local.toml"),
        format!(
            "[container]\nhome = \"{}\"\nmemory = \"4G\"\n",
            home.display()
        ),
    )
    .unwrap();

    let out = sb.run(&[
        "--config",
        file.to_str().unwrap(),
        "config",
        "get",
        "container.memory",
    ]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "4G");

    let out = sb.run(&[
        "--config",
        file.to_str().unwrap(),
        "config",
        "get",
        "container.name",
    ]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), derived);
}

/// `config set` and `config validate` use the resolved target (active context
/// or `$PODBOX_CONTAINER`) instead of falling back to ambiguous auto-detection.
#[test]
fn config_set_and_validate_follow_active_context_and_env() {
    let sb = Sandbox::new("active-config");
    let aaa = sb.write_config("aaa", "aaa");
    let mybox = sb.write_config("mybox", "mybox");

    let out = sb.run(&["use", "mybox"]);
    assert!(out.status.success(), "{}", text(&out));

    let out = sb.run(&["config", "set", "container.memory", "4G"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        std::fs::read_to_string(&mybox)
            .unwrap()
            .contains("memory = \"4G\"")
    );
    assert!(
        !std::fs::read_to_string(&aaa)
            .unwrap()
            .contains("memory = \"4G\"")
    );

    let out = sb.run(&["config", "validate", "--output", "json"]);
    assert!(out.status.success(), "{}", text(&out));
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    assert_eq!(v["valid"], true);

    // The env var outranks the active context.
    let out = sb.run_env(
        &["config", "set", "container.memory", "6G"],
        &[("PODBOX_CONTAINER", "aaa")],
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        std::fs::read_to_string(&aaa)
            .unwrap()
            .contains("memory = \"6G\"")
    );
    assert!(
        !std::fs::read_to_string(&mybox)
            .unwrap()
            .contains("memory = \"6G\"")
    );
}

/// An empty `$PODBOX_CONTAINER` is treated as unset: it neither fails name
/// validation nor hides the project definition from resolution.
#[test]
fn empty_podbox_container_is_treated_as_unset() {
    let sb = Sandbox::new("empty-env");
    sb.write_config("aaa", "aaa");
    sb.write_config("mybox", "mybox");

    let out = sb.run_env(&["list"], &[("PODBOX_CONTAINER", "")]);
    assert!(out.status.success(), "{}", text(&out));

    let out = sb.run_env(&["use", "mybox"], &[]);
    assert!(out.status.success(), "{}", text(&out));
    let out = sb.run_env(
        &["config", "set", "container.memory", "4G"],
        &[("PODBOX_CONTAINER", "")],
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        std::fs::read_to_string(sb.profiles().join("mybox.toml"))
            .unwrap()
            .contains("memory = \"4G\"")
    );

    // With no active context, an empty env var must still fall through to
    // project discovery instead of counting as a present env target.
    let sb = Sandbox::new("empty-env-project");
    sb.write_config("aaa", "aaa");
    sb.write_config("mybox", "mybox");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("project-home");
    std::fs::write(
        dir.join(".podbox.toml"),
        format!(
            "[image]\nbase = \"fedora:44\"\nname = \"projbox\"\n\n\
             [container]\nname = \"projbox\"\nhome = \"{}\"\n",
            home.display()
        ),
    )
    .unwrap();
    let out = sb.run_env_in(
        &dir,
        &["config", "get", "container.home"],
        &[("PODBOX_CONTAINER", "")],
    );
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        home.display().to_string()
    );
}

/// `compositor` looks up and loads a project definition reached through the
/// project registry, including `.podbox.local.toml` and the derived name.
#[test]
fn compositor_loads_project_definition_through_registry() {
    let sb = Sandbox::new("compositor-project");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("project-home");
    let file = dir.join(".podbox.toml");
    let derived = podbox::config::project::derived_project_name(&dir);
    // The base file alone would fail validation; the local override fixes it.
    std::fs::write(
        &file,
        "[image]\nbase = \"fedora:44\"\n\n[container]\nhome = \"placeholder\"\nmemory = \"bogus\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join(".podbox.local.toml"),
        format!(
            "[container]\nhome = \"{}\"\nmemory = \"2G\"\n",
            home.display()
        ),
    )
    .unwrap();
    let registry_file = sb
        .root
        .join("state/podbox/projects")
        .join(format!("{derived}.json"));
    std::fs::create_dir_all(registry_file.parent().unwrap()).unwrap();
    std::fs::write(
        &registry_file,
        serde_json::json!({
            "root": std::fs::canonicalize(&dir).unwrap(),
            "file": std::fs::canonicalize(&file).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let out = sb.run(&["compositor", &derived]);
    assert!(
        !out.status.success(),
        "no host socket exists in the sandbox"
    );
    let body = text(&out);
    assert!(
        body.contains("Host Wayland socket not found"),
        "project definition must load before the socket check: {body}"
    );
}

/// `serve` resolves project boxes through the registry and refuses to start
/// the host daemon for an untrusted project definition.
#[test]
fn serve_refuses_untrusted_project_definition() {
    let sb = Sandbox::new("serve-project");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("project-home");
    let file = dir.join(".podbox.toml");
    let derived = podbox::config::project::derived_project_name(&dir);
    std::fs::write(
        &file,
        "[image]\nbase = \"fedora:44\"\n\n[container]\nhome = \"placeholder\"\nmemory = \"bogus\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join(".podbox.local.toml"),
        format!(
            "[container]\nhome = \"{}\"\nmemory = \"2G\"\n",
            home.display()
        ),
    )
    .unwrap();
    let registry_file = sb
        .root
        .join("state/podbox/projects")
        .join(format!("{derived}.json"));
    std::fs::create_dir_all(registry_file.parent().unwrap()).unwrap();
    std::fs::write(
        &registry_file,
        serde_json::json!({
            "root": std::fs::canonicalize(&dir).unwrap(),
            "file": std::fs::canonicalize(&file).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let out = sb.run(&["serve", &derived]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("not trusted"), "{}", text(&out));
    assert!(
        sb.mutating_podman_calls().is_empty(),
        "trust refusal must occur before any mutating podman call"
    );
}
