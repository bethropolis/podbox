use std::io::Write as _;

use crate::interceptors::{send_to_host, send_to_host_and_read_response};
use crate::protocol::osc::{self, Sequence, Terminator};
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
    let term = std::env::var("TERM").ok();
    let seq = osc_notify_sequence(term_program.as_deref(), term.as_deref(), vte, summary, body);
    if seq.is_empty() {
        return false;
    }
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&seq).is_ok() && stdout.flush().is_ok()
}

/// How one terminal-native notification packs its text into an OSC payload.
///
/// A shape is a payload grammar, not a terminal: several programs share one
/// (OSC 9 is the de-facto iTerm2 spelling that other terminals copied).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotifyShape {
    /// OSC 9 `<summary>: <body>` — iTerm2, `WezTerm`, Windows Terminal, VS Code.
    Osc9,
    /// OSC 777 `notify;<summary>;<body>` — the VTE-family extension.
    Notify777,
    /// OSC 99 `i=1:d=0:p=title;<summary>` then `i=1:p=body;<body>` — kitty.
    /// [H] parameter spelling from kitty's published spec, not live-verified.
    Kitty99,
}

/// One registry row: the identities that speak `shape`.
///
/// Terminal detection is data so a new terminal is a row, not a new match
/// arm. Matching is exact on the values terminals actually export:
/// `TERM_PROGRAM` is program identity, `TERM` is the terminfo name
/// (`xterm-kitty`, `xterm-ghostty`, `foot-direct`, ...).
#[derive(Debug)]
struct NotifyTerminal {
    programs: &'static [&'static str],
    terms: &'static [&'static str],
    shape: NotifyShape,
}

/// Terminals known to render one of the notification dialects. Rows are
/// consulted by `TERM_PROGRAM` first (most specific) and then `TERM`.
const NOTIFY_TERMINALS: &[NotifyTerminal] = &[
    NotifyTerminal {
        programs: &["kitty"],
        terms: &["xterm-kitty"],
        shape: NotifyShape::Kitty99,
    },
    NotifyTerminal {
        programs: &["ghostty"],
        terms: &["xterm-ghostty", "ghostty"],
        shape: NotifyShape::Notify777,
    },
    NotifyTerminal {
        programs: &["foot"],
        terms: &["foot", "foot-direct", "foot-extra"],
        shape: NotifyShape::Notify777,
    },
    NotifyTerminal {
        programs: &["iTerm.app", "WezTerm", "WindowsTerminal", "vscode"],
        terms: &[],
        shape: NotifyShape::Osc9,
    },
];

/// Dialect for any other VTE-derived terminal (`VTE_VERSION` present): the
/// VTE family ships the OSC 777 extension, so it is the safe default there.
const VTE_SHAPE: NotifyShape = NotifyShape::Notify777;

/// Resolve a terminal's dialect from the registry.
///
/// `TERM_PROGRAM` wins over `TERM` because a program can be launched under a
/// foreign terminfo name; the env var describes the program itself. The bare
/// VTE signal is the fallback only, so a named OSC 9 terminal stays OSC 9
/// even when it also exports `VTE_VERSION`.
fn notify_shape(term_program: Option<&str>, term: Option<&str>, vte: bool) -> Option<NotifyShape> {
    NOTIFY_TERMINALS
        .iter()
        .find(|row| term_program.is_some_and(|p| row.programs.contains(&p)))
        .or_else(|| {
            NOTIFY_TERMINALS
                .iter()
                .find(|row| term.is_some_and(|t| row.terms.contains(&t)))
        })
        .map(|row| row.shape)
        .or(if vte { Some(VTE_SHAPE) } else { None })
}

