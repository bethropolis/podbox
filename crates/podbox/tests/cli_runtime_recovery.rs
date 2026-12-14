#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Runtime recovery contracts for containers left in Podman's `removing`
//! state after systemd kills a stop before cleanup finishes.

mod sandbox;

use sandbox::Sandbox;

#[cfg(unix)]
fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Point the config's home inside the sandbox and choose the runtime layer.
fn write_config(sb: &Sandbox, quadlet: bool) -> std::path::PathBuf {
    let path = sb.write_config("android", "android");
    let mut config = podbox::config::Config::load(&path).unwrap();
    config.container.home = sb.root.join("home");
    config.lifecycle.quadlet = quadlet;
    std::fs::write(&path, toml::to_string_pretty(&config).unwrap()).unwrap();
    path
}

/// Podman stub: inspect cannot see a `removing` container, but `ps -a` can.
/// `rm -f --ignore` completes the removal and `start` recreates it.
fn write_stale_podman_stub(sb: &Sandbox) -> std::path::PathBuf {
    let state = sb.root.join("container-state");
    std::fs::write(&state, "removing\n").unwrap();
    let script = format!(
        r#"#!/bin/sh
LOG='{log}'
STATE='{state}'
echo "$@" >> "$LOG"
current=$(cat "$STATE" 2>/dev/null || true)
case "$1" in
  version) echo "6.2.1"; exit 0;;
  inspect)
    case "$*" in
      *".State.Status"*)
        case "$current" in
          removing) echo 'Error: getting container from store "deadbeef": container not known' >&2; exit 125;;
          running) echo 'running deadbeef1234'; exit 0;;
          *) echo 'no such container' >&2; exit 1;;
        esac;;
      *"--type image"*) echo '{{"podbox.guest_version":"0.9.9","podbox.protocol_version":"1"}}'; exit 0;;
      *) exit 0;;
    esac;;
  ps) [ -n "$current" ] && printf '%s\n' "$current"; exit 0;;
  rm) rm -f "$STATE"; exit 0;;
  start) printf 'running\n' > "$STATE"; exit 0;;
  image|exec|images|info|volume) exit 0;;
  *) exit 0;;
esac
"#,
        log = sb.root.join("podman.log").display(),
        state = state.display(),
    );
    std::fs::write(sb.root.join("bin/podman"), script).unwrap();
    make_executable(&sb.root.join("bin/podman"));

    std::fs::write(
        sb.root.join("bin/systemctl"),
        "#!/bin/sh\ncase \"$*\" in\n  *\"is-active\"*) exit 1;;\n  *) exit 0;;\nesac\n",
    )
    .unwrap();
    make_executable(&sb.root.join("bin/systemctl"));
    std::fs::write(sb.root.join("bin/loginctl"), "#!/bin/sh\nexit 1\n").unwrap();
    make_executable(&sb.root.join("bin/loginctl"));
    state
}

/// `container not known` is not a hard inspect failure: status should map the
/// listed `removing` state to the stable `stopped` label.
#[test]
fn status_reports_a_stuck_removing_container_as_stopped() {
    let sb = Sandbox::new("stale-status");
    write_config(&sb, false);
    write_stale_podman_stub(&sb);

    let out = sb.run(&["-C", "android", "status", "--output", "json"]);
    assert!(
        out.status.success(),
        "status failed: {}",
        sandbox::text(&out)
    );
    let value: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    assert_eq!(value["status"], "stopped");
}

/// Doctor must surface the stale handle and name the recovery command.
#[test]
fn doctor_warns_about_a_stuck_removing_container() {
    let sb = Sandbox::new("stale-doctor");
    write_config(&sb, false);
    write_stale_podman_stub(&sb);
    let home = sb.root.join("home");

    let out = sb.run_env(
        &["-C", "android", "doctor", "--output", "json"],
        &[("HOME", &home.to_string_lossy())],
    );
    let value: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    let check = value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "container state")
        .expect("doctor must report container state");
    assert_eq!(check["status"], "warn");
    assert!(
        check["message"]
            .as_str()
            .unwrap()
            .contains("podbox recover android")
    );
}

/// Starting clears the stale handle before recreating the container.
#[test]
fn start_clears_a_stuck_removing_container() {
    let sb = Sandbox::new("stale-start");
    write_config(&sb, false);
    write_stale_podman_stub(&sb);

    let out = sb.run(&["-C", "android", "exec", "--", "true"]);
    assert!(
        out.status.success(),
        "exec recovery failed: {}",
        sandbox::text(&out)
    );

    let calls = sb.podman_calls();
    let remove = calls
        .iter()
        .position(|call| call == "rm -f --ignore android")
        .unwrap_or_else(|| panic!("stale handle was not removed: {calls:?}"));
    let start = calls
        .iter()
        .position(|call| call == "start android")
        .unwrap_or_else(|| panic!("container was not recreated: {calls:?}"));
    assert!(remove < start, "remove must precede start: {calls:?}");
}
