use std::io::Write as _;

use crate::interceptors::{send_to_host, send_to_host_and_read_response};
use crate::protocol::{CAP_NOTIFY, GuestMessage, HostMessage, NotifyAction};

pub fn run(args: &[String]) {
    let (summary, body, urgency, app_name, actions) = parse_args(args);

    let has_actions = !actions.is_empty();

    let msg = GuestMessage::Notify {
        summary: summary.clone(),
        body: body.clone(),
        urgency,
        actions,
        app_name,
    };

    if has_actions {
        match send_to_host_and_read_response(CAP_NOTIFY, &msg) {
            Ok(HostMessage::NotifyActionResult { action_key, .. }) => {
                if !action_key.is_empty() {
                    println!("{action_key}");
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("notify-send interceptor: failed: {e}");
                std::process::exit(1);
            }
        }
    } else if let Err(e) = send_to_host(CAP_NOTIFY, &msg) {
        // Spec 09/O5 fallback: the host socket refused (capability off,
        // daemon down) -- a terminal-native OSC notification still
        // reaches the user when stdout is their terminal. Actions cannot
        // be expressed in OSC, so that path above keeps failing loudly.
        if try_osc_fallback(&summary, &body) {
            return;
        }
        eprintln!("notify-send interceptor: failed to send: {e}");
        std::process::exit(1);
    }
}

/// Whether the terminal-OSC config opted into the notify fallback
/// (`integration.terminal.osc` containing `notify-fallback`, forwarded as
/// `PODBOX_TERMINAL_OSC`).
fn osc_notify_fallback_enabled() -> bool {
    std::env::var("PODBOX_TERMINAL_OSC").is_ok_and(|list| {
        list.split(',')
            .any(|token| token.trim() == "notify-fallback")
    })
}

/// Emit the terminal-native notification for `summary`/`body` on stdout
/// when the fallback is enabled, stdout is a tty and `TERM` is not dumb.
/// Returns true when a sequence was written (the caller then exits 0).
fn try_osc_fallback(summary: &str, body: &str) -> bool {
    use std::io::IsTerminal as _;

    if !osc_notify_fallback_enabled() || !std::io::stdout().is_terminal() {
        return false;
    }
    if std::env::var("TERM").is_ok_and(|term| term == "dumb") {
        return false;
    }
    let term_program = std::env::var("TERM_PROGRAM").ok();
    // Windows Terminal advertises itself with WT_SESSION rather than a
    // TERM_PROGRAM value; both speak OSC 9 here.
    let term_program = term_program.or_else(|| {
        std::env::var_os("WT_SESSION")
            .filter(|v| !v.is_empty())
            .map(|_| "WindowsTerminal".to_string())
    });
    let vte = std::env::var("VTE_VERSION").is_ok_and(|v| !v.is_empty());
    let seq = osc_notify_sequence(term_program.as_deref(), vte, summary, body);
    if seq.is_empty() {
        return false;
    }
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&seq).is_ok() && stdout.flush().is_ok()
}

/// Strip bytes that could terminate or hijack the sequence (ESC, BEL,
/// newline and friends) from notification text before embedding it.
fn sanitize_osc_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Which terminal-native notification dialect to speak (spec 09/O5).
#[derive(Clone, Copy, PartialEq, Eq)]
enum OscKind {
    Kitty99,
    Notify777,
    Osc9,
    None,
}

