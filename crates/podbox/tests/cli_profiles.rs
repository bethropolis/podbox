#![allow(clippy::unwrap_used, clippy::expect_used)]
//! User profile precedence, import, and export contracts.

mod support;

use std::path::PathBuf;

use support::Sandbox;

/// User configs win over bundled profiles: a `profiles/dev.toml` on disk
/// is what `profile export` and `create` use — not the bundled `dev`
/// template.
#[test]
fn user_config_wins_over_bundled_profile() {
    let sb = Sandbox::new(&["dev"]);
    // Sanity: the fixture really is on disk under that name.
    let out = sb
        .cmd()
        .args(["profile", "export", "dev"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("fedora:41"),
        "must print the user's dev.toml, got:\n{stdout}"
    );
    assert!(
        !stdout.contains("dev-latest"),
        "must not print the bundled dev template"
    );
}

/// `profile import` installs a file; re-import bails unless `--force`.
#[test]
fn profile_import_installs_and_force_overwrites() {
    let sb = Sandbox::new(&[]);
    let src = sb.dir.join("studio.toml");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/full.toml");
    std::fs::copy(&fixture, &src).unwrap();
    let target = sb.dir.join("podbox").join("profiles").join("studio.toml");

    let out = sb
        .cmd()
        .args(["profile", "import", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(target.is_file(), "import must stage profiles/studio.toml");

    let out = sb
        .cmd()
        .args(["profile", "import", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "second import must refuse to clobber"
    );

    let out = sb
        .cmd()
        .args(["profile", "import", src.to_str().unwrap(), "--force"])
        .output()
        .unwrap();
    assert!(out.status.success(), "--force must overwrite");
}

/// `profile export --output` writes the TOML to a file.
#[test]
fn profile_export_output_writes_file() {
    let sb = Sandbox::new(&["myenv"]);
    let dest = sb.dir.join("exported.toml");
    let out = sb
        .cmd()
        .args([
            "profile",
            "export",
            "myenv",
            "--output",
            dest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let body = std::fs::read_to_string(&dest).unwrap();
    assert!(body.contains("fedora:41"), "exported body:\n{body}");
}

/// `profile export --output` under `--dry-run` reports on stderr and writes
/// nothing.
#[test]
fn profile_export_output_respects_dry_run() {
    let sb = Sandbox::new(&["myenv"]);
    let dest = sb.dir.join("exported.toml");
    let out = sb
        .cmd()
        .args([
            "--dry-run",
            "profile",
            "export",
            "myenv",
            "--output",
            dest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dest.exists(), "dry-run must not write the export file");
    assert!(
        out.stdout.is_empty(),
        "dry-run must not print to stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("would: write profile"),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A config at the config-dir root (`~/.config/podbox/<name>.toml`) is no
/// longer discovered: only `profiles/<name>.toml` counts, so a root-level
/// `dev.toml` must not shadow the bundled `dev` profile.
#[test]
fn root_level_config_is_ignored() {
    let sb = Sandbox::new(&[]);
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/full.toml");
    std::fs::copy(&fixture, sb.dir.join("podbox").join("dev.toml")).unwrap();

    let out = sb
        .cmd()
        .args(["profile", "export", "dev"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("dev-latest"),
        "root-level dev.toml must be ignored; bundled template expected, got:\n{stdout}"
    );

    let out = sb.cmd().args(["find-definition", "dev"]).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "root-level config must not resolve"
    );
    assert!(
        out.stdout.is_empty(),
        "stdout must stay machine-clean on failure"
    );
}

/// `podbox migrate` is the one-shot path off the old root layout: it moves
/// root-level configs into `profiles/`, where discovery finds them again.
#[test]
fn migrate_moves_root_configs_to_profiles() {
    let sb = Sandbox::new(&[]);
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/full.toml");
    let root_cfg = sb.dir.join("podbox").join("alpha.toml");
    std::fs::copy(&fixture, &root_cfg).unwrap();

    let out = sb.cmd().args(["migrate"]).output().unwrap();
    assert!(
        out.status.success(),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let profiles_cfg = sb.dir.join("podbox").join("profiles").join("alpha.toml");
    assert!(
        profiles_cfg.is_file(),
        "migrate must stage profiles/alpha.toml"
    );
    assert!(
        !root_cfg.exists(),
        "migrate must remove the root-level file"
    );

    let out = sb
        .cmd()
        .args(["profile", "export", "alpha"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("fedora:41"),
        "migrated config must be the user's file, got:\n{stdout}"
    );
}

/// Org-wide system profiles (`/etc/podbox/profiles`, overridden here with
/// `PODBOX_SYSTEM_PROFILES_DIR`) sit between user profiles and bundled
/// templates: user > system > bundled.
#[test]
fn system_profiles_sit_between_user_and_bundled() {
    let sb = Sandbox::new(&[]);
    let user_dir = sb.dir.join("podbox").join("profiles");
    let sys_dir = sb.dir.join("system-profiles");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::create_dir_all(&sys_dir).unwrap();
    std::fs::write(sys_dir.join("org.toml"), "# system-org\n").unwrap();
    std::fs::write(sys_dir.join("dev.toml"), "# system-dev\n").unwrap();
    std::fs::write(user_dir.join("dev.toml"), "# user-dev\n").unwrap();
    std::fs::write(sys_dir.join("ubuntu.toml"), "# system-ubuntu\n").unwrap();
    std::fs::write(user_dir.join("shadowed.toml"), "# user-shadowed\n").unwrap();

    let run = |args: &[&str]| {
        let out = sb
            .cmd()
            .env("PODBOX_SYSTEM_PROFILES_DIR", &sys_dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // System-only profile resolves from the system layer.
    assert!(run(&["profile", "export", "org"]).contains("# system-org"));
    // System shadows a bundled template of the same name.
    assert!(run(&["profile", "export", "ubuntu"]).contains("# system-ubuntu"));
    // User still wins over system.
    assert!(run(&["profile", "export", "dev"]).contains("# user-dev"));
    // User-only profiles are untouched.
    assert!(run(&["profile", "export", "shadowed"]).contains("# user-shadowed"));

    let listed = run(&["profile", "list"]);
    assert!(
        listed
            .lines()
            .any(|l| l.starts_with("org") && l.contains("system")),
        "profile list must show system origin:\n{listed}"
    );
    assert!(
        listed
            .lines()
            .any(|l| l.starts_with("dev") && l.contains("user")),
        "profile list must show user origin:\n{listed}"
    );
}

/// `extends = "system:<name>"` forces the system layer (like `builtin:`
/// forces bundled), and `profile:<name>` walks the layered precedence.
#[test]
fn system_prefix_extends_ignores_user_shadowing() {
    let sb = Sandbox::new(&[]);
    let user_dir = sb.dir.join("podbox").join("profiles");
    let sys_dir = sb.dir.join("system-profiles");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::create_dir_all(&sys_dir).unwrap();
    let base = |name: &str| {
        format!(
            "[image]\nbase = \"fedora:41\"\nname = \"{name}\"\n\
             [container]\nname = \"{name}\"\nhome = \"~/{name}\"\n"
        )
    };
    std::fs::write(sys_dir.join("corp.toml"), base("corp")).unwrap();
    std::fs::write(user_dir.join("corp.toml"), base("user-corp")).unwrap();
    std::fs::write(user_dir.join("useronly.toml"), base("useronly")).unwrap();

    let child = |extends: &str| {
        let path = sb
            .dir
            .join(format!("child-{}.toml", extends.replace(':', "-")));
        std::fs::write(
            &path,
            format!(
                "extends = \"{extends}\"\n\
                 [container]\nname = \"child\"\nhome = \"~/child\"\n"
            ),
        )
        .unwrap();
        path
    };
    let image_name = |extends: &str| {
        let path = child(extends);
        let out = sb
            .cmd()
            .env("PODBOX_SYSTEM_PROFILES_DIR", &sys_dir)
            .args([
                "--debug",
                "--config",
                path.to_str().unwrap(),
                "config",
                "get",
                "image.name",
            ])
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // `system:` ignores the user's shadowing corp.toml.
    let (ok, stdout, stderr) = image_name("system:corp");
    assert!(ok, "system: extends failed:\n{stderr}");
    assert_eq!(stdout.trim(), "corp", "should use system corp:\n{stdout}");

    // `profile:` resolves user first (the layered precedence).
    let (ok, stdout, stderr) = image_name("profile:corp");
    assert!(ok, "profile: extends failed:\n{stderr}");
    assert_eq!(
        stdout.trim(),
        "user-corp",
        "should use user corp:\n{stdout}"
    );

    // `system:` never falls through to a user-only profile.
    let (ok, _, stderr) = image_name("system:useronly");
    assert!(!ok, "system:useronly must not resolve");
    assert!(
        stderr.contains("unknown system profile 'useronly'"),
        "expected a clear error, got:\n{stderr}"
    );
}
