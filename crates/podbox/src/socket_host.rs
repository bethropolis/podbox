use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Context as _;

use crate::config::Config;
use crate::config::validation::parse_idle_timeout_secs;
use crate::protocol::{HostMessage, write_frame};

mod actions;
mod conn;
mod cwd_map;
mod handlers;
mod handshake;
mod monitor;
mod sessions;

pub use actions::{HostActions, SystemActions};
pub use cwd_map::CwdMap;

use conn::handle_connection;
use monitor::listen_fd;
use sessions::peer_is_in_host_userns;

/// Name the binary that provides the `internal-tty-exec` helper used for
/// tty host-exec children.
///
/// The daemon normally re-execs its own binary. In-process tests run the
/// connection handler inside the libtest harness, where `current_exe` has
/// no helper entry point, so they point this at the real `podbox` binary.
/// The first call wins; production never calls this.
#[doc(hidden)]
pub fn set_tty_helper_exe(exe: std::path::PathBuf) {
    handlers::set_tty_helper_exe(exe);
}

/// Maximum consecutive failed negotiations (bad hello, unauthenticated
/// privileged message, malformed frame) before the connection is dropped.
const MAX_NEGOTIATION_FAILURES: u32 = 5;

/// Max number of concurrent host threads handling guest connections.
const MAX_CONCURRENT: usize = 4;

/// Extra slots beyond [`MAX_CONCURRENT`] reserved for host-side peers:
/// doctor probes, which pass `peer_is_in_host_userns`. A pool full of
/// guest connections (silent squatters are bounded by `HELLO_DEADLINE`,
/// but a valid Hello holds a slot for as long as its handler runs) must
/// not starve host control traffic.
const HOST_OVERFLOW: usize = 2;

/// How many connections may be in flight at once: [`MAX_CONCURRENT`] for
/// guest peers plus the host-side overflow. Kept together so the accept
/// loop reads them as one admission budget.
struct PeerLimits {
    max: usize,
    overflow: usize,
}

/// How often the host sends a keepalive `Ping` to a connected guest.
const PING_INTERVAL: Duration = Duration::from_mins(1);

/// A new connection must send `Hello` within this long, or it is closed. A
/// silent peer then holds a slot for seconds rather than indefinitely.
pub(crate) const HELLO_DEADLINE: Duration = Duration::from_secs(5);

/// Once a frame has started, the rest of it must arrive within this long.
pub(crate) const FRAME_DEADLINE: Duration = Duration::from_secs(10);

/// Shared mutable state between all connections.
pub(crate) struct SharedState {
    /// Container name, for `systemctl stop` on idle timeout.
    pub(crate) container_name: String,
    /// Idle timeout in seconds (0 = disabled).
    pub(crate) idle_timeout_secs: u64,
    /// Whether this process was launched via systemd socket activation
    /// (`LISTEN_PID`/`LISTEN_FDS` set). If true, the process may
    /// self-terminate on idle timeout — systemd will re-spawn it via
    /// socket activation on the next connection.
    pub(crate) was_socket_activated: bool,
    /// In-flight host-exec requests across all connections, bounded by
    /// [`MAX_HOST_EXEC_CONCURRENT`]. See [`SharedState::try_acquire`].
    pub(crate) host_exec_in_flight: AtomicUsize,
}

/// How many `host_exec` requests may run at once across all connections.
///
/// Streaming host-exec children can run for minutes. Without a budget a
/// few such guests could occupy every connection slot (bounded by
/// [`MAX_CONCURRENT`]) and starve the cheap request classes — notify,
/// clipboard, doctor probes — behind the same pool. Two keeps headroom
/// for the cheap classes while still allowing parallel host commands.
pub(crate) const MAX_HOST_EXEC_CONCURRENT: usize = 2;

/// Release token for a taken budget slot. Dropping it — on return,
/// `continue`, or unwind out of the dispatch arm — returns the slot, so
/// the holder only has to keep it alive for the request's duration.
pub(crate) struct HostExecGuard {
    state: Arc<SharedState>,
}

impl Drop for HostExecGuard {
    fn drop(&mut self) {
        self.state
            .host_exec_in_flight
            .fetch_sub(1, Ordering::Relaxed);
    }
}