/// Pure fallback sequence for a terminal-native notification (spec 09/O5).
///
/// - kitty (`TERM_PROGRAM=kitty`): OSC 99, title then body as separate
///   commands sharing one notification id. [H] `i=1:d=0:p=title/body`
///   parameter spelling from kitty's published OSC 99 spec, not
///   live-verified in this repo.
/// - VTE (`vte` = `VTE_VERSION` present) / Ghostty / foot: OSC 777
///   `notify;<summary>;<body>`, the extension VTE-family terminals ship.
/// - `iTerm2` / `WezTerm` / `Windows Terminal` / `VS Code`: OSC 9
///   `<summary>: <body>`.
///
/// Unknown terminals and empty summaries yield an empty sequence (the
/// caller keeps the historical failure path).
pub(crate) fn osc_notify_sequence(
    term_program: Option<&str>,
    vte: bool,
    summary: &str,
    body: &str,
) -> Vec<u8> {
    const ST: &[u8] = b"\x1b\\";
    let summary = sanitize_osc_text(summary);
    let body = sanitize_osc_text(body);
    if summary.is_empty() && body.is_empty() {
        return Vec::new();
    }
    // Named programs win over the bare VTE signal: iTerm2/WezTerm never
    // set VTE_VERSION, but a named OSC 9 terminal stays OSC 9 if one did.
    let kind = match term_program {
        Some("kitty") => OscKind::Kitty99,
        Some("ghostty" | "foot") => OscKind::Notify777,
        Some("iTerm.app" | "WezTerm" | "WindowsTerminal" | "vscode") => OscKind::Osc9,
        _ if vte => OscKind::Notify777,
        _ => OscKind::None,
    };

    let mut out: Vec<u8> = Vec::new();
    match kind {
        OscKind::Kitty99 => {
            out.extend_from_slice(b"\x1b]99;i=1:d=0:p=title;");
            out.extend_from_slice(summary.as_bytes());
            out.extend_from_slice(ST);
            if !body.is_empty() {
                out.extend_from_slice(b"\x1b]99;i=1:p=body;");
                out.extend_from_slice(body.as_bytes());
                out.extend_from_slice(ST);
            }
        }
        OscKind::Notify777 => {
            out.extend_from_slice(b"\x1b]777;notify;");
            out.extend_from_slice(summary.as_bytes());
            if !body.is_empty() {
                out.push(b';');
                out.extend_from_slice(body.as_bytes());
            }
            out.extend_from_slice(ST);
        }
        OscKind::Osc9 => {
            out.extend_from_slice(b"\x1b]9;");
            out.extend_from_slice(summary.as_bytes());
            if !body.is_empty() {
                out.extend_from_slice(b": ");
                out.extend_from_slice(body.as_bytes());
            }
            out.extend_from_slice(ST);
        }
        OscKind::None => {}
    }
    out
}

/// Outcome of probing one flag at the cursor.
enum FlagHit {
    /// The cursor is not on this flag; it did not move.
    Missing,
    /// The flag was consumed but carried no value.
    Bare,
    /// The flag and its value were consumed.
    Value(String),
}

/// Fetch the value of `-f value`, `--flag value` or `--flag=value`.
/// Advances past the flag (and its value, when present) on a hit.
fn take_flag(args: &[String], i: &mut usize, short: &str, long: &str) -> FlagHit {
    let Some(token) = args.get(*i) else {
        return FlagHit::Missing;
    };
    if token == short || token == long {
        if let Some(value) = args.get(*i + 1) {
            *i += 2;
            return FlagHit::Value(value.clone());
        }
        *i += 1;
        return FlagHit::Bare;
    }
    if let Some((name, value)) = token.split_once('=')
        && name == long
    {
        *i += 1;
        return FlagHit::Value(value.to_string());
    }
    FlagHit::Missing
}

