//! Stdin watchdog for interactive `enter` / `exec` sessions.
//!
//! Rootless `podman exec -it` relays the user's terminal into a freshly
//! allocated container-side pty. When the user's terminal closes, the client
//! keeps the container-side pty master open, so the shell inside the container
//! never sees a hangup and leaks as an orphaned PPID-0 process that also blocks
//! idle shutdown. The watchdog polls stdin for hangup and on detection SIGTERMs
//! (then SIGKILLs) the exec client, forcing podman to tear down the
//! container-side session.
//!
//! The watchdog is a detached child process (a fresh exec of this binary
//! running the hidden `internal-stdin-watchdog` subcommand) that watches the
//! CLI's pid — the pid the CLI then execve's into podman. It ignores
//! SIGHUP/SIGINT and exits as soon as its watched pid exits, so clean
//! sessions leave no residue.
//!
//! Only interactive sessions are guarded: `-it` requires a controlling TTY, and
//! non-TTY stdin is relayed as EOF by podman itself.
//!
//! Extracted from `runtime.rs` alongside the exec paths that spawn it.

use anyhow::Result;

use podbox::codegen::distros;

/// Spawn a background watchdog that terminates the `podman exec` client when the
/// user's terminal hangs up.
#[expect(
    clippy::disallowed_methods,
    reason = "detached self-spawn with custom stdio (stdin inherited, stdout/stderr null); no process helper spawns detached"
)]
pub(super) fn spawn_stdin_watchdog() {
    if !distros::is_tty() {
        return;
    }

    // The watchdog is a fresh exec of this binary running the hidden
    // `internal-stdin-watchdog` subcommand. Spawning (fork+exec) keeps the
    // child free of fork()-in-multi-threaded-process hazards: it starts from a
    // clean single-threaded process with no inherited locks or allocator state.
    let Ok(exe) = std::env::current_exe() else {
        return;
    };

    drop(
        std::process::Command::new(exe) // best effort: detached stdin watchdog; a failed spawn only loses the watchdog, not the session
            .arg("internal-stdin-watchdog")
            .arg(std::process::id().to_string())
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn(),
    );
}

/// Body of the `podbox internal-stdin-watchdog <pid>` subcommand.
///
/// Runs in a freshly exec'd, single-threaded process. Polls stdin for hangup
/// and the pidfd of `parent_pid`; exits when the parent goes away, SIGTERMs
/// (then SIGKILLs after 2s) the parent when stdin hangs up. Never returns
/// normally — always terminates via `std::process::exit`.
///
/// Public because `main` dispatches the hidden subcommand to it directly.
pub fn run_stdin_watchdog(parent_pid: u32) -> Result<()> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::process::{Pid, Signal, kill_process};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    // Swallow SIGHUP/SIGINT into a flag this loop never reads: the terminal
    // hangup that triggers us may also be delivered here, and we must survive
    // long enough to relay SIGTERM. Installing a handler (rather than
    // SIG_IGN) keeps the default disposition replaced either way; the poll
    // below already tolerates the resulting EINTR. The handler holds its own
    // Arc clone in the signal-hook registry, and `swallowed` stays alive for
    // the whole function regardless.
    let swallowed = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGHUP, signal_hook::consts::SIGINT] {
        if let Err(e) = signal_hook::flag::register(signal, Arc::clone(&swallowed)) {
            tracing::warn!("watchdog: signal handler registration failed: {e}");
        }
    }

    let Ok(raw_pid) = i32::try_from(parent_pid) else {
        std::process::exit(1);
    };
    let Some(parent_pid) = Pid::from_raw(raw_pid) else {
        std::process::exit(1);
    };

    let Ok(parent_fd) = podbox::process::open_pidfd(parent_pid.as_raw_pid()) else {
        std::process::exit(1);
    };

    let stdin = std::io::stdin();
    let mut fds = [
        PollFd::new(&stdin, PollFlags::HUP | PollFlags::ERR),
        PollFd::new(&parent_fd, PollFlags::IN),
    ];
    // 30 s tick: long enough to idle cheaply, short enough that a missed
    // wakeup cannot strand the session open-endedly.
    let tick = Timespec {
        tv_sec: 30,
        tv_nsec: 0,
    };

    loop {
        match poll(&mut fds, Some(&tick)) {
            Ok(0) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => std::process::exit(1),
            Ok(_) => {
                let parent_events = fds[1].revents();
                if parent_events.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                    // Parent exited — nothing left to watch.
                    std::process::exit(0);
                }

                let stdin_events = fds[0].revents();
                if stdin_events.intersects(PollFlags::HUP | PollFlags::ERR) {
                    let _ignored = kill_process(parent_pid, Signal::TERM); // best effort: escalating teardown of the parent; it may already have exited
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let _ignored = kill_process(parent_pid, Signal::KILL); // best effort: escalating teardown of the parent; it may already have exited
                    std::process::exit(0);
                }
            }
        }
    }
}
