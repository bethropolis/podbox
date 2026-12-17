//! Terminal OSC (Operating System Command) sequences as a pure codec.
//!
//! An OSC sequence is `ESC ] <code> [ ; <payload> ] (BEL | ST)`. The code is
//! a decimal number, and *everything* after the first `;` belongs to the
//! payload: standards are identified by code, never by a closed enum, so a
//! sequence from a terminal standard published after this crate was written
//! round-trips unchanged.
//!
//! The guest (notification fallback) and the host (`podbox build`/`pull`
//! progress) both emit terminal control bytes, so the encoder lives here
//! rather than in either surface. It is pure and wasm-safe: no I/O, no
//! environment reads, no dependency beyond `std`.

use std::fmt;

/// How an OSC sequence is terminated.
///
/// `ST` (`ESC \`) is the ECMA-48 terminator; `BEL` is the historical xterm
/// one that many terminals still accept. New code should emit `ST`; `BEL`
/// exists so the host can keep the exact bytes older tests and terminals
/// expect where that matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Terminator {
    Bel,
    St,
}

impl Terminator {
    /// The terminator's bytes.
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Bel => b"\x07",
            Self::St => b"\x1b\\",
        }
    }

    /// The terminator as an escape spelling for `format!`-built strings.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bel => "\x07",
            Self::St => "\u{1b}\\",
        }
    }
}

impl fmt::Display for Terminator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Bel => "BEL",
            Self::St => "ST",
        })
    }
}

/// One OSC sequence: a decimal code plus an opaque payload.
///
/// The payload keeps every `;`, `=`, and `:` it arrived with — splitting is
/// the standard's business, not the codec's. Construct with [`Sequence::new`]
/// (which strips control bytes from the payload) or parse bytes with
/// [`Sequence::parse`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Sequence {
    code: u32,
    payload: String,
}

impl Sequence {
    /// Build a sequence, stripping control bytes from `payload` so a hostile
    /// title/notification body cannot terminate the sequence early.
    pub fn new(code: u32, payload: impl Into<String>) -> Self {
        Self {
            code,
            payload: sanitize(&payload.into()),
        }
    }

    /// The numeric OSC code (`7`, `133`, `777`, `1337`, or anything newer).
    pub const fn code(&self) -> u32 {
        self.code
    }

    /// The payload, without the leading `;` separator.
    pub fn payload(&self) -> &str {
        &self.payload
    }

    /// The full sequence as bytes, using `terminator`.
    pub fn encode(&self, terminator: Terminator) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.payload.len());
        out.extend_from_slice(b"\x1b]");
        out.extend_from_slice(self.code.to_string().as_bytes());
        if !self.payload.is_empty() {
            out.push(b';');
            out.extend_from_slice(self.payload.as_bytes());
        }
        out.extend_from_slice(terminator.bytes());
        out
    }

    /// The full sequence as a `String` (the payload is already text).
    ///
    /// Matches [`Sequence::encode`] byte for byte: no separator when the
    /// payload is empty, so the two encoders never disagree.
    pub fn encode_string(&self, terminator: Terminator) -> String {
        if self.payload.is_empty() {
            format!("\u{1b}]{}{}", self.code, terminator.as_str())
        } else {
            format!(
                "\u{1b}]{};{}{}",
                self.code,
                self.payload,
                terminator.as_str()
            )
        }
    }

    /// Parse one OSC sequence from the start of `input`.
    ///
    /// Returns the sequence and the number of bytes consumed. `None` when the
    /// input does not start with `ESC ]`, has no decimal code, or is not
    /// terminated by `BEL` or `ST` yet. Concatenated sequences parse one at a
    /// time, which makes it the natural helper for tests and for future
    /// passthrough code.
    pub fn parse(input: &[u8]) -> Option<(Self, usize)> {
        let rest = input.strip_prefix(b"\x1b]")?;
        let code_len = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if code_len == 0 {
            return None;
        }
        let code: u32 = std::str::from_utf8(&rest[..code_len]).ok()?.parse().ok()?;
        let after_code = &rest[code_len..];
        let (payload, consumed_after_code) = if let Some(body) = after_code.strip_prefix(b";") {
            parse_body(body).map(|(payload, n)| (payload, n + 1))?
        } else {
            // A bare `ESC ] code BEL|ST` carries an empty payload.
            parse_body(after_code)?
        };
        Some((
            Self {
                code,
                payload: payload.to_string(),
            },
            2 + code_len + consumed_after_code,
        ))
    }
}

impl fmt::Display for Sequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.encode_string(Terminator::St))
    }
}

