use std::os::unix::net::UnixStream;

use super::super::actions::HostActions;
use super::Outcome;
use crate::protocol::{HostMessage, NotifyAction, write_frame};

/// Caps for guest-supplied notification text, in chars.
const MAX_NOTIFY_SUMMARY_CHARS: usize = 256;
const MAX_NOTIFY_BODY_CHARS: usize = 1024;
const MAX_NOTIFY_FIELD_CHARS: usize = 256;

/// Strip markup and control characters from guest notification text and
/// cap it at `max_chars` chars (char-boundary safe). `<`/`>` are removed
/// outright — notification daemons may parse body markup as Pango, and
/// the host shows plain text only. Every other control character
/// (including newlines, which would forge extra lines in the daemon)
/// becomes a space.
fn sanitize_notify_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for c in text.chars().take(max_chars) {
        match c {
            '<' | '>' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Sanitize a guest `Notify` before it reaches `HostActions::notify` (the
/// single choke point: this handler is the only caller).
///
/// The summary is prefixed with `[<container>] ` so guest notifications
/// cannot impersonate host apps or system prompts; summary/body/app_name
/// and action labels get the markup/control stripping and caps above.
/// Action keys are protocol identifiers the guest matches replies on, so
/// they pass through untouched.
fn sanitize_notify(
    container_name: &str,
    summary: &str,
    body: &str,
    app_name: &str,
    choices: &[NotifyAction],
) -> (String, String, String, Vec<NotifyAction>) {
    let clean_summary = sanitize_notify_text(summary, MAX_NOTIFY_SUMMARY_CHARS);
    let summary = if clean_summary.is_empty() {
        format!("[{container_name}]")
    } else {
        format!("[{container_name}] {clean_summary}")
    };
    let body = sanitize_notify_text(body, MAX_NOTIFY_BODY_CHARS);
    let app_name = sanitize_notify_text(app_name, MAX_NOTIFY_FIELD_CHARS);
    let choices = choices
        .iter()
        .map(|action| NotifyAction {
            key: action.key.clone(),
            label: sanitize_notify_text(&action.label, MAX_NOTIFY_FIELD_CHARS),
        })
        .collect();
    (summary, body, app_name, choices)
}

/// Handle a `Notify` message from the guest.
///
/// Without actions the notification is fire-and-forget. With actions the
/// chosen key (or an empty key when the user picked none, or the notification
/// could not be shown) goes back to the guest, tagged with the caller's
/// per-connection `notification_id` counter (spec 13/X4: starts at 1,
/// increments per action-carrying notification on that connection).
#[expect(
    clippy::too_many_arguments,
    reason = "notify fields are threaded individually from the guest message"
)]
pub(in crate::socket_host) fn handle_notify(
    stream: &mut UnixStream,
    actions: &dyn HostActions,
    container_name: &str,
    summary: &str,
    body: &str,
    urgency: &str,
    app_name: &str,
    choices: &[crate::protocol::NotifyAction],
    notification_id: u32,
) -> anyhow::Result<()> {
    let (summary, body, app_name, choices) =
        sanitize_notify(container_name, summary, body, app_name, choices);
    if choices.is_empty() {
        if let Err(e) = actions.notify(&summary, &body, urgency, &app_name, &choices) {
            tracing::debug!("notification not shown: {e:#}");
        }
        return Ok(());
    }
    let action_key = actions
        .notify(&summary, &body, urgency, &app_name, &choices)
        .unwrap_or_else(|e| {
            tracing::warn!("notification with actions not shown: {e:#}");
            String::new()
        });
    write_frame(
        stream,
        &HostMessage::NotifyActionResult {
            notification_id,
            action_key,
        },
    )?;
    Ok(())
}

/// Longest URI accepted from the guest.
pub(crate) const MAX_URI_LEN: usize = 8192;

/// Why a guest-supplied URI was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UriError {
    Empty,
    TooLong,
    ControlCharacter,
    Malformed,
    /// `scheme` is refused because it is not in `allowed`.
    SchemeNotAllowed {
        scheme: String,
        allowed: Vec<String>,
    },
    MissingHost,
}

impl std::fmt::Display for UriError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "empty URI"),
            Self::TooLong => write!(f, "URI longer than {MAX_URI_LEN} bytes"),
            Self::ControlCharacter => write!(f, "URI contains a control character"),
            Self::Malformed => write!(f, "not a URI"),
            Self::SchemeNotAllowed { scheme, allowed } => write!(
                f,
                "scheme '{scheme}' is not allowed (allowed: {})",
                allowed.join(", ")
            ),
            Self::MissingHost => write!(f, "web URL has no host"),
        }
    }
}

/// Check a guest-supplied URI and return the text to open.
///
/// A bare host such as `example.com` is opened over https. Paths and anything
/// that is not a URI are refused.
pub(crate) fn validate_uri(uri: &str, allowed: &[String]) -> Result<String, UriError> {
    let s = uri.trim();
    if s.is_empty() {
        return Err(UriError::Empty);
    }
    if s.len() > MAX_URI_LEN {
        return Err(UriError::TooLong);
    }
    if s.chars().any(char::is_control) {
        return Err(UriError::ControlCharacter);
    }
    if s.starts_with('/') || s.starts_with('.') {
        return Err(UriError::Malformed);
    }

    let (text, parsed) = match url::Url::parse(s) {
        Ok(parsed) => (s.to_string(), parsed),
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            let wrapped = format!("https://{s}");
            let parsed = url::Url::parse(&wrapped).map_err(|_| UriError::Malformed)?;
            (wrapped, parsed)
        }
        Err(_) => return Err(UriError::Malformed),
    };

    let scheme = parsed.scheme().to_ascii_lowercase();
    if !allowed.iter().any(|a| a.eq_ignore_ascii_case(&scheme)) {
        return Err(UriError::SchemeNotAllowed {
            scheme,
            allowed: allowed.to_vec(),
        });
    }
    let web = scheme == "http" || scheme == "https";
    if web && parsed.host_str().is_none_or(str::is_empty) {
        return Err(UriError::MissingHost);
    }
    Ok(text)
}

