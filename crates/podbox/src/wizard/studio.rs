//! Optional hand-off to the hosted Studio.
//!
//! This is deliberately best-effort: a headless host, a missing `xdg-open`,
//! or a declined prompt must never fail or delay a successful `init`. The
//! caller writes the config first and offers the Studio afterwards.
//!
//! The link carries the generated TOML in the same `#c=` payload the
//! Studio's own Share button produces: raw DEFLATE, base64url, no padding.
//! `website/src/design/islands/studio/share.ts` decodes it with
//! `DecompressionStream('deflate-raw')`.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::prompter::Prompter as _;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::write::DeflateEncoder;

/// The public Studio page. Keep in sync with the site's `base` in
/// `website/astro.config.mjs` and the `studio` route.
pub const STUDIO_URL: &str = "https://bethropolis.github.io/podbox/studio/";

/// How long a browser launcher may run before it is killed. Browsers hand
/// the URL to an existing instance and exit immediately; a launcher that
/// hangs (no display, no handler) should not hold up the terminal.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// Build a Studio share URL for `toml`, matching the site's `#c=` format.
///
/// Falls back to the bare Studio page when compression somehow fails; a
/// missing preload is better than a link that decodes to garbage.
pub fn share_url(toml: &str) -> String {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    let Ok(()) = encoder.write_all(toml.as_bytes()) else {
        return STUDIO_URL.to_string();
    };
    let Ok(compressed) = encoder.finish() else {
        return STUDIO_URL.to_string();
    };
    format!("{STUDIO_URL}#c={}", URL_SAFE_NO_PAD.encode(compressed))
}

/// Decode a bare Studio `#c=` payload (base64url, no padding, raw DEFLATE)
/// back into the TOML it carries. Padded encodings are accepted too.
pub fn decode_hash(hash: &str) -> anyhow::Result<String> {
    use std::io::Read as _;

    let trimmed = hash.trim();
    let compressed = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(trimmed))
        .map_err(|e| anyhow::anyhow!("invalid Studio hash (base64url): {e}"))?;
    let mut text = String::new();
    flate2::read::DeflateDecoder::new(compressed.as_slice())
        .read_to_string(&mut text)
        .map_err(|e| anyhow::anyhow!("invalid Studio hash (deflate): {e}"))?;
    Ok(text)
}

/// Decode a full Studio share URL (or anything containing a `#c=` payload,
/// or a bare payload) into the TOML it carries.
pub fn decode_link(link: &str) -> anyhow::Result<String> {
    let payload: String = link
        .split("#c=")
        .nth(1)
        .unwrap_or(link)
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='))
        .collect();
    if payload.is_empty() {
        anyhow::bail!("no #c= payload found in Studio link");
    }
    decode_hash(&payload)
}

/// Print the Studio share URL without trying to open a browser.
pub fn print_studio_url(toml: &str) {
    println!("\nWeb Studio: {}", share_url(toml));
}

/// Offer the Studio after a successful write. `print_only` is the
/// `--print-url` path: print and skip the prompt.
pub fn offer_studio(toml: &str, print_only: bool) {
    let url = share_url(toml);
    if print_only {
        println!("\nWeb Studio: {url}");
        return;
    }

    let mut prompter = super::prompter::DialoguerPrompter::new();
    let open = prompter
        .confirm(
            &super::prompter::Question::new("Open this setup in the web Studio?"),
            false,
        )
        .unwrap_or(false);
    if !open {
        return;
    }

    if open_in_browser(&url) {
        println!("Opened {url}");
    } else {
        eprintln!("Could not open a browser; the Studio is at {url}");
    }
}

/// Try the common Linux URL openers in order. Returns whether one succeeded.
#[expect(
    clippy::disallowed_methods,
    reason = "spawn_interactive_timeout_with_stdio takes a pre-built Command so opener stdio can be nulled"
)]
fn open_in_browser(url: &str) -> bool {
    const OPENERS: &[(&str, &[&str])] = &[
        ("xdg-open", &[]),
        ("gio", &["open"]),
        ("sensible-browser", &[]),
    ];

    OPENERS.iter().any(|(bin, args)| {
        let mut command = Command::new(bin);
        command
            .args(args.iter().copied())
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::process::spawn_interactive_timeout_with_stdio(&mut command, OPEN_TIMEOUT)
            .is_ok_and(|status| status.success())
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use flate2::read::DeflateDecoder;

    use super::{STUDIO_URL, decode_hash, decode_link, share_url};

    #[test]
    fn studio_url_is_the_published_https_page() {
        assert!(STUDIO_URL.starts_with("https://"));
        assert!(STUDIO_URL.contains("/podbox/studio"));
        assert!(STUDIO_URL.ends_with("studio/"));
    }

    #[test]
    fn share_url_round_trips_the_generated_toml() {
        let toml = "[image]\nbase = \"fedora:44\"\n\n[container]\nname = \"dev\"\n";
        let url = share_url(toml);
        let payload = url
            .strip_prefix(&format!("{STUDIO_URL}#c="))
            .expect("share URL prefix");
        assert!(!payload.contains(['+', '/', '=']), "base64url, no padding");

        let compressed = URL_SAFE_NO_PAD.decode(payload).expect("decode base64url");
        let mut decoded = String::new();
        DeflateDecoder::new(compressed.as_slice())
            .read_to_string(&mut decoded)
            .expect("inflate deflate-raw");
        assert_eq!(decoded, toml);
    }

    #[test]
    fn decode_link_and_hash_round_trip_share_url() {
        let toml = "[container]\nname = \"dev\"\n";
        let url = share_url(toml);
        assert_eq!(decode_link(&url).unwrap(), toml);
        let hash = url.split("#c=").nth(1).unwrap();
        assert_eq!(decode_hash(hash).unwrap(), toml);
        assert!(decode_link("https://example.invalid/studio/").is_err());
    }
}
