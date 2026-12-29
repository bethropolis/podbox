#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Spawn-budget regression tests (spec 01/P0).
//!
//! Every podman invocation costs roughly 0.1–0.45 s of fork/exec latency,
//! so the number of podman processes a warm-path command spawns is part of
//! its user-visible performance. These tests pin the current budget with
//! the sandbox stub podman, which logs every invocation. Tighten the
//! budgets as specs 01/P1–P7 land; never loosen them without noting why.

mod sandbox;

use sandbox::{Sandbox, text};

/// Replace the sandbox podman stub with one that reports a running
/// container and answers the guest PATH probe, so the warm path is taken.
fn install_running_stub(sb: &Sandbox) {
    let log = sb.root.join("podman.log");
    let podman = sb.root.join("bin").join("podman");
    std::fs::write(
        &podman,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$*\" in\n  *'.State.Status'*) echo 'running stub-container-id';;\n  *'--refresh-path'*) echo '/usr/local/bin:/usr/bin:/bin';;\n  *'/run/podbox/path'*) echo '/usr/local/bin:/usr/bin:/bin';;\nesac\nexit 0\n",
            log.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&podman, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn warm_run_stays_within_podman_spawn_budget() {
    let sb = Sandbox::new("spawn-budget-run");
    sb.write_config("dev", "dev");
    install_running_stub(&sb);

    // `run` is the enter-shaped path that ends in a spawned (not
    // exec-replaced) podman process, so the whole flow is observable by
    // the stub: state inspect + guest PATH probe + the final exec.
    let out = sb.run(&["-C", "dev", "run", "true"]);
    assert!(out.status.success(), "{}", text(&out));

    let calls = sb.podman_calls();
    assert!(
        calls.iter().any(|c| c.starts_with("exec -d")),
        "expected the final background exec, got {calls:?}"
    );
    assert!(
        calls.len() <= 3,
        "warm `run` spawned {} podman processes, budget is 3: {calls:?}",
        calls.len()
    );
}

#[test]
fn dry_enter_preview_spawns_no_podman_processes() {
    let sb = Sandbox::new("spawn-budget-dry-enter");
    sb.write_config("dev", "dev");
    install_running_stub(&sb);

    let out = sb.run(&["-C", "dev", "--dry-run", "shell"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("podman exec"), "{}", text(&out));
    assert!(
        sb.podman_calls().is_empty(),
        "dry-run enter spawned podman processes: {:?}",
        sb.podman_calls()
    );
}