/// Split `notify-send` arguments into summary, body, urgency, app name and
/// actions. Only urgency and the app name travel over the protocol; the icon
/// and the expiry/category/hint/transient flags are accepted (so they never
/// leak into the text) and dropped, matching what the host can display.
fn parse_args(args: &[String]) -> (String, String, String, String, Vec<NotifyAction>) {
    let mut summary = String::new();
    let mut body = String::new();
    let mut urgency = "normal".to_string();
    let mut app_name = String::new();
    let mut actions: Vec<NotifyAction> = Vec::new();

    let mut i = 1;
    while i < args.len() {
        // Value flags forwarded over the protocol.
        match take_flag(args, &mut i, "-u", "--urgency") {
            FlagHit::Value(value) => {
                urgency = value;
                continue;
            }
            FlagHit::Bare => continue,
            FlagHit::Missing => {}
        }
        match take_flag(args, &mut i, "-a", "--app-name") {
            FlagHit::Value(value) => {
                app_name = value;
                continue;
            }
            FlagHit::Bare => continue,
            FlagHit::Missing => {}
        }
        // Accepted and dropped: no protocol field carries them.
        if !matches!(take_flag(args, &mut i, "-i", "--icon"), FlagHit::Missing)
            || !matches!(
                take_flag(args, &mut i, "-t", "--expire-time"),
                FlagHit::Missing
            )
            || !matches!(
                take_flag(args, &mut i, "-c", "--category"),
                FlagHit::Missing
            )
            || !matches!(take_flag(args, &mut i, "-h", "--hint"), FlagHit::Missing)
        {
            continue;
        }
        if args[i] == "-e" || args[i] == "--transient" {
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "-A" | "--action" => {
                if i + 1 < args.len() {
                    let val = &args[i + 1];
                    if let Some((key, label)) = val.split_once(':') {
                        actions.push(NotifyAction {
                            key: key.to_string(),
                            label: label.to_string(),
                        });
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            s if summary.is_empty() => {
                summary = s.to_string();
                i += 1;
            }
            s => {
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(s);
                i += 1;
            }
        }
    }

    (summary, body, urgency, app_name, actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_string()).collect()
    }

    #[test]
    fn flags_never_leak_into_summary_or_body() {
        let (summary, body, urgency, app_name, actions) = parse_args(&argv(&[
            "notify-send",
            "-u",
            "critical",
            "-t",
            "1000",
            "Title",
            "Body",
        ]));
        assert_eq!(summary, "Title");
        assert_eq!(body, "Body");
        assert_eq!(urgency, "critical");
        assert_eq!(app_name, "");
        assert!(actions.is_empty());
    }

    #[test]
    fn app_name_and_long_forms_come_through() {
        let (summary, body, urgency, app_name, _) = parse_args(&argv(&[
            "notify-send",
            "--app-name=Files",
            "-i",
            "folder",
            "-a",
            "Other",
            "--urgency=low",
            "Title",
        ]));
        assert_eq!(summary, "Title");
        assert_eq!(body, "");
        assert_eq!(urgency, "low");
        // Last app-name wins, like repeated flags elsewhere.
        assert_eq!(app_name, "Other");
    }

    #[test]
    fn transient_category_hint_and_actions_parse() {
        let (summary, body, _, _, actions) = parse_args(&argv(&[
            "notify-send",
            "-e",
            "-c",
            "transfer",
            "-h",
            "x:y",
            "-A",
            "open:Open it",
            "Title",
            "Body words",
        ]));
        assert_eq!(summary, "Title");
        assert_eq!(body, "Body words");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].key, "open");
    }

    #[test]
    fn osc_fallback_kitty_uses_99_title_then_body() {
        let seq = osc_notify_sequence(Some("kitty"), false, "Done", "Build finished");
        assert_eq!(
            seq,
            b"\x1b]99;i=1:d=0:p=title;Done\x1b\\\x1b]99;i=1:p=body;Build finished\x1b\\"
        );
        // Empty body emits only the title command.
        let seq = osc_notify_sequence(Some("kitty"), false, "Done", "");
        assert_eq!(seq, b"\x1b]99;i=1:d=0:p=title;Done\x1b\\");
    }

    #[test]
    fn osc_fallback_vte_family_uses_777_notify() {
        let expected: &[u8] = b"\x1b]777;notify;Done;Build finished\x1b\\";
        assert_eq!(
            osc_notify_sequence(None, true, "Done", "Build finished"),
            expected
        );
        assert_eq!(
            osc_notify_sequence(Some("ghostty"), false, "Done", "Build finished"),
            expected
        );
        assert_eq!(
            osc_notify_sequence(Some("foot"), true, "Done", "Build finished"),
            expected
        );
    }

    #[test]
    fn osc_fallback_iterm_family_uses_osc9() {
        let expected: &[u8] = b"\x1b]9;Done: Build finished\x1b\\";
        for program in ["iTerm.app", "WezTerm", "WindowsTerminal", "vscode"] {
            assert_eq!(
                osc_notify_sequence(Some(program), false, "Done", "Build finished"),
                expected,
                "{program}"
            );
        }
        assert_eq!(
            osc_notify_sequence(Some("WezTerm"), false, "Done", ""),
            b"\x1b]9;Done\x1b\\"
        );
    }

    #[test]
    fn osc_fallback_unknown_terminal_and_empty_text_emit_nothing() {
        assert!(osc_notify_sequence(Some("xterm"), false, "Done", "Body").is_empty());
        assert!(osc_notify_sequence(None, false, "Done", "Body").is_empty());
        assert!(osc_notify_sequence(Some("kitty"), false, "", "").is_empty());
        assert!(osc_notify_sequence(Some("WezTerm"), false, "\n\x07", "").is_empty());
    }

    #[test]
    fn osc_fallback_strips_control_characters_from_text() {
        // ESC/BEL/newlines in app-supplied text must never reach the wire:
        // they would terminate or hijack the sequence.
        let seq = osc_notify_sequence(
            Some("WezTerm"),
            false,
            "a\x1bb\x07c\nd\re\tf",
            "body\x1b]52;;evil",
        );
        assert_eq!(seq, b"\x1b]9;abcdef: body]52;;evil\x1b\\");
        assert!(
            !seq[1..seq.len() - 2].contains(&0x1b),
            "inner ESC leaked: {seq:?}"
        );
    }
}