/// Pure fallback sequence for a terminal-native notification (spec 09/O5).
///
/// `term_program`, `term` and `vte` are the terminal facts the caller read
/// from the environment; selection and payload framing are registry data,
/// and every sequence is emitted through the shared [`Sequence`] codec so
/// there is one place that spells `ESC ] code ; payload ST`.
///
/// Unknown terminals and empty text yield an empty sequence (the caller
/// keeps the historical failure path).
pub(crate) fn osc_notify_sequence(
    term_program: Option<&str>,
    term: Option<&str>,
    vte: bool,
    summary: &str,
    body: &str,
) -> Vec<u8> {
    let summary = osc::sanitize(summary);
    let body = osc::sanitize(body);
    if summary.is_empty() && body.is_empty() {
        return Vec::new();
    }
    let Some(shape) = notify_shape(term_program, term, vte) else {
        return Vec::new();
    };

    let mut out: Vec<u8> = Vec::new();
    match shape {
        NotifyShape::Osc9 => {
            let payload = if body.is_empty() {
                summary
            } else {
                format!("{summary}: {body}")
            };
            out.extend(Sequence::new(9, payload).encode(Terminator::St));
        }
        NotifyShape::Notify777 => {
            let payload = if body.is_empty() {
                format!("notify;{summary}")
            } else {
                format!("notify;{summary};{body}")
            };
            out.extend(Sequence::new(777, payload).encode(Terminator::St));
        }
        NotifyShape::Kitty99 => {
            out.extend(
                Sequence::new(99, format!("i=1:d=0:p=title;{summary}")).encode(Terminator::St),
            );
            if !body.is_empty() {
                out.extend(Sequence::new(99, format!("i=1:p=body;{body}")).encode(Terminator::St));
            }
        }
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
        let seq = osc_notify_sequence(Some("kitty"), None, false, "Done", "Build finished");
        assert_eq!(
            seq,
            b"\x1b]99;i=1:d=0:p=title;Done\x1b\\\x1b]99;i=1:p=body;Build finished\x1b\\"
        );
        // Empty body emits only the title command.
        let seq = osc_notify_sequence(Some("kitty"), None, false, "Done", "");
        assert_eq!(seq, b"\x1b]99;i=1:d=0:p=title;Done\x1b\\");
    }

    #[test]
    fn osc_fallback_vte_family_uses_777_notify() {
        let expected: &[u8] = b"\x1b]777;notify;Done;Build finished\x1b\\";
        assert_eq!(
            osc_notify_sequence(None, None, true, "Done", "Build finished"),
            expected
        );
        assert_eq!(
            osc_notify_sequence(Some("ghostty"), None, false, "Done", "Build finished"),
            expected
        );
        assert_eq!(
            osc_notify_sequence(Some("foot"), None, true, "Done", "Build finished"),
            expected
        );
    }

    #[test]
    fn osc_fallback_selects_by_term_when_term_program_is_absent() {
        // tmux, ssh and plain shells often have no TERM_PROGRAM, but TERM
        // still names the terminal's terminfo entry.
        assert_eq!(
            osc_notify_sequence(None, Some("xterm-kitty"), false, "Done", ""),
            b"\x1b]99;i=1:d=0:p=title;Done\x1b\\"
        );
        assert_eq!(
            osc_notify_sequence(None, Some("xterm-ghostty"), false, "Done", ""),
            b"\x1b]777;notify;Done\x1b\\"
        );
        assert_eq!(
            osc_notify_sequence(None, Some("foot-direct"), true, "Done", ""),
            b"\x1b]777;notify;Done\x1b\\"
        );
        // A TERM_PROGRAM row wins over a conflicting TERM and over VTE.
        assert_eq!(
            osc_notify_sequence(Some("kitty"), Some("xterm-256color"), true, "Done", ""),
            b"\x1b]99;i=1:d=0:p=title;Done\x1b\\"
        );
    }

    #[test]
    fn notify_registry_rows_are_well_formed() {
        // Every row must be reachable (at least one identity) and speak a
        // real shape; adding a terminal is one row, not a new match arm.
        for row in NOTIFY_TERMINALS {
            assert!(
                !row.programs.is_empty() || !row.terms.is_empty(),
                "unreachable registry row: {row:?}"
            );
            assert!(
                matches!(
                    row.shape,
                    NotifyShape::Osc9 | NotifyShape::Notify777 | NotifyShape::Kitty99
                ),
                "unknown shape"
            );
        }
    }

    #[test]
    fn osc_fallback_iterm_family_uses_osc9() {
        let expected: &[u8] = b"\x1b]9;Done: Build finished\x1b\\";
        for program in ["iTerm.app", "WezTerm", "WindowsTerminal", "vscode"] {
            assert_eq!(
                osc_notify_sequence(Some(program), None, false, "Done", "Build finished"),
                expected,
                "{program}"
            );
        }
        assert_eq!(
            osc_notify_sequence(Some("WezTerm"), None, false, "Done", ""),
            b"\x1b]9;Done\x1b\\"
        );
    }

    #[test]
    fn osc_fallback_unknown_terminal_and_empty_text_emit_nothing() {
        assert!(
            osc_notify_sequence(Some("xterm"), Some("xterm-256color"), false, "Done", "Body")
                .is_empty()
        );
        assert!(osc_notify_sequence(None, None, false, "Done", "Body").is_empty());
        assert!(osc_notify_sequence(Some("kitty"), None, false, "", "").is_empty());
        assert!(osc_notify_sequence(Some("WezTerm"), None, false, "\n\x07", "").is_empty());
    }

    #[test]
    fn osc_fallback_strips_control_characters_from_text() {
        // ESC/BEL/newlines in app-supplied text must never reach the wire:
        // they would terminate or hijack the sequence.
        let seq = osc_notify_sequence(
            Some("WezTerm"),
            None,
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