impl SharedState {
    /// Try to take a host-exec budget slot.
    ///
    /// Refused (`None`) once [`MAX_HOST_EXEC_CONCURRENT`] requests are in
    /// flight. The caller holds the returned guard until the request
    /// finishes and answers `None` with the existing `busy` error
    /// (`HostMessage::Error`, code `"busy"`), mirroring the accept-loop
    /// pool refusal. Other message classes are not budgeted: the
    /// accept-loop total cap already bounds them, and the host-exec cap
    /// reserves the remaining slots for them.
    pub(crate) fn try_acquire_host_exec(self: &Arc<Self>) -> Option<HostExecGuard> {
        let counter = &self.host_exec_in_flight;
        // CAS loop: two guests racing for the last slot must not both
        // win it (a load/check/store could overshoot).
        let mut current = counter.load(Ordering::Relaxed);
        loop {
            if current >= MAX_HOST_EXEC_CONCURRENT {
                return None;
            }
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
        Some(HostExecGuard {
            state: Arc::clone(self),
        })
    }
}

/// Serve one guest connection with the real message loop and the given host
/// actions. [`run`] uses the same loop with [`SystemActions`]. This entry point
/// lets the protocol tests drive that loop over a socket pair with a fake; the
/// cwd map is passed explicitly so tests can pin the container's mounts.
pub fn serve_connection(
    stream: &mut UnixStream,
    config: &Config,
    container_name: &str,
    actions: &dyn HostActions,
    cwd_map: &CwdMap,
) -> anyhow::Result<()> {
    let state = Arc::new(SharedState {
        container_name: container_name.to_string(),
        idle_timeout_secs: parse_idle_timeout_secs(&config.lifecycle.idle_timeout),
        was_socket_activated: false,
        host_exec_in_flight: AtomicUsize::new(0),
    });
    handle_connection(stream, config, &state, actions, cwd_map)
}

/// Whether a new connection may be accepted with `active` connections
/// already in flight. Guest peers are capped at `max`; host-side peers
/// may additionally use `overflow` reserved slots.
fn connection_allowed(active: usize, max: usize, overflow: usize, peer_is_host: bool) -> bool {
    active < max || (peer_is_host && active < max + overflow)
}

/// Empty the shutdown pipe (created non-blocking in [`run`]) so a later
/// loop pass does not spin on a stale wakeup. The `shutdown` flag check is
/// authoritative — the flag handler runs before the pipe write — so
/// draining is hygiene only and read errors simply end the drain.
fn drain_shutdown_pipe(fd: &OwnedFd) {
    let mut buf = [0u8; 64];
    loop {
        match rustix::io::read(fd, &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

/// Shutdown sequence shared by both wake paths: close the listener, then
/// join every connection thread. A panicked thread is worth a warning —
/// its connection died with it — but never blocks the drain.
fn drain_connections(listener: UnixListener, handles: Vec<std::thread::JoinHandle<()>>) {
    drop(listener);
    for h in handles {
        if h.join().is_err() {
            tracing::warn!("podbox: a connection thread panicked during shutdown");
        }
    }
}

/// The accept loop behind [`run`]: accept, enforce the connection cap with
/// reserved host slots, and hand each connection to a thread running the
/// real message loop.
///
/// Blocking `poll` over the listener and the shutdown pipe replaces the
/// old non-blocking accept + 200 ms sleep: a connection arriving on an
/// idle host is accepted at once instead of waiting out the tick, and an
/// idle host takes no periodic wakeups. `shutdown_read` must be
/// non-blocking (see [`run`]); it is written by the SIGTERM/SIGINT
/// handlers, which also set `shutdown`, so both wake paths (pipe
/// readable, or poll interrupted by the signal) end the loop the same
/// way. The flag is still re-checked every pass, preserving the exact
/// semantics of the previous tick-based loop.
///
/// `classify_host_peer` decides whether a fresh connection is host-side
/// (production: [`peer_is_in_host_userns`]); it is a parameter so tests can
/// script the peer mix without joining new user namespaces.
#[expect(
    clippy::too_many_arguments,
    reason = "accept-loop inputs are threaded individually from run()"
)]
fn accept_loop(
    listener: UnixListener,
    config: &Config,
    state: &Arc<SharedState>,
    shutdown: &AtomicBool,
    shutdown_read: &OwnedFd,
    classify_host_peer: &dyn Fn(&UnixStream) -> bool,
    limits: PeerLimits,
    cwd_map: &Arc<CwdMap>,
) -> anyhow::Result<()> {
    listener.set_nonblocking(true)?;

    let mut handles: Vec<std::thread::JoinHandle<()>> = Vec::new();

    loop {
        if shutdown.load(Ordering::Relaxed) {
            tracing::info!("podbox: shutdown requested, draining connections...");
            drain_connections(listener, handles);
            return Ok(());
        }

        let mut fds = [
            rustix::event::PollFd::new(&listener, rustix::event::PollFlags::IN),
            rustix::event::PollFd::new(shutdown_read, rustix::event::PollFlags::IN),
        ];
        match rustix::event::poll(&mut fds, None) {
            Ok(_) => {}
            // A caught signal interrupts poll on Linux even with
            // SA_RESTART; the loop-top flag check turns it into shutdown.
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                tracing::error!("socket poll failed: {}", e);
                break;
            }
        }

        if fds[1].revents().intersects(
            rustix::event::PollFlags::IN
                | rustix::event::PollFlags::HUP
                | rustix::event::PollFlags::ERR,
        ) {
            drain_shutdown_pipe(shutdown_read);
            if shutdown.load(Ordering::Relaxed) {
                continue;
            }
            // Pipe-only wake (no flag): today only the signal handlers
            // write here, and they set the flag first, so this is a
            // defensive path — treat a shutdown-pipe wake as shutdown
            // rather than blocking in poll forever on a drained pipe.
            tracing::info!("podbox: shutdown requested, draining connections...");
            drain_connections(listener, handles);
            return Ok(());
        }

        if !fds[0].revents().contains(rustix::event::PollFlags::IN) {
            // Readiness was shutdown-only (handled above) or spurious;
            // re-check the flag and re-poll.
            continue;
        }

        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false)?;
                handles.retain_mut(|h| !h.is_finished());

                if !connection_allowed(
                    handles.len(),
                    limits.max,
                    limits.overflow,
                    classify_host_peer(&stream),
                ) {
                    // Say so, rather than dropping the peer silently. The guest
                    // retries on its own; a silent drop looks like a dead host.
                    tracing::warn!(
                        "refusing connection: {} concurrent clients already in flight",
                        handles.len()
                    );
                    drop(write_frame(
                        // best effort: the peer may already be gone; the refusal/failure was already logged
                        &mut stream,
                        &HostMessage::Error {
                            reason: "busy: too many concurrent connections".into(),
                            code: Some("busy".into()),
                        },
                    ));
                    continue;
                }

                let cfg = config.clone();
                let state = Arc::clone(state);
                let cwd_map = Arc::clone(cwd_map);
                let handle = std::thread::spawn(move || {
                    if let Err(e) =
                        handle_connection(&mut stream, &cfg, &state, &SystemActions, &cwd_map)
                    {
                        tracing::error!("error handling connection: {}", e);
                    }
                });
                handles.push(handle);
            }
            // Level-triggered poll said readable but accept found nothing
            // (spurious readiness): loop back to poll instead of sleeping.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                tracing::error!("socket accept failed: {}", e);
                break;
            }
        }
    }

    Ok(())
}