/// Handle an `XdgOpen` message from the guest.
///
/// A refused URI gets an `Error` frame with the reason. Accepted or refused,
/// the caller closes the connection afterwards: the guest's `xdg-open` waits
/// for that close, and treats an `Error` frame as failure.
pub(in crate::socket_host) fn handle_xdg_open(
    stream: &mut UnixStream,
    actions: &dyn HostActions,
    allowed: &[String],
    uri: &str,
) -> anyhow::Result<Outcome> {
    match validate_uri(uri, allowed) {
        Ok(validated) => {
            actions.open_uri(&validated)?;
            Ok(Outcome::Ok)
        }
        Err(e) => {
            tracing::warn!("refused xdg-open request: {e}");
            write_frame(
                stream,
                &HostMessage::Error {
                    reason: format!("xdg-open refused: {e}"),
                    code: None,
                },
            )?;
            Ok(Outcome::Refused)
        }
    }
}

/// Handle a `ClipboardSet` message from the guest.
///
/// Oversized content gets an `Error` reply and the connection stays open:
/// dropping it would punish a client that can simply send less.
pub(in crate::socket_host) fn handle_clipboard_set(
    stream: &mut UnixStream,
    actions: &dyn HostActions,
    text: &str,
) -> anyhow::Result<()> {
    if text.len() > crate::protocol::MAX_CLIPBOARD_BYTES {
        write_frame(
            stream,
            &HostMessage::Error {
                reason: format!(
                    "clipboard content exceeds the {} MiB limit",
                    crate::protocol::MAX_CLIPBOARD_BYTES / (1024 * 1024)
                ),
                code: None,
            },
        )?;
        return Ok(());
    }
    actions.clipboard_set(text)
}

/// Handle a `ClipboardGet` message from the guest.
///
/// The bytes pass through exactly as the backend returned them: no
/// trimming, so trailing newlines and indentation survive the round trip.
pub(in crate::socket_host) fn handle_clipboard_get(
    stream: &mut UnixStream,
    actions: &dyn HostActions,
) -> anyhow::Result<()> {
    let text = actions.clipboard_get()?;
    if text.len() > crate::protocol::MAX_CLIPBOARD_BYTES {
        write_frame(
            stream,
            &HostMessage::Error {
                reason: format!(
                    "clipboard content exceeds the {} MiB limit",
                    crate::protocol::MAX_CLIPBOARD_BYTES / (1024 * 1024)
                ),
                code: None,
            },
        )?;
        return Ok(());
    }
    let response = HostMessage::ClipboardData { text };
    write_frame(stream, &response)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{MAX_NOTIFY_BODY_CHARS, MAX_NOTIFY_SUMMARY_CHARS, sanitize_notify};

    #[test]
    fn summary_is_prefixed_with_the_container_name() {
        let (summary, body, app_name, _) = sanitize_notify("dev", "hi", "body", "Files", &[]);
        assert_eq!(summary, "[dev] hi");
        assert_eq!(body, "body");
        assert_eq!(app_name, "Files");
    }

    #[test]
    fn markup_and_control_characters_are_stripped() {
        let (summary, body, _, _) = sanitize_notify(
            "dev",
            "<b>Password</b> required",
            "line one\nline\ttwo <a href=\"x\">click</a>",
            "",
            &[],
        );
        assert_eq!(summary, "[dev] bPassword/b required");
        assert_eq!(body, "line one line two a href=\"x\"click/a");
    }

    #[test]
    fn long_fields_are_capped_at_char_boundaries() {
        // Multi-byte chars: truncation must not split one, and must stop
        // at the char cap even though the byte length is larger.
        let long_summary = "é".repeat(MAX_NOTIFY_SUMMARY_CHARS + 50);
        let long_body = "x".repeat(MAX_NOTIFY_BODY_CHARS + 50);
        let (summary, body, _, _) = sanitize_notify("dev", &long_summary, &long_body, "", &[]);
        assert_eq!(
            summary.chars().count(),
            "[dev] ".chars().count() + MAX_NOTIFY_SUMMARY_CHARS
        );
        assert_eq!(body.chars().count(), MAX_NOTIFY_BODY_CHARS);
    }

    #[test]
    fn empty_summary_still_names_the_container() {
        let (summary, _, _, _) = sanitize_notify("dev", "", "", "", &[]);
        assert_eq!(summary, "[dev]");
    }

    #[test]
    fn action_labels_are_sanitized_but_keys_pass_through() {
        let choices = vec![crate::protocol::NotifyAction {
            key: "open<now>".into(),
            label: "<b>Open</b>\nnow".into(),
        }];
        let (_, _, _, choices) = sanitize_notify("dev", "s", "", "", &choices);
        assert_eq!(choices[0].key, "open<now>");
        assert_eq!(choices[0].label, "bOpen/b now");
    }
}
