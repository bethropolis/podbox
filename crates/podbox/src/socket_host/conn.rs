//! Per-connection message loop for the host socket server: capability
//! negotiation (`Hello`), message dispatch to [`super::handlers`], and
//! negotiation-failure accounting.
//!
//! Extracted verbatim from `socket_host.rs`.

use std::collections::HashSet;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use crate::config::Config;
use crate::process;
use crate::protocol::{FrameRead, FrameReader, GuestMessage, HostMessage, write_frame};

use super::actions::HostActions;
use super::handlers;
use super::handshake::{HelloOutcome, handle_hello, has_cap, note_failure};
use super::{FRAME_DEADLINE, HELLO_DEADLINE, MAX_NEGOTIATION_FAILURES, PING_INTERVAL, SharedState};

/// Largest frame accepted before `Hello` negotiation completes. A real
/// `Hello` (version, container name, capability list) is a few hundred
/// bytes; 4 KiB leaves generous headroom while refusing to allocate a
/// large body for an unauthenticated peer that has not negotiated yet.
const PRE_HELLO_MAX_FRAME_LEN: usize = 4 * 1024;

/// Largest frame accepted after negotiation: twice
/// [`crate::protocol::MAX_CLIPBOARD_BYTES`] (16 MiB, the historical
/// global frame cap). The clipboard cap bounds the payload and the
/// factor of two leaves headroom for JSON escaping of a maximum-size
/// clipboard text; the largest other guest→host frames (host-exec
/// requests, notify) are orders of magnitude smaller, and host→guest
/// output never passes through this reader. One post-Hello cap for all
/// types is this wave's bound — per-type caps would need the length
/// checked again after parsing and are a noted follow-up.
const POST_HELLO_MAX_FRAME_LEN: usize = crate::protocol::MAX_CLIPBOARD_BYTES * 2;

/// One host-side audit event per completed guest request (spec 14/G4):
/// fields only, never payloads (no notify text, clipboard contents, or
/// URIs). For host-exec the only detail is the command *basename*.
/// Lands in the journal under the `podbox-host` syslog identifier (see
/// `main.rs::init_tracing`); `podbox events` reads it back.
fn audit_event(
    container: &str,
    cap: &str,
    action: &str,
    outcome: &str,
    started: std::time::Instant,
    cmd: &str,
) {
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    tracing::info!(
        container = container,
        cap = cap,
        action = action,
        outcome = outcome,
        ms = ms,
        cmd = cmd,
        "guest request"
    );
}

/// Command basename for the audit `cmd` field (never the full path,
/// never args).
fn cmd_basename(cmd: &str) -> String {
    std::path::Path::new(cmd.trim_end_matches('/'))
        .file_name()
        .map_or_else(
            || cmd.to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
}

/// What the capability gate decided for one message (spec 13/SM5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateAction {
    /// Capability granted (or already negotiated): dispatch the message.
    Proceed,
    /// Refuse and charge one negotiation failure; the connection may survive.
    Refuse,
    /// Refuse: charging this failure reaches `MAX_NEGOTIATION_FAILURES`
    /// and closes the connection, so the gate predicts the close.
    RefuseAndClose,
}

/// Pure gate decision shared by every capability-checked arm: with the
/// capability granted the gate always proceeds; without it, the failure
/// is charged — and charging the failure that reaches
/// `MAX_NEGOTIATION_FAILURES` closes the connection ([`Conn::charge`]).
fn cap_gate(cap_ok: bool, failures_before: u32) -> GateAction {
    if cap_ok {
        GateAction::Proceed
    } else if failures_before + 1 >= MAX_NEGOTIATION_FAILURES {
        GateAction::RefuseAndClose
    } else {
        GateAction::Refuse
    }
}

/// Per-connection negotiation state (spec 13/SM5): capabilities accepted
/// at `Hello` gate every privileged message, and the failure counter
/// drops the connection (fail-closed) at `MAX_NEGOTIATION_FAILURES`.
struct Conn {
    negotiated: Option<HashSet<String>>,
    failures: u32,
    next_notification_id: u32,
}

