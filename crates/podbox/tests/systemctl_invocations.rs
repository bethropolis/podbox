#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `systemctl` invocation-count contracts.
//!
//! `reset_failed` used to spawn one `systemctl` process per unit (six
//! sequential forks on every cold start / restart); it must now pass all
//! units to a single `systemctl --user reset-failed …` invocation.

mod sandbox;

use sandbox::Sandbox;

#[cfg(unix)]
fn make_executable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Write a Quadlet-managed config so `restart` goes through systemd (and
/// therefore `reset_failed`) instead of plain podman.
fn write_quadlet_config(sb: &Sandbox) {
    let path = sb.write_config("mybox", "mybox");
    let mut config = podbox::config::Config::load(&path).unwrap();
    config.lifecycle.quadlet = true;
    std::fs::write(&path, toml::to_string_pretty(&config).unwrap()).unwrap();
}

#[test]
fn restart_resets_failed_in_a_single_systemctl_invocation() {
    let sb = Sandbox::new("reset-failed-single");
    write_quadlet_config(&sb);

    // Stub systemctl so no real user manager is touched; log the calls.
    std::fs::write(
        sb.root.join("bin/systemctl"),
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\nexit 0\n",
            sb.root.join("systemctl.log").display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    make_executable(&sb.root.join("bin/systemctl"));

    let out = sb.run(&["restart", "mybox"]);
    assert!(
        out.status.success(),
        "restart failed: {}",
        sandbox::text(&out)
    );

    let syscalls = std::fs::read_to_string(sb.root.join("systemctl.log")).unwrap_or_default();
    let reset_failed: Vec<&str> = syscalls
        .lines()
        .filter(|line| line.contains("reset-failed"))
        .collect();
    assert_eq!(
        reset_failed.len(),
        1,
        "reset-failed must be a single systemctl invocation, systemctl saw: {syscalls:?}"
    );
    for unit in [
        "mybox.service",
        "mybox.socket",
        "mybox-host.service",
        "mybox-proxy.service",
        "mybox-compositor.service",
        "mybox-x11.service",
    ] {
        assert!(
            reset_failed[0].contains(unit),
            "single reset-failed invocation must name {unit}, got: {:?}",
            reset_failed[0]
        );
    }
}