/// Split `body` into payload bytes and the bytes consumed, up to the first
/// `BEL` or `ST`. `None` when neither terminator is present.
fn parse_body(body: &[u8]) -> Option<(&str, usize)> {
    let mut i = 0;
    while i < body.len() {
        if body[i] == 0x07 {
            return std::str::from_utf8(&body[..i])
                .ok()
                .map(|payload| (payload, i + 1));
        }
        if body[i] == 0x1b && body.get(i + 1) == Some(&b'\\') {
            return std::str::from_utf8(&body[..i])
                .ok()
                .map(|payload| (payload, i + 2));
        }
        i += 1;
    }
    None
}

/// Strip control characters (ESC, BEL, C0/C1, DEL) from free text headed for
/// an OSC payload. Newlines go too: a sequence is never line-structured.
pub fn sanitize(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::{Sequence, Terminator, sanitize};

    #[test]
    fn encodes_known_and_future_codes_alike() {
        for code in [0, 7, 9, 133, 633, 777, 1337, 5522, 4_000_000_000] {
            let seq = Sequence::new(code, "payload");
            let bytes = seq.encode(Terminator::St);
            assert_eq!(
                bytes,
                format!("\u{1b}]{code};payload\u{1b}\\").as_bytes(),
                "code {code}"
            );
            assert_eq!(seq.encode_string(Terminator::St).as_bytes(), bytes);
        }
    }

    #[test]
    fn payload_keeps_structure_but_loses_controls() {
        let seq = Sequence::new(52, "c;base64\u{1b}]52;c;evil\u{07}\n");
        assert_eq!(seq.payload(), "c;base64]52;c;evil");
        // The stripped ESC/BEL leave one sequence, not two.
        assert_eq!(
            seq.encode(Terminator::Bel),
            b"\x1b]52;c;base64]52;c;evil\x07"
        );
        assert_eq!(
            seq.encode(Terminator::St),
            b"\x1b]52;c;base64]52;c;evil\x1b\\"
        );
    }

    #[test]
    fn empty_payload_round_trips_with_terminator() {
        // A bare code is spelled without a separator by both encoders.
        assert_eq!(
            Sequence::new(0, "").encode_string(Terminator::St),
            "\u{1b}]0\u{1b}\\"
        );
        assert_eq!(Sequence::new(0, "").encode(Terminator::Bel), b"\x1b]0\x07");
        assert_eq!(
            Sequence::new(0, "")
                .encode_string(Terminator::St)
                .as_bytes(),
            Sequence::new(0, "").encode(Terminator::St)
        );
        // An explicitly empty payload after `;` parses back as empty.
        let (seq, used) = Sequence::parse(b"\x1b]0;\x1b\\").expect("separator form");
        assert_eq!(seq.payload(), "");
        assert_eq!(used, 6);
    }

    #[test]
    fn parses_bel_and_st_and_consumes_one_sequence_at_a_time() {
        let input = b"\x1b]7;file://host/home\x07\x1b]133;A\x1b\\";
        let (first, used) = Sequence::parse(input).expect("first sequence");
        assert_eq!(first.code(), 7);
        assert_eq!(first.payload(), "file://host/home");
        assert_eq!(used, input.len() - "\x1b]133;A\x1b\\".len());
        let (second, used) = Sequence::parse(&input[used..]).expect("second sequence");
        assert_eq!(second.code(), 133);
        assert_eq!(second.payload(), "A");
        assert_eq!(used, "\x1b]133;A\x1b\\".len());
    }

    #[test]
    fn parses_bare_code_without_separator() {
        let (seq, used) = Sequence::parse(b"\x1b]133\x07").expect("bare code");
        assert_eq!(seq.code(), 133);
        assert_eq!(seq.payload(), "");
        assert_eq!(used, 6);
    }

    #[test]
    fn rejects_incomplete_garbage_and_overflow() {
        assert!(Sequence::parse(b"").is_none());
        assert!(Sequence::parse(b"\x1b]").is_none());
        assert!(Sequence::parse(b"\x1b];payload\x07").is_none());
        assert!(Sequence::parse(b"\x1b]7;unterminated").is_none());
        assert!(Sequence::parse(b"\x1b]99999999999999999999;\x07").is_none());
        assert!(Sequence::parse(b"plain text").is_none());
        assert!(
            Sequence::parse(b"\x1b]12;\xff\x07").is_none(),
            "invalid utf-8"
        );
    }

    #[test]
    fn parse_sanitizes_nothing_because_the_wire_is_opaque() {
        // Parsing preserves control-free payloads exactly; construction is
        // where sanitization happens (see the hostile-payload test above).
        let (seq, _) = Sequence::parse(b"\x1b]8;;https://example.com\x1b\\").unwrap();
        assert_eq!(seq.payload(), ";https://example.com");
    }

    #[test]
    fn sanitize_matches_construction() {
        assert_eq!(sanitize("a\u{0}b\u{7}c\u{1b}d\u{7f}e\nf"), "abcdef");
        assert_eq!(sanitize("keep ;; = : unicode ✔"), "keep ;; = : unicode ✔");
    }
}