/// Run the host socket server for a container.
pub fn run(socket_path: &Path, config: &Config, container_name: &str) -> anyhow::Result<()> {
    // SIGTERM/SIGINT set this flag; the accept loop checks it every pass.
    let shutdown = crate::protocol::sysutil::install_shutdown_signal_handler();

    // Self-pipe waking the accept loop's blocking poll: the flag handler
    // above sets `shutdown`, and these additional handlers write a byte
    // so the poll returns at once on SIGTERM/SIGINT instead of waiting
    // for the next connection. Registration failure is not fatal — poll
    // still returns EINTR when the flag handler runs (Linux never
    // restarts poll) and the loop-top flag check does the rest — so it
    // is logged and the flag-only wake path carries on.
    let (shutdown_read, shutdown_write) = rustix::pipe::pipe_with(
        rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK,
    )
    .context("creating shutdown pipe for socket host")?;
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        let write_end = shutdown_write
            .try_clone()
            .context("cloning shutdown pipe write end")?;
        if let Err(e) = signal_hook::low_level::pipe::register(sig, write_end) {
            tracing::warn!("failed to register shutdown pipe for signal {sig}: {e}");
        }
    }
    drop(shutdown_write);

    let config = config.clone();
    let path = socket_path.to_path_buf();
    let idle_timeout_secs = parse_idle_timeout_secs(&config.lifecycle.idle_timeout);

    let activation_fd = listen_fd();
    let was_socket_activated = activation_fd.is_some();
    let listener = match activation_fd {
        Some(fd) => {
            // `adopt_listen_fd` validates the activation fd (fd >= 3,
            // `LISTEN_PID` naming this process, socket + listening) before
            // taking ownership; see its SAFETY note in `process::fds`.
            let listener = crate::process::adopt_listen_fd(fd)?;
            // `set_cloexec` runs before any child is spawned, so host-exec
            // commands, `xdg-open` and `wl-copy` never inherit the listener.
            crate::process::set_cloexec(listener.as_fd())?;
            listener
        }
        None => {
            drop(std::fs::remove_file(&path)); // best effort: stale socket cleanup before bind; a survivor fails loudly at bind
            UnixListener::bind(&path)?
        }
    };

    // The container → host cwd map the fd-passing session consults.
    let cwd_map = Arc::new(CwdMap::for_daemon(&config));

    let state = Arc::new(SharedState {
        container_name: container_name.to_string(),
        idle_timeout_secs,
        was_socket_activated,
        host_exec_in_flight: AtomicUsize::new(0),
    });

    accept_loop(
        listener,
        &config,
        &state,
        &shutdown,
        &shutdown_read,
        &peer_is_in_host_userns,
        PeerLimits {
            max: MAX_CONCURRENT,
            overflow: HOST_OVERFLOW,
        },
        &cwd_map,
    )
}

