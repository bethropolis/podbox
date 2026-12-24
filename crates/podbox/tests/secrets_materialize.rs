#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `source = "env"` / `source = "cmd"` secrets are materialized into the
//! podman secret store on `podbox enable` with the value on stdin only.

mod sandbox;

use sandbox::Sandbox;

#[cfg(unix)]
fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

const CONFIG: &str = r#"
[image]
base = "fedora:41"
name = "secbox"
[container]
name = "secbox"
home = "~/secbox"
[[security.secrets]]
name = "from_env"
source = "env"
path = "TEST_SECRET_ENV"
[[security.secrets]]
name = "from_cmd"
source = "cmd"
path = "echo cmd-secret-value"
"#;

/// Podman stub that records argv and captures `secret create` stdin into
/// `$PODMAN_STDIN_DIR/<secret-name>`.
fn install_stubs(sb: &Sandbox, stdin_dir: &std::path::Path) {
    std::fs::create_dir_all(stdin_dir).unwrap();
    std::fs::write(
        sb.root.join("bin/podman"),
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
if [ "$1" = "secret" ] && [ "$2" = "create" ]; then
  cat >> '{stdin}/'$4
fi
if [ "$1" = "version" ] || [ "$1" = "--version" ]; then echo "5.5.0"; fi
exit 0
"#,
            log = sb.root.join("podman.log").display(),
            stdin = stdin_dir.display(),
        ),
    )
    .unwrap();
    make_executable(&sb.root.join("bin/podman"));
    std::fs::write(sb.root.join("bin/systemctl"), "#!/bin/sh\nexit 0\n").unwrap();
    make_executable(&sb.root.join("bin/systemctl"));
}

#[test]
fn env_and_cmd_secrets_materialize_on_enable_and_never_leak_in_argv() {
    let sb = Sandbox::new("secret-enable");
    std::fs::write(sb.profiles().join("secbox.toml"), CONFIG).unwrap();
    let stdin_dir = sb.root.join("secret-stdin");
    install_stubs(&sb, &stdin_dir);
    let home = sb.root.join("home").to_string_lossy().into_owned();

    // Dry run only reports what would sync.
    let dry = sb.run_env(
        &["--dry-run", "enable", "secbox"],
        &[
            ("HOME", home.as_str()),
            ("TEST_SECRET_ENV", "env-secret-value"),
            ("PODMAN_STDIN_DIR", stdin_dir.to_str().unwrap()),
        ],
    );
    let dry_text = sandbox::text(&dry);
    assert!(dry.status.success(), "{dry_text}");
    assert!(
        dry_text.contains(
            "would: sync podman secret 'from_env' from environment variable 'TEST_SECRET_ENV'"
        ),
        "{dry_text}"
    );
    assert!(
        dry_text.contains("would: sync podman secret 'from_cmd' from the configured host command"),
        "{dry_text}"
    );
    assert!(
        !stdin_dir.join("from_env").exists(),
        "dry-run wrote a secret"
    );
    assert!(
        !stdin_dir.join("from_cmd").exists(),
        "dry-run wrote a secret"
    );

    // Real enable materializes both, values on stdin only.
    let out = sb.run_env(
        &["enable", "secbox", "--yes"],
        &[
            ("HOME", home.as_str()),
            ("TEST_SECRET_ENV", "env-secret-value"),
            ("PODMAN_STDIN_DIR", stdin_dir.to_str().unwrap()),
        ],
    );
    let text = sandbox::text(&out);
    assert!(out.status.success(), "{text}");
    assert_eq!(
        std::fs::read_to_string(stdin_dir.join("from_env")).unwrap(),
        "env-secret-value"
    );
    assert_eq!(
        std::fs::read_to_string(stdin_dir.join("from_cmd")).unwrap(),
        "cmd-secret-value",
        "trailing newline from the host command is trimmed"
    );
    let log = std::fs::read_to_string(sb.root.join("podman.log")).unwrap();
    assert!(log.contains("secret create --replace from_env -"), "{log}");
    assert!(log.contains("secret create --replace from_cmd -"), "{log}");
    assert!(
        !log.contains("env-secret-value") && !log.contains("cmd-secret-value"),
        "secret values must never appear in argv:\n{log}"
    );
    assert!(!text.contains("env-secret-value") && !text.contains("cmd-secret-value"));
}
