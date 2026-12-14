#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Regression tests for spec 14/G1: interactive CLI tracing goes to stderr.
//!
//! Previously the journald layer was installed whenever the journal socket
//! was reachable (i.e. on every systemd host), so `podbox -v …` printed no
//! debug output in the terminal at all.

mod sandbox;

use sandbox::Sandbox;

fn stderr_of(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Clear ambient log env so the verbosity default is what is measured.
fn quiet_env() -> [(&'static str, &'static str); 2] {
    [("PODBOX_LOG", ""), ("RUST_LOG", "")]
}

#[test]
fn verbose_cli_writes_debug_to_stderr() {
    let sb = Sandbox::new("tracing-verbose");
    sb.write_config("dev", "dev");
    let out = sb.run_env(&["-v", "-C", "dev", "build", "--dry-run"], &quiet_env());
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr_of(&out)
    );
    let stderr = stderr_of(&out);
    assert!(
        stderr.contains("DEBUG"),
        "expected a DEBUG line on stderr, got:\n{stderr}"
    );
    assert!(
        stderr.contains("podbox starting"),
        "expected the startup debug line, got:\n{stderr}"
    );
}

#[test]
fn default_cli_suppresses_debug_output() {
    let sb = Sandbox::new("tracing-default");
    sb.write_config("dev", "dev");
    let out = sb.run_env(&["-C", "dev", "build", "--dry-run"], &quiet_env());
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr_of(&out)
    );
    let stderr = stderr_of(&out);
    assert!(
        !stderr.contains("DEBUG"),
        "debug output leaked at the default level:\n{stderr}"
    );
}

#[test]
fn podbox_log_env_enables_debug_without_verbose_flag() {
    let sb = Sandbox::new("tracing-env");
    sb.write_config("dev", "dev");
    let out = sb.run_env(
        &["-C", "dev", "build", "--dry-run"],
        &[("PODBOX_LOG", "debug")],
    );
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        stderr_of(&out)
    );
    let stderr = stderr_of(&out);
    assert!(
        stderr.contains("DEBUG"),
        "PODBOX_LOG=debug produced no stderr debug line:\n{stderr}"
    );
}
