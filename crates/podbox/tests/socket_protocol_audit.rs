#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Audit-log outcome tests for host-exec and xdg-open handlers.

#[path = "support/socket_protocol.rs"]
mod socket_protocol;

use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use podbox::config::Config;
use podbox::protocol::{CAP_HOST_EXEC, CAP_HOST_EXEC_FDS, CAP_XDG_OPEN, GuestMessage, HostMessage};
use podbox::socket_host::{CwdMap, serve_connection};
use socket_protocol::{Recorder, enabled_config, finish, hello, recv, send};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditLine {
    container: String,
    action: String,
    outcome: String,
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<AuditLine>>>);

impl Captured {
    fn outcomes(&self, action: &str) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.container == "audit" && line.action == action)
            .map(|line| line.outcome.clone())
            .collect()
    }
}

#[derive(Default)]
struct FieldVisitor {
    container: Option<String>,
    action: Option<String>,
    outcome: Option<String>,
}

impl FieldVisitor {
    fn set(&mut self, field: &Field, value: String) {
        match field.name() {
            "container" => self.container = Some(value),
            "action" => self.action = Some(value),
            "outcome" => self.outcome = Some(value),
            _ => {}
        }
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.set(field, value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let text = format!("{value:?}");
        self.set(field, text.trim_matches('"').to_owned());
    }
}

struct AuditLayer {
    captured: Captured,
}

impl<S> Layer<S> for AuditLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        if let (Some(container), Some(action), Some(outcome)) =
            (visitor.container, visitor.action, visitor.outcome)
        {
            self.captured.0.lock().unwrap().push(AuditLine {
                container,
                action,
                outcome,
            });
        }
    }
}

/// Run the real connection loop on a thread whose tracing subscriber
/// captures the structured audit events it emits.
fn start_capturing(
    cfg: Config,
    rec: Arc<Recorder>,
) -> (UnixStream, JoinHandle<anyhow::Result<()>>, Captured) {
    let (client, mut server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let captured = Captured::default();
    let layer = AuditLayer {
        captured: captured.clone(),
    };
    let handle = std::thread::spawn(move || {
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            let cwd_map = CwdMap::for_daemon(&cfg);
            serve_connection(&mut server, &cfg, "audit", &*rec, &cwd_map)
        })
    });
    (client, handle, captured)
}

#[test]
fn legacy_host_exec_refusal_and_success_audit_distinguishes_outcome() {
    let (mut c, h, captured) = start_capturing(enabled_config(), Arc::default());
    send(&mut c, &hello(&[CAP_HOST_EXEC]));
    drop(recv(&mut c));

    send(
        &mut c,
        &GuestMessage::HostExec {
            cmd: "rm".into(),
            args: vec![],
        },
    );
    match recv(&mut c) {
        HostMessage::HostExecStderr { data } => {
            assert!(data.contains("Permission denied"), "{data:?}");
        }
        other => panic!("expected refusal stderr, got {other:?}"),
    }
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 1, .. }
    ));

    send(
        &mut c,
        &GuestMessage::HostExec {
            cmd: "echo".into(),
            args: vec!["audited".into()],
        },
    );
    match recv(&mut c) {
        HostMessage::HostExecStdout { data } => assert!(data.contains("audited")),
        other => panic!("expected stdout, got {other:?}"),
    }
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 0, .. }
    ));
    finish(c, h).unwrap();

    assert_eq!(
        captured.outcomes("host_exec"),
        vec!["refused".to_owned(), "ok".to_owned()]
    );
}

#[test]
fn host_exec_v2_refusal_audits_as_refused() {
    let (mut c, h, captured) = start_capturing(enabled_config(), Arc::default());
    send(&mut c, &hello(&[CAP_HOST_EXEC, CAP_HOST_EXEC_FDS]));
    drop(recv(&mut c));

    // No descriptors attached: the handler refuses with a typed bad-request
    // error instead of running the command.
    send(
        &mut c,
        &GuestMessage::HostExecV2 {
            cmd: "echo".into(),
            args: vec!["must-not-run".into()],
            env: vec![],
            cwd: None,
            tty: false,
        },
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(reason.contains("descriptors"), "reason: {reason:?}");
            assert_eq!(code.as_deref(), Some("bad_request"));
        }
        other => panic!("expected typed refusal, got {other:?}"),
    }
    finish(c, h).unwrap();

    assert_eq!(
        captured.outcomes("host_exec_v2"),
        vec!["refused".to_owned()]
    );
}

#[test]
fn xdg_open_refusal_and_acceptance_audit_distinguishes_outcome() {
    let (mut c, h, captured) = start_capturing(enabled_config(), Arc::default());
    send(&mut c, &hello(&[CAP_XDG_OPEN]));
    drop(recv(&mut c));
    send(
        &mut c,
        &GuestMessage::XdgOpen {
            uri: "file:///etc/passwd".into(),
        },
    );
    match recv(&mut c) {
        HostMessage::Error { reason, .. } => {
            assert!(reason.contains("xdg-open refused"), "reason: {reason:?}");
        }
        other => panic!("expected xdg-open refusal, got {other:?}"),
    }
    finish(c, h).unwrap();
    assert_eq!(captured.outcomes("xdg_open"), vec!["refused".to_owned()]);

    let (mut c, h, captured) = start_capturing(enabled_config(), Arc::default());
    send(&mut c, &hello(&[CAP_XDG_OPEN]));
    drop(recv(&mut c));
    send(
        &mut c,
        &GuestMessage::XdgOpen {
            uri: "https://example.com".into(),
        },
    );
    finish(c, h).unwrap();
    assert_eq!(captured.outcomes("xdg_open"), vec!["ok".to_owned()]);
}