#[cfg(test)]
mod tests {
    use super::handlers::{MAX_URI_LEN, UriError, validate_host_exec_args, validate_uri};
    use super::handshake::{has_cap, note_failure};
    use crate::config::types::DEFAULT_ALLOWED_URI_SCHEMES;
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    // ── validate_uri tests ──

    /// The default (unconfigured) allowlist shape used by every request
    /// before the operator widens `integration.xdg_open.allowed_schemes`.
    fn default_schemes() -> Vec<String> {
        DEFAULT_ALLOWED_URI_SCHEMES
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn ok(uri: &str) -> String {
        validate_uri(uri, &default_schemes())
            .unwrap_or_else(|e| panic!("{uri:?} should be accepted: {e}"))
    }

    #[test]
    fn allows_http_https_mailto() {
        assert_eq!(ok("https://example.com"), "https://example.com");
        assert_eq!(ok("http://example.com"), "http://example.com");
        assert_eq!(ok("mailto:a@b"), "mailto:a@b");
    }

    #[test]
    fn refuses_schemes_outside_the_allowlist() {
        for uri in [
            "smb://attacker/share",
            "archive://file%3A%2F%2F%2Fhome%2Fuser",
            "trash:///",
            "recent:///",
            "computer:///",
            "steam://run/1",
            "vscode://file/etc/passwd",
            "sftp://host/",
            "davs://host/",
            "file:///etc/passwd",
            "FILE:///etc/passwd",
            "javascript:alert(1)",
            "ms-settings:display",
        ] {
            assert!(
                matches!(
                    validate_uri(uri, &default_schemes()),
                    Err(UriError::SchemeNotAllowed { .. })
                ),
                "{uri:?} should be refused by scheme"
            );
        }
    }

    #[test]
    fn configured_scheme_is_accepted_and_the_refusal_names_it() {
        let schemes = vec!["smb".to_string(), "http".to_string()];
        assert_eq!(
            validate_uri("smb://host/share", &schemes).unwrap(),
            "smb://host/share",
            "an explicitly configured scheme must open"
        );
        // The refusal lists the configured allowlist, not the built-in one.
        let err = validate_uri("steam://run/1", &schemes).unwrap_err();
        let UriError::SchemeNotAllowed { scheme, allowed } = err else {
            panic!("expected a scheme refusal, got {err:?}")
        };
        assert_eq!(scheme, "steam");
        assert_eq!(allowed, schemes);
        // Still case-insensitive for a configured entry.
        assert!(validate_uri("SMB://host/share", &schemes).is_ok());
    }

    #[test]
    fn web_urls_without_a_host_are_refused_for_any_configured_list() {
        let schemes = vec!["smb".to_string()];
        // A configured non-web scheme does not need a host...
        assert_eq!(
            validate_uri("smb:mailbox", &schemes).unwrap(),
            "smb:mailbox"
        );
        // ...but http/https always do, web or not configured.
        assert_eq!(
            validate_uri("https://", &default_schemes()),
            Err(UriError::Malformed)
        );
    }

    #[test]
    fn refuses_paths_and_empty_input() {
        assert_eq!(
            validate_uri("/etc/passwd", &default_schemes()),
            Err(UriError::Malformed)
        );
        assert_eq!(
            validate_uri("../foo", &default_schemes()),
            Err(UriError::Malformed)
        );
        assert_eq!(validate_uri("", &default_schemes()), Err(UriError::Empty));
        assert_eq!(
            validate_uri("   ", &default_schemes()),
            Err(UriError::Empty)
        );
    }

    #[test]
    fn refuses_control_characters_and_oversized_input() {
        assert_eq!(
            validate_uri("https://example.com/\nrm", &default_schemes()),
            Err(UriError::ControlCharacter)
        );
        assert_eq!(
            validate_uri("https://example.com/\0", &default_schemes()),
            Err(UriError::ControlCharacter)
        );
        let long = format!("https://example.com/{}", "a".repeat(MAX_URI_LEN));
        assert_eq!(
            validate_uri(&long, &default_schemes()),
            Err(UriError::TooLong)
        );
    }

    #[test]
    fn refuses_web_urls_without_a_host() {
        assert_eq!(
            validate_uri("https://", &default_schemes()),
            Err(UriError::Malformed)
        );
    }

    #[test]
    fn wraps_bare_domain() {
        assert_eq!(ok("example.com"), "https://example.com");
    }

    #[test]
    fn trims_whitespace() {
        assert_eq!(ok("  https://example.com  "), "https://example.com");
    }

    // ── validate_host_exec_args tests ──

    #[test]
    fn accepts_plain_args() {
        assert!(validate_host_exec_args(&["ls".into()]).is_ok());
        assert!(validate_host_exec_args(&["ls".into(), "-la".into(), "/tmp".into()]).is_ok());
        assert!(validate_host_exec_args(&["git".into(), "log".into(), "--oneline".into()]).is_ok());
    }

    #[test]
    fn rejects_shell_metacharacters() {
        assert!(validate_host_exec_args(&["echo".into(), "foo;bar".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "foo|bar".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "foo&bar".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "$PATH".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "`ls`".into()]).is_err());
    }

    #[test]
    fn rejects_redirection_operators() {
        assert!(validate_host_exec_args(&["cat".into(), "<file".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), ">file".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), ">>file".into()]).is_err());
    }

    #[test]
    fn rejects_glob_and_brace_chars() {
        assert!(validate_host_exec_args(&["ls".into(), "*.rs".into()]).is_err());
        assert!(validate_host_exec_args(&["ls".into(), "file?".into()]).is_err());
        assert!(validate_host_exec_args(&["ls".into(), "[abc]".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "{a,b}".into()]).is_err());
    }

    #[test]
    fn rejects_subshell_and_escape_chars() {
        assert!(validate_host_exec_args(&["echo".into(), "$(whoami)".into()]).is_err());
        assert!(validate_host_exec_args(&["echo".into(), "line1\nline2".into()]).is_err());
    }

    #[test]
    fn rejects_restricted_flag_patterns() {
        assert!(validate_host_exec_args(&["git".into(), "--exec-path=/tmp".into()]).is_err());
        assert!(validate_host_exec_args(&["git".into(), "--config=user.name".into()]).is_err());
        assert!(validate_host_exec_args(&["vim".into(), "--plugin=malicious".into()]).is_err());
        assert!(validate_host_exec_args(&["python".into(), "--load=malicious".into()]).is_err());
        assert!(validate_host_exec_args(&["python".into(), "--module=malicious".into()]).is_err());
        assert!(validate_host_exec_args(&["git".into(), "--remote=evil".into()]).is_err());
        assert!(
            validate_host_exec_args(&[
                "ssh".into(),
                "-o".into(),
                "StrictHostKeyChecking=no".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn restricted_flag_detection_is_case_insensitive() {
        assert!(validate_host_exec_args(&["git".into(), "--EXEC-PATH=/tmp".into()]).is_err());
        assert!(validate_host_exec_args(&["GIT".into(), "--Config=evil".into()]).is_err());
    }

    #[test]
    fn does_not_restrict_safe_flags() {
        assert!(validate_host_exec_args(&["git".into(), "--exec".into()]).is_ok());
        assert!(
            validate_host_exec_args(&["git".into(), "--exec-path-is-ok".into()]).is_err(),
            "--exec-path prefix still blocked"
        );
        assert!(validate_host_exec_args(&["ls".into(), "--color=auto".into()]).is_ok());
        assert!(validate_host_exec_args(&["cargo".into(), "--offline".into()]).is_ok());
    }

    #[test]
    fn rejects_empty_args_gracefully() {
        assert!(
            validate_host_exec_args(&[String::new()]).is_ok(),
            "empty string is not a metachar"
        );
    }

    #[test]
    fn ascii_lowercase_only() {
        assert!(validate_host_exec_args(&["git".into(), "--EXEC-PATH=".into()]).is_err());
        assert!(
            validate_host_exec_args(&["git".into(), "--\u{0130}".into()]).is_ok(),
            "Turkish \u{0130} is non-ASCII"
        );
    }

    // ── has_cap tests ──

    #[test]
    fn has_cap_none_negotiated_rejects() {
        assert!(!has_cap(&None, crate::protocol::CAP_NOTIFY));
        assert!(!has_cap(&None, crate::protocol::CAP_CLIPBOARD));
    }

    #[test]
    fn has_cap_accepts_negotiated() {
        let caps = HashSet::from(["notify".to_string(), "clipboard".to_string()]);
        let negotiated = Some(caps);
        assert!(has_cap(&negotiated, crate::protocol::CAP_NOTIFY));
        assert!(has_cap(&negotiated, crate::protocol::CAP_CLIPBOARD));
        assert!(!has_cap(&negotiated, crate::protocol::CAP_XDG_OPEN));
        assert!(!has_cap(&negotiated, crate::protocol::CAP_HOST_EXEC));
    }

    // ── note_failure tests ──

    fn socket_pair() -> (
        std::os::unix::net::UnixStream,
        std::os::unix::net::UnixStream,
    ) {
        std::os::unix::net::UnixStream::pair().expect("socketpair")
    }

    #[test]
    fn note_failure_is_false_below_threshold() {
        let (mut server, _client) = socket_pair();
        let mut failures: u32 = 0;
        for _ in 0..(super::MAX_NEGOTIATION_FAILURES - 1) {
            assert!(!note_failure(&mut server, &mut failures, "probe"));
        }
        assert_eq!(failures, super::MAX_NEGOTIATION_FAILURES - 1);
    }

    #[test]
    fn note_failure_drops_after_threshold() {
        let (mut server, mut client) = socket_pair();
        let mut failures: u32 = 0;
        for _ in 0..(super::MAX_NEGOTIATION_FAILURES - 1) {
            assert!(!note_failure(&mut server, &mut failures, "probe"));
        }
        assert!(note_failure(&mut server, &mut failures, "probe"));
        assert_eq!(failures, super::MAX_NEGOTIATION_FAILURES);

        // Every failure was answered with a typed Error frame.
        use crate::protocol::read_frame;
        for _ in 0..super::MAX_NEGOTIATION_FAILURES {
            let bytes = read_frame(&mut client).unwrap().expect("error frame");
            let msg: crate::protocol::HostMessage = serde_json::from_slice(&bytes).unwrap();
            assert!(matches!(
                msg,
                crate::protocol::HostMessage::Error { reason, .. } if reason == "probe"
            ));
        }
    }

    // ── connection admission tests ──

    #[test]
    fn guest_pool_is_capped_and_host_peers_use_reserved_slots() {
        // max = 4 shared slots, 2 reserved for host-side peers.
        assert!(super::connection_allowed(0, 4, 2, false));
        assert!(super::connection_allowed(3, 4, 2, false));
        assert!(!super::connection_allowed(4, 4, 2, false));
        assert!(!super::connection_allowed(9, 4, 2, false));
        assert!(super::connection_allowed(4, 4, 2, true));
        assert!(super::connection_allowed(5, 4, 2, true));
        assert!(!super::connection_allowed(6, 4, 2, true));
    }

    /// Drive the real accept loop with a scripted guest/host peer mix: with
    /// one shared slot, the first guest is accepted, the second is told the
    /// pool is busy, a host-side peer still gets a reserved slot, and a
    /// freed slot admits guests again.
    #[test]
    fn host_peer_is_accepted_when_the_guest_pool_is_full() {
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("serve.sock");
        let listener = UnixListener::bind(&path).unwrap();

        let config = crate::config::Config::embedded();
        let state = Arc::new(super::SharedState {
            container_name: "dev".into(),
            idle_timeout_secs: 0,
            was_socket_activated: false,
            host_exec_in_flight: AtomicUsize::new(0),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        // Same non-blocking pipe `run` builds: the read end is polled by
        // the loop, the test writes to the other end to stop it.
        let (shutdown_read, shutdown_write) = rustix::pipe::pipe_with(
            rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK,
        )
        .unwrap();
        let next = AtomicUsize::new(0);
        // Peer class per accepted connection, in order.
        let classes = [false, false, true, false];
        let classify = move |_: &UnixStream| {
            let i = next.fetch_add(1, Ordering::SeqCst);
            classes[i.min(classes.len() - 1)]
        };

        let shutdown_loop = Arc::clone(&shutdown);
        let cwd = super::CwdMap::for_daemon(&config);
        let worker = std::thread::spawn(move || {
            super::accept_loop(
                listener,
                &config,
                &state,
                &shutdown_loop,
                &shutdown_read,
                &classify,
                super::PeerLimits {
                    max: 1,
                    overflow: 1,
                },
                &std::sync::Arc::new(cwd),
            )
        });

        fn connect(path: &std::path::Path) -> UnixStream {
            let stream = UnixStream::connect(path).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            stream
        }

        fn hello(stream: &mut UnixStream) {
            // A refused connection is closed by the server as soon as it
            // is accepted, possibly before this write lands (the busy
            // reply is already buffered for `reply_kind` to read).
            drop(crate::protocol::write_frame(
                stream,
                &crate::protocol::GuestMessage::Hello {
                    protocol_version: crate::protocol::PROTOCOL_VERSION,
                    guest_version: "test".into(),
                    container: "dev".into(),
                    capabilities: vec![],
                },
            ));
        }

        fn reply_msg(stream: &mut UnixStream) -> crate::protocol::HostMessage {
            let bytes = crate::protocol::read_frame(stream)
                .unwrap()
                .expect("server closed the connection");
            serde_json::from_slice(&bytes).unwrap()
        }

        fn reply_kind(stream: &mut UnixStream) -> String {
            match reply_msg(stream) {
                crate::protocol::HostMessage::HelloAck { .. } => "ack".into(),
                crate::protocol::HostMessage::Error { reason, .. } => format!("error:{reason}"),
                other => panic!("unexpected reply: {other:?}"),
            }
        }

        // One shared slot: the first guest holds it.
        let mut guest = connect(&path);
        hello(&mut guest);
        assert_eq!(reply_kind(&mut guest), "ack");

        // The pool is full: the next guest is refused with a busy reason
        // and a typed `busy` code so clients can branch without parsing.
        let mut refused = connect(&path);
        hello(&mut refused);
        let reply = reply_msg(&mut refused);
        match reply {
            crate::protocol::HostMessage::Error { reason, code } => {
                assert!(
                    reason.contains("busy"),
                    "expected a busy refusal, got {reason:?}"
                );
                assert_eq!(code.as_deref(), Some("busy"));
            }
            other => panic!("expected an error frame, got {other:?}"),
        }
        drop(refused);

        // A host-side peer still gets a reserved slot.
        let mut host_peer = connect(&path);
        hello(&mut host_peer);
        assert_eq!(reply_kind(&mut host_peer), "ack");

        // Both slots in use: another guest is refused.
        let mut refused2 = connect(&path);
        hello(&mut refused2);
        assert!(reply_kind(&mut refused2).contains("busy"));
        drop(refused2);

        // Free both slots; a guest is admitted again once the server-side
        // threads observe the EOF (poll — thread teardown is asynchronous).
        drop(guest);
        drop(host_peer);
        let began = std::time::Instant::now();
        loop {
            let mut retry = connect(&path);
            hello(&mut retry);
            if reply_kind(&mut retry) == "ack" {
                drop(retry);
                break;
            }
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "freed slot was never reused"
            );
            std::thread::sleep(Duration::from_millis(100));
        }

        shutdown.store(true, Ordering::Relaxed);
        rustix::io::write(&shutdown_write, b"s").unwrap();
        worker.join().expect("accept loop panicked").unwrap();
    }

    // ── host-exec budget tests ──

    #[test]
    fn host_exec_budget_caps_at_two_and_releases_on_drop() {
        let state = Arc::new(super::SharedState {
            container_name: "dev".into(),
            idle_timeout_secs: 0,
            was_socket_activated: false,
            host_exec_in_flight: AtomicUsize::new(0),
        });
        let first = state.try_acquire_host_exec().expect("first slot");
        let second = state.try_acquire_host_exec().expect("second slot");
        assert!(
            state.try_acquire_host_exec().is_none(),
            "third host-exec must be refused at the budget"
        );
        drop(first);
        let third = state
            .try_acquire_host_exec()
            .expect("dropping a guard frees its slot");
        assert_eq!(
            state.host_exec_in_flight.load(Ordering::Relaxed),
            super::MAX_HOST_EXEC_CONCURRENT
        );
        drop(second);
        drop(third);
        assert_eq!(state.host_exec_in_flight.load(Ordering::Relaxed), 0);
    }

    // ── handle_hello tests ──

    #[test]
    fn hello_protocol_mismatch_is_rejected() {
        use super::handshake::{HelloOutcome, handle_hello};
        let (mut server, mut client) = socket_pair();
        let config = crate::config::Config::embedded();
        let outcome = handle_hello(
            &mut server,
            &config.integration,
            0,
            crate::protocol::PROTOCOL_VERSION + 1,
            "test".into(),
            "test".into(),
            vec![],
        )
        .unwrap();
        assert!(matches!(outcome, HelloOutcome::Rejected));

        // The peer is told to shut down, and no capabilities are granted.
        let bytes = crate::protocol::read_frame(&mut client)
            .unwrap()
            .expect("shutdown frame");
        let msg: crate::protocol::HostMessage = serde_json::from_slice(&bytes).unwrap();
        assert!(matches!(msg, crate::protocol::HostMessage::Shutdown));
    }

    #[test]
    fn hello_accepts_enabled_capabilities() {
        use super::handshake::{HelloOutcome, handle_hello};
        let (mut server, mut client) = socket_pair();
        let mut config = crate::config::Config::embedded();
        config.integration.notify = true;
        config.integration.xdg_open.enabled = false;
        let outcome = handle_hello(
            &mut server,
            &config.integration,
            0,
            crate::protocol::PROTOCOL_VERSION,
            "test".into(),
            "test".into(),
            vec![
                crate::protocol::CAP_NOTIFY.to_string(),
                crate::protocol::CAP_XDG_OPEN.to_string(),
            ],
        )
        .unwrap();
        let HelloOutcome::Accepted(accepted) = outcome else {
            panic!("expected Accepted");
        };
        assert_eq!(accepted, vec![crate::protocol::CAP_NOTIFY]);

        let bytes = crate::protocol::read_frame(&mut client)
            .unwrap()
            .expect("hello ack");
        let msg: crate::protocol::HostMessage = serde_json::from_slice(&bytes).unwrap();
        match msg {
            crate::protocol::HostMessage::HelloAck {
                accepted, rejected, ..
            } => {
                assert_eq!(accepted, vec![crate::protocol::CAP_NOTIFY]);
                assert_eq!(rejected, vec![crate::protocol::CAP_XDG_OPEN]);
            }
            other => panic!("expected HelloAck, got {other:?}"),
        }
    }

    // ── streaming host-exec helper tests ──

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "test spawns real sh children to observe signal exits; assert_cmd cannot produce a signal-killed child status"
    )]
    fn signal_death_maps_to_the_shell_convention() {
        use super::handlers::exit_code_and_signal;
        let killed = std::process::Command::new("sh")
            .args(["-c", "kill -TERM $$"])
            .status()
            .unwrap();
        assert_eq!(exit_code_and_signal(&killed), (143, Some(15)));
        let clean = std::process::Command::new("sh")
            .args(["-c", "exit 42"])
            .status()
            .unwrap();
        assert_eq!(exit_code_and_signal(&clean), (42, None));
    }

    /// A child that never stops writing is killed once its total output
    /// passes the cap, and the guest gets a truncation note plus a failure
    /// status instead of unbounded frames.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "test needs a live chatty child (`yes`) handed to stream_child_output; no process helper returns an unwaited Child"
    )]
    fn output_cap_kills_a_chatty_child_and_reports_truncation() {
        use super::handlers::stream_child_output;
        let (mut server, mut client) = socket_pair();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let child = std::process::Command::new("yes")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        stream_child_output(
            &mut server,
            child,
            std::time::Duration::from_secs(30),
            20_000,
        )
        .unwrap();
        drop(server);

        // Zero or more chunks under the cap, then the truncation note,
        // then done-with-failure. Chunk sizes depend on pipe timing, so
        // only the shape and the totals are asserted.
        let mut forwarded = 0usize;
        let mut frames = 0;
        loop {
            frames += 1;
            assert!(frames < 100, "cap never fired");
            let bytes = crate::protocol::read_frame(&mut client)
                .unwrap()
                .expect("truncation report");
            let msg: crate::protocol::HostMessage = serde_json::from_slice(&bytes).unwrap();
            match msg {
                crate::protocol::HostMessage::HostExecOutput { data, .. } => {
                    forwarded += data.len();
                    assert!(forwarded <= 20_000, "cap exceeded: {forwarded}");
                }
                crate::protocol::HostMessage::HostExecStderr { data } => {
                    assert!(data.contains("truncated"), "{data:?}");
                    break;
                }
                other => panic!("expected output or truncation, got {other:?}"),
            }
        }
        let bytes = crate::protocol::read_frame(&mut client)
            .unwrap()
            .expect("done frame");
        let msg: crate::protocol::HostMessage = serde_json::from_slice(&bytes).unwrap();
        assert!(
            matches!(
                msg,
                crate::protocol::HostMessage::HostExecDone { exit_code: 1, .. }
            ),
            "expected failure status, got {msg:?}"
        );
    }
}
