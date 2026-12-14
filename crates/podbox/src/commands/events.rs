//! `podbox events`: the host-side audit trail (spec 14/G4).
//!
//! The host socket server (`podbox serve`) emits one structured
//! `tracing::info!` per completed guest request — container, capability,
//! action, outcome, duration, and (for host-exec) the command name only,
//! never arguments or payloads. Those events land in the journal under
//! the syslog identifier [`HOST_EVENT_IDENTIFIER`]; this command is a
//! thin front-end over `journalctl --user -t podbox-host -o json`, so no
//! extra daemon or log file is involved.

use std::ffi::OsString;

use anyhow::Result;

use podbox::process;

/// `SYSLOG_IDENTIFIER` of the host socket server's journal events.
/// Wired in `main.rs::init_tracing` for the `serve` unit via
/// `tracing_journald::Layer::with_syslog_identifier`.
pub const HOST_EVENT_IDENTIFIER: &str = "podbox-host";

/// Show recent host audit events as JSON lines straight from journald.
pub fn run_events(follow: bool, since: Option<&str>, dry_run: bool) -> Result<()> {
    if which::which("journalctl").is_err() {
        anyhow::bail!(
            "journalctl is not available, so host events cannot be shown \
             (is this a systemd host with a user session?)"
        );
    }
    let mut args: Vec<OsString> = vec![
        "--user".into(),
        "-t".into(),
        HOST_EVENT_IDENTIFIER.into(),
        "-o".into(),
        "json".into(),
    ];
    if follow {
        args.push("-f".into());
    } else {
        // Bound the default dump: the full history of a busy box is
        // rarely what `podbox events` is opened for.
        args.push("-n".into());
        args.push("100".into());
    }
    if let Some(since) = since {
        args.push("--since".into());
        args.push(since.into());
    }
    if dry_run {
        let rendered = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        podbox::ui::would(&format!("journalctl {rendered}"));
        return Ok(());
    }
    process::spawn_interactive_checked("journalctl", &args)
}
