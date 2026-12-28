#![allow(clippy::unwrap_used, clippy::expect_used)]
mod sandbox;

use sandbox::Sandbox;

/// `--edit` on build/start/enter must open the config the command actually
/// runs against. It used to resolve only `-C`/auto-detect, so
/// `--config <path> build --edit` and `build <name> --edit` opened (or
/// failed on) the wrong file.
#[test]
fn edit_uses_positional_name() {
    let sb = Sandbox::new("edit");
    sb.write_config("aaa", "aaa");
    sb.write_config("mybox", "mybox");

    let out = sb.run(&["--dry-run", "build", "mybox", "--edit"]);
    let text = sandbox::text(&out);
    assert!(out.status.success(), "build --edit failed: {text}");
    assert!(
        text.contains("mybox.toml"),
        "--edit must open the positional container's config, got: {text}"
    );
    assert!(
        !text.contains("aaa.toml"),
        "--edit must not fall back to another config, got: {text}"
    );
}

/// An explicit `--config` path wins over every name lookup.
#[test]
fn edit_uses_explicit_config_path() {
    let sb = Sandbox::new("edit-config");
    sb.write_config("aaa", "aaa");
    let custom = sb.write_config("custom", "custom");

    let out = sb.run(&[
        "--config",
        &custom.to_string_lossy(),
        "--dry-run",
        "start",
        "--edit",
    ]);
    let text = sandbox::text(&out);
    assert!(out.status.success(), "start --edit failed: {text}");
    assert!(
        text.contains("custom.toml"),
        "--edit must open the explicit --config file, got: {text}"
    );
}

/// `podbox edit` itself honours `--config` and under `--dry-run` reports on
/// stderr like every other would-action, leaving stdout empty.
#[test]
fn edit_command_honours_config_and_dry_run_uses_stderr() {
    let sb = Sandbox::new("edit-cmd-config");
    sb.write_config("aaa", "aaa");
    let custom = sb.write_config("custom", "custom");

    let out = sb.run(&["--config", &custom.to_string_lossy(), "--dry-run", "edit"]);
    assert!(out.status.success(), "edit failed: {}", sandbox::text(&out));
    assert!(
        out.stdout.is_empty(),
        "dry-run output must stay off stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("would: open"), "stderr: {stderr}");
    assert!(stderr.contains("custom.toml"), "stderr: {stderr}");
}

/// The active context seeds `--edit` and `podbox edit` with several configs.
#[test]
fn edit_uses_active_context() {
    let sb = Sandbox::new("edit-active");
    sb.write_config("aaa", "aaa");
    sb.write_config("mybox", "mybox");
    let out = sb.run(&["use", "mybox"]);
    assert!(out.status.success(), "{}", sandbox::text(&out));

    let out = sb.run(&["--dry-run", "build", "--edit"]);
    let text = sandbox::text(&out);
    assert!(out.status.success(), "build --edit failed: {text}");
    assert!(text.contains("mybox.toml"), "{text}");
    assert!(!text.contains("aaa.toml"), "{text}");

    let out = sb.run(&["--dry-run", "edit"]);
    let text = sandbox::text(&out);
    assert!(out.status.success(), "edit failed: {text}");
    assert!(text.contains("mybox.toml"), "{text}");
    assert!(!text.contains("aaa.toml"), "{text}");
}

/// `edit --rebuild` applies the project trust gate before building.
#[test]
fn edit_rebuild_refuses_untrusted_project() {
    let sb = Sandbox::new("edit-rebuild-trust");
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("boxed-home");
    let file = dir.join(".podbox.toml");
    std::fs::write(
        &file,
        format!(
            "[image]\nbase = \"fedora:44\"\nname = \"projbox\"\n\n\
             [container]\nname = \"projbox\"\nhome = \"{}\"\n",
            home.display()
        ),
    )
    .unwrap();

    let editor = sb.root.join("fake-editor.sh");
    std::fs::write(
        &editor,
        "#!/bin/sh\nsed -i 's/fedora:44/fedora:45/' \"$1\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let out = sb.run_env_in(
        &dir,
        &["edit", "--rebuild"],
        &[("EDITOR", editor.to_str().unwrap())],
    );
    assert_eq!(out.status.code(), Some(2), "{}", sandbox::text(&out));
    assert!(
        sandbox::text(&out).contains("not trusted"),
        "{}",
        sandbox::text(&out)
    );
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("fedora:45"),
        "the editor should have run before the rebuild gate"
    );
    assert!(
        sb.mutating_podman_calls().is_empty(),
        "rebuild must not run before the project is trusted"
    );
}
