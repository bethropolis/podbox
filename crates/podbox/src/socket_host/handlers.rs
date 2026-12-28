//! Per-message protocol handlers for the host socket server.

mod desktop;
mod host_exec;

/// What a handler did with a well-formed guest request: carried it out or
/// refused it (allowlist, policy, bad request, ...). Socket I/O failures are
/// `Err`, never an outcome, so the audit log keeps `error` for transport
/// failures and `refused` for security decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::socket_host) enum Outcome {
    Ok,
    Refused,
}

impl Outcome {
    /// The audit-log `outcome` field for this result.
    pub(in crate::socket_host) const fn audit_outcome(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
        }
    }
}

#[cfg(test)]
pub(crate) use desktop::{MAX_URI_LEN, UriError, validate_uri};
pub(super) use desktop::{
    handle_clipboard_get, handle_clipboard_set, handle_notify, handle_xdg_open,
};
pub(crate) use host_exec::set_tty_helper_exe;
pub(super) use host_exec::{
    HostExecV2Request, LegacyHostExec, handle_host_exec, handle_host_exec_v2,
};
#[cfg(test)]
pub(super) use host_exec::{exit_code_and_signal, stream_child_output, validate_host_exec_args};