impl Conn {
    fn new() -> Self {
        Self {
            negotiated: None,
            failures: 0,
            next_notification_id: 1,
        }
    }

    fn is_negotiated(&self) -> bool {
        self.negotiated.is_some()
    }

    fn has_cap(&self, cap: &str) -> bool {
        has_cap(&self.negotiated, cap)
    }

    fn negotiate(&mut self, accepted: impl IntoIterator<Item = String>) {
        self.negotiated = Some(accepted.into_iter().collect());
    }

    fn reset_failures(&mut self) {
        self.failures = 0;
    }

    /// Charge one negotiation failure; true when the connection must close.
    fn charge(&mut self, stream: &mut UnixStream, reason: &str) -> bool {
        note_failure(stream, &mut self.failures, reason)
    }

    /// Next per-connection notification id (spec 13/X4), starting at 1.
    fn next_notification_id(&mut self) -> u32 {
        let id = self.next_notification_id;
        self.next_notification_id += 1;
        id
    }
}

pub(crate) fn handle_connection(
    stream: &mut UnixStream,
    config: &Config,
    state: &Arc<SharedState>,
    actions: &dyn HostActions,
    cwd_map: &super::CwdMap,
) -> anyhow::Result<()> {
    // Until `Hello`, a short read timeout enforces the handshake deadline.
    // Afterwards the connection pings at the normal interval.
    let connected = std::time::Instant::now();
    stream.set_read_timeout(Some(HELLO_DEADLINE))?;
    let mut last_ping = std::time::Instant::now();
    // Negotiation state for this connection (spec 13/SM5): capabilities
    // accepted during `Hello` gate every privileged message, and the
    // failure counter drops the connection (fail-closed) once it
    // reaches `MAX_NEGOTIATION_FAILURES`.
    let mut conn = Conn::new();

    // Keeps a partly received frame across read timeouts. Dropping those bytes
    // (as `read_frame` would) misaligns the stream for every later frame.
    // Until `Hello` succeeds the reader refuses frames over the small
    // pre-Hello cap (enforced from the length prefix, before allocating);
    // the `Hello` arm raises it for the rest of the connection.
    let mut reader = FrameReader::with_max_len(PRE_HELLO_MAX_FRAME_LEN);
    // Descriptors that arrived with the frame under construction. Adopted
    // on the read path (plain `read` would silently discard them) and
    // drained into the message that claimed them — anything left over is
    // closed at the frame boundary.
    let mut pending_fds: Vec<OwnedFd> = Vec::new();
    // Closure: the fd capture owns the stream borrow.
    loop {
        let msg_bytes = match reader.read(&mut process::FdCapturingReader::new(
            stream,
            &mut pending_fds,
        )) {
            Ok(FrameRead::Frame(b)) => b,
            Ok(FrameRead::Eof) => return Ok(()),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                // Mid-frame: the rest is due. Wait for it, but not forever.
                if let Some(stalled) = reader.stalled_for() {
                    if stalled >= FRAME_DEADLINE {
                        tracing::warn!("closing connection: frame stalled for {stalled:?}");
                        return Ok(());
                    }
                    continue;
                }
                // Between frames: the idle ping and the Hello deadline apply.
                if !conn.is_negotiated() && connected.elapsed() >= HELLO_DEADLINE {
                    tracing::warn!("closing connection: no Hello within {HELLO_DEADLINE:?}");
                    drop(write_frame(
                        // best effort: the peer may already be gone; the refusal/failure was already logged
                        stream,
                        &HostMessage::Error {
                            reason: "hello deadline exceeded".into(),
                            code: None,
                        },
                    ));
                    return Ok(());
                }
                if last_ping.elapsed() >= PING_INTERVAL {
                    if write_frame(stream, &HostMessage::Ping).is_err() {
                        return Ok(());
                    }
                    last_ping = std::time::Instant::now();
                }
                continue;
            }
            Err(e) => return Err(e.into()),
        };

        last_ping = std::time::Instant::now();
        // The frame is complete: exactly one message may claim the
        // descriptors that arrived with it; anything else is closing them.
        let attached_fds = std::mem::take(&mut pending_fds);
        let msg: GuestMessage = match serde_json::from_slice(&msg_bytes) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("malformed frame from peer: {e}");
                audit_event(
                    &state.container_name,
                    "",
                    "malformed",
                    "error",
                    std::time::Instant::now(),
                    "",
                );
                drop(attached_fds);
                if conn.charge(stream, "malformed frame") {
                    return Ok(());
                }
                continue;
            }
        };

        // Audit-event identity for this request, derived from the
        // message kind alone (spec 14/G4; see `audit_event`).
        let started = std::time::Instant::now();
        let (action, cap, cmd_name): (&str, &str, String) = match &msg {
            GuestMessage::Hello { .. } => ("hello", "", String::new()),
            GuestMessage::Notify { .. } => ("notify", crate::protocol::CAP_NOTIFY, String::new()),
            GuestMessage::XdgOpen { .. } => {
                ("xdg_open", crate::protocol::CAP_XDG_OPEN, String::new())
            }
            GuestMessage::ClipboardSet { .. } => (
                "clipboard_set",
                crate::protocol::CAP_CLIPBOARD,
                String::new(),
            ),
            GuestMessage::ClipboardGet => (
                "clipboard_get",
                crate::protocol::CAP_CLIPBOARD_READ,
                String::new(),
            ),
            GuestMessage::HostExec { cmd, .. } => (
                "host_exec",
                crate::protocol::CAP_HOST_EXEC,
                cmd_basename(cmd),
            ),
            GuestMessage::HostExecV2 { cmd, .. } => (
                "host_exec_v2",
                crate::protocol::CAP_HOST_EXEC,
                cmd_basename(cmd),
            ),
            GuestMessage::HostExecSignal { .. } => ("host_exec_signal", "", String::new()),
            GuestMessage::RegisterSession => ("register_session", "", String::new()),
            GuestMessage::Busy => ("busy", "", String::new()),
            GuestMessage::IdleTimeout => ("idle_timeout", "", String::new()),
            GuestMessage::Info { .. } => ("info", "", String::new()),
        };
        let mut event_outcome = "ok";

        match msg {
            GuestMessage::Hello {
                protocol_version,
                guest_version,
                container,
                capabilities,
            } => {
                let outcome = handle_hello(
                    stream,
                    &config.integration,
                    state.idle_timeout_secs,
                    protocol_version,
                    &guest_version,
                    &container,
                    capabilities,
                )?;
                let HelloOutcome::Accepted(accepted) = outcome else {
                    // Failed negotiation: no capabilities granted, daemon stream
                    // stays unclaimed. Drop after repeated failures.
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "refused",
                        started,
                        &cmd_name,
                    );
                    if conn.charge(stream, "hello rejected") {
                        return Ok(());
                    }
                    continue;
                };
                conn.negotiate(accepted);
                // Negotiation succeeded: the peer is now bound by the
                // capability gates below, so admit the largest legitimate
                // frames (clipboard payloads) for this connection.
                reader.set_max_len(POST_HELLO_MAX_FRAME_LEN);
                stream.set_read_timeout(Some(PING_INTERVAL))?;

                // Idle shutdown is driven entirely by the guest's own idle
                // timer (which respects idle_timeout). The host must NOT
                // probe the daemon immediately on hello: a container that was
                // just started is, by definition, not yet idle, and stopping
                // it at hello races `podman enter`, which is trying to spawn
                // a session into it. An immediate check would kill the box
                // before the user's shell can start.
            }
            GuestMessage::RegisterSession => {
                // Explicit no-op. Older CLIs still send this expecting the
                // host to track their terminal session by pidfd; that
                // accounting was removed (the host no longer monitors
                // sessions), so the message is parsed and ignored: no
                // reply, and not a negotiation failure. Descriptors that
                // arrived with the frame, if any, are closed unexecuted.
                // Older CLIs close the connection right after sending
                // theirs, so the loop carries on to EOF on its own.
                drop(attached_fds);
            }
            GuestMessage::Busy => match cap_gate(conn.is_negotiated(), conn.failures) {
                GateAction::Proceed => {}
                GateAction::Refuse | GateAction::RefuseAndClose => {
                    event_outcome = "refused";
                    if conn.charge(stream, "hello required") {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        return Ok(());
                    }
                }
            },
            GuestMessage::IdleTimeout => {
                match cap_gate(conn.is_negotiated(), conn.failures) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "hello required") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                if state.idle_timeout_secs > 0 {
                    let name = &state.container_name;
                    tracing::info!("container '{}' idle — stopping", name);
                    if let Err(e) = actions.stop_unit(name) {
                        tracing::warn!("container '{name}' idle stop failed: {e}");
                    }
                    // If socket-activated, self-terminate so the host
                    // service doesn't sit resident forever.  systemd
                    // re-spawns it via socket activation on the next
                    // connection.  Non-systemd (manual bind) must stay
                    // alive — it has no re-launch mechanism.
                    //
                    // Spec 13/SM8 (02/B7): do not `process::exit(0)` from
                    // this connection thread mid-dispatch. `run()`
                    // installed the shutdown-signal handler whose flag
                    // the accept loop polls, so raise SIGTERM instead:
                    // the accept loop drops the listener, joins this
                    // thread (which returns promptly below), and `run()`
                    // returns — the process exits 0 drained, not cut off.
                    // `was_socket_activated` is only set by `run()` (the
                    // handler-installing entry point), so the signal
                    // always has its handler on this path.
                    if state.was_socket_activated {
                        audit_event(&state.container_name, cap, action, "ok", started, &cmd_name);
                        let pid = rustix::process::getpid();
                        if rustix::process::kill_process(pid, rustix::process::Signal::TERM)
                            .is_err()
                        {
                            tracing::warn!(
                                "idle shutdown: SIGTERM delivery failed; exiting directly"
                            );
                            std::process::exit(0);
                        }
                        return Ok(());
                    }
                }
            }
            GuestMessage::Notify {
                summary,
                body,
                urgency,
                actions: choices,
                app_name,
            } => {
                match cap_gate(conn.has_cap(crate::protocol::CAP_NOTIFY), conn.failures) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "capability 'notify' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                conn.reset_failures();
                // X4: per-connection ids starting at 1, charged only when
                // the handler will actually emit a result (choices present).
                let notification_id = if choices.is_empty() {
                    0
                } else {
                    conn.next_notification_id()
                };
                if let Err(err) = handlers::handle_notify(
                    stream,
                    actions,
                    &state.container_name,
                    &summary,
                    &body,
                    &urgency,
                    &app_name,
                    &choices,
                    notification_id,
                ) {
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "error",
                        started,
                        &cmd_name,
                    );
                    return Err(err);
                }
            }
            GuestMessage::XdgOpen { uri } => {
                match cap_gate(conn.has_cap(crate::protocol::CAP_XDG_OPEN), conn.failures) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "capability 'xdg_open' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                // No `reset_failures` here (unlike sibling arms): this arm
                // returns right after handling, so the counter is never read again.
                match handlers::handle_xdg_open(
                    stream,
                    actions,
                    &config.integration.xdg_open.scheme_list(),
                    &uri,
                ) {
                    Ok(outcome) => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            outcome.audit_outcome(),
                            started,
                            &cmd_name,
                        );
                        // One request per connection: closing lets the guest's xdg-open exit.
                        return Ok(());
                    }
                    Err(err) => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "error",
                            started,
                            &cmd_name,
                        );
                        return Err(err);
                    }
                }
            }
            GuestMessage::ClipboardSet { text } => {
                match cap_gate(conn.has_cap(crate::protocol::CAP_CLIPBOARD), conn.failures) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "capability 'clipboard' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                conn.reset_failures();
                if let Err(err) = handlers::handle_clipboard_set(stream, actions, &text) {
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "error",
                        started,
                        &cmd_name,
                    );
                    return Err(err);
                }
            }
            GuestMessage::ClipboardGet => {
                // Reading the host clipboard needs the separate read
                // capability: a write-only grant (`CAP_CLIPBOARD`) lets
                // the guest set the clipboard but not harvest it.
                match cap_gate(
                    conn.has_cap(crate::protocol::CAP_CLIPBOARD_READ),
                    conn.failures,
                ) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "capability 'clipboard_read' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                conn.reset_failures();
                if let Err(err) = handlers::handle_clipboard_get(stream, actions) {
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "error",
                        started,
                        &cmd_name,
                    );
                    return Err(err);
                }
            }
            GuestMessage::HostExec { cmd, args } => {
                match cap_gate(conn.has_cap(crate::protocol::CAP_HOST_EXEC), conn.failures) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        if conn.charge(stream, "capability 'host_exec' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                conn.reset_failures();
                // Per-class budget (Wave 4/S10): hold a host-exec slot until
                // this request finishes so streaming children cannot starve
                // the cheap classes. Refusal mirrors the accept-loop busy
                // path and is not a negotiation failure (no `charge`): the
                // guest may retry once a slot frees.
                let Some(_host_exec_guard) = state.try_acquire_host_exec() else {
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "refused",
                        started,
                        &cmd_name,
                    );
                    drop(write_frame(
                        // best effort: the peer may already be gone; the refusal/failure was already logged
                        stream,
                        &HostMessage::Error {
                            reason: "busy: too many concurrent host-exec requests".into(),
                            code: Some("busy".into()),
                        },
                    ));
                    continue;
                };
                // Streaming needs no extra gate beyond the granted
                // capability: a guest that never asked for it gets buffered
                // frames, which it already understands.
                let streaming = conn.has_cap(crate::protocol::CAP_HOST_EXEC_STREAM);
                match handlers::handle_host_exec(
                    stream,
                    config,
                    cwd_map,
                    actions,
                    &state.container_name,
                    handlers::LegacyHostExec {
                        cmd: &cmd,
                        args: &args,
                        streaming,
                    },
                ) {
                    Ok(outcome) => event_outcome = outcome.audit_outcome(),
                    Err(err) => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "error",
                            started,
                            &cmd_name,
                        );
                        return Err(err);
                    }
                }
            }
            GuestMessage::HostExecV2 {
                cmd,
                args,
                env,
                cwd,
                tty,
            } => {
                // Two gates: `host_exec` (the request runs a host command)
                // and the fd capability it is built for. Without the fd
                // grant the frame is refused with a typed error and the
                // attached descriptors are closed unexecuted.
                match cap_gate(
                    conn.has_cap(crate::protocol::CAP_HOST_EXEC)
                        && conn.has_cap(crate::protocol::CAP_HOST_EXEC_FDS),
                    conn.failures,
                ) {
                    GateAction::Proceed => {}
                    GateAction::Refuse | GateAction::RefuseAndClose => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "refused",
                            started,
                            &cmd_name,
                        );
                        drop(attached_fds);
                        if conn.charge(stream, "capability 'host_exec_fds' not accepted") {
                            return Ok(());
                        }
                        continue;
                    }
                }
                conn.reset_failures();
                // Host-exec budget slot, as in the `HostExec` arm above:
                // held until the handler returns, refusal is `busy`.
                let Some(_host_exec_guard) = state.try_acquire_host_exec() else {
                    audit_event(
                        &state.container_name,
                        cap,
                        action,
                        "refused",
                        started,
                        &cmd_name,
                    );
                    drop(attached_fds);
                    drop(write_frame(
                        // best effort: the peer may already be gone; the refusal/failure was already logged
                        stream,
                        &HostMessage::Error {
                            reason: "busy: too many concurrent host-exec requests".into(),
                            code: Some("busy".into()),
                        },
                    ));
                    continue;
                };
                // The full field set is consumed by the handler; the
                // descriptors already arrived with the frame.
                let request = handlers::HostExecV2Request::from_message(cmd, args, env, cwd, tty);
                match handlers::handle_host_exec_v2(
                    stream,
                    config,
                    cwd_map,
                    actions,
                    &state.container_name,
                    request,
                    attached_fds,
                ) {
                    Ok(outcome) => event_outcome = outcome.audit_outcome(),
                    Err(err) => {
                        audit_event(
                            &state.container_name,
                            cap,
                            action,
                            "error",
                            started,
                            &cmd_name,
                        );
                        return Err(err);
                    }
                }
            }
            GuestMessage::HostExecSignal { sig } => {
                // Relay frames only mean something while a V2 child is
                // running, and that path consumes them itself. Out here a
                // signal has no target and no attached fds.
                drop(attached_fds);
                tracing::debug!("ignoring out-of-session HostExecSignal({sig})");
            }
            GuestMessage::Info {
                guest_version,
                protocol_version,
            } => {
                tracing::info!(
                    "guest info: version {}, protocol {}",
                    guest_version,
                    protocol_version
                );
            }
        }
        // Fall-through arms (handled, or refused without `continue`)
        // emit their one audit event here; arms that `continue`/`return`
        // above emitted theirs at the exit point.
        audit_event(
            &state.container_name,
            cap,
            action,
            event_outcome,
            started,
            &cmd_name,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SM5 gate table: (capability granted?, failures before charging)
    /// → action. The last row before the threshold is the boundary:
    /// charging the 5th failure closes the connection.
    #[test]
    fn cap_gate_table_covers_proceed_refuse_and_threshold() {
        let cases: Vec<(bool, u32, GateAction)> = vec![
            (true, 0, GateAction::Proceed),
            (true, MAX_NEGOTIATION_FAILURES - 1, GateAction::Proceed),
            (true, MAX_NEGOTIATION_FAILURES, GateAction::Proceed),
            (false, 0, GateAction::Refuse),
            (false, MAX_NEGOTIATION_FAILURES - 2, GateAction::Refuse),
            (
                false,
                MAX_NEGOTIATION_FAILURES - 1,
                GateAction::RefuseAndClose,
            ),
            (false, MAX_NEGOTIATION_FAILURES, GateAction::RefuseAndClose),
            // A rejected Hello is the `cap_ok = false` shape at any count.
            (false, 2, GateAction::Refuse),
        ];
        for (cap_ok, failures, want) in cases {
            assert_eq!(
                cap_gate(cap_ok, failures),
                want,
                "cap_ok={cap_ok} failures={failures}"
            );
        }
    }

    #[test]
    fn conn_tracks_negotiation_and_failure_threshold() {
        let (mut server, _client) = UnixStream::pair().expect("socketpair");
        let mut conn = Conn::new();
        assert!(!conn.is_negotiated());
        assert!(!conn.has_cap("notify"));

        // Below the threshold a charge keeps the connection; the
        // charging that reaches the cap is the one that closes it, and
        // `cap_gate` predicts exactly that crossing.
        for _ in 0..(MAX_NEGOTIATION_FAILURES - 1) {
            assert_eq!(
                cap_gate(false, conn.failures),
                GateAction::Refuse,
                "failures={}",
                conn.failures
            );
            assert!(!conn.charge(&mut server, "probe"));
        }
        assert_eq!(cap_gate(false, conn.failures), GateAction::RefuseAndClose);
        assert!(conn.charge(&mut server, "probe"));
        assert_eq!(conn.failures, MAX_NEGOTIATION_FAILURES);

        // Successful negotiation records caps and a proceed resets.
        conn.negotiate(["notify".to_string(), "host_exec".to_string()]);
        assert!(conn.is_negotiated());
        assert!(conn.has_cap(crate::protocol::CAP_NOTIFY));
        assert!(!conn.has_cap(crate::protocol::CAP_XDG_OPEN));
        conn.reset_failures();
        assert_eq!(conn.failures, 0);
    }

    #[test]
    fn notification_ids_start_at_one_and_increment_per_connection() {
        let mut conn = Conn::new();
        assert_eq!(conn.next_notification_id(), 1);
        assert_eq!(conn.next_notification_id(), 2);
        assert_eq!(conn.next_notification_id(), 3);
        // A fresh connection restarts its own numbering.
        let mut other = Conn::new();
        assert_eq!(other.next_notification_id(), 1);
    }
}
