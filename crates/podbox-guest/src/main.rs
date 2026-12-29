mod daemon;
mod entry;
mod error;
mod interceptors;
mod protocol;
mod socket;

use std::path::Path;

use tracing_subscriber::filter::LevelFilter;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Parse a bare log level, case-insensitively: `off`, `error`, `warn`,
/// `info`, `debug` or `trace` (whitespace around the value is ignored).
///
/// The guest ships without `tracing-subscriber`'s `env-filter` feature
/// (it drags regex-class dependencies into every image), so full filter
/// expressions are not supported. As a compatibility shim for
/// `target=level` values inherited from `RUST_LOG`, the substring after
/// the last `=` is taken as the level attempt when the value contains
/// one. Anything else — empty, a bare target, or an unrecognised level
/// after the last `=` — yields `None` and the caller falls back.
fn parse_log_level(value: &str) -> Option<LevelFilter> {
    let candidate = match value.rsplit_once('=') {
        Some((_, level)) => level,
        None => value,
    }
    .trim();
    match candidate.to_ascii_lowercase().as_str() {
        "off" => Some(LevelFilter::OFF),
        "error" => Some(LevelFilter::ERROR),
        "warn" => Some(LevelFilter::WARN),
        "info" => Some(LevelFilter::INFO),
        "debug" => Some(LevelFilter::DEBUG),
        "trace" => Some(LevelFilter::TRACE),
        _ => None,
    }
}

/// Guest log level: `PODBOX_GUEST_LOG` wins over `RUST_LOG` (kept for
/// back-compatibility with the filter the guest used to read from it),
/// which wins over the default `info` — the guest's previous default.
/// An empty or unrecognised value falls through to the next source
/// instead of failing startup.
fn level_filter_from(podbox_guest_log: Option<&str>, rust_log: Option<&str>) -> LevelFilter {
    podbox_guest_log
        .and_then(parse_log_level)
        .or_else(|| rust_log.and_then(parse_log_level))
        .unwrap_or(LevelFilter::INFO)
}

fn init_tracing() {
    use tracing_subscriber::prelude::*;
    let level = level_filter_from(
        std::env::var("PODBOX_GUEST_LOG").ok().as_deref(),
        std::env::var("RUST_LOG").ok().as_deref(),
    );
    if let Ok(layer) = tracing_journald::layer() {
        let _ = tracing_subscriber::registry() // best effort: tracing init at startup; already-initialized must not abort the process
            .with(level)
            .with(layer)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt() // best effort: tracing init at startup; already-initialized must not abort the process
            .with_max_level(level)
            .with_writer(std::io::stderr)
            .try_init();
    }
}

fn main() {
    init_tracing();
    let args: Vec<String> = std::env::args().collect();
    let argv0 = args
        .first()
        .map_or("podbox-guest", std::string::String::as_str);
    let name = Path::new(argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("podbox-guest");

    let result = match name {
        "podbox-guest" => match args.get(1).map(std::string::String::as_str) {
            Some("--daemon") => daemon::run(),
            Some("--diagnose") => daemon::diagnose(),
            Some("--refresh-path") => daemon::refresh_user_path(),
            Some("--entry") => {
                let cmd = if args.len() > 2 {
                    args[2..].to_vec()
                } else {
                    Vec::new()
                };
                entry::run(&cmd);
            }
            _ => {
                eprintln!(
                    "Usage: podbox-guest --daemon | --diagnose | --refresh-path | --entry <cmd...>"
                );
                std::process::exit(1);
            }
        },
        "notify-send" => {
            interceptors::notify::run(&args);
            Ok(())
        }
        "host-exec" => {
            interceptors::host_exec::run(&args);
            Ok(())
        }
        "xdg-open" => {
            interceptors::xdg_open::run(&args);
            Ok(())
        }
        "podbox-clipboard" => {
            interceptors::clipboard::run(&args);
            Ok(())
        }
        custom_cmd => {
            interceptors::host_exec::run_as_command(custom_cmd, &args[1..]);
            Ok(())
        }
    };

    if let Err(e) = result {
        eprintln!("podbox-guest error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_level_parses_bare_level_names_case_insensitively() {
        assert_eq!(parse_log_level("debug"), Some(LevelFilter::DEBUG));
        assert_eq!(parse_log_level("  TRACE "), Some(LevelFilter::TRACE));
        assert_eq!(parse_log_level("off"), Some(LevelFilter::OFF));
    }

    #[test]
    fn log_level_takes_substring_after_last_equals() {
        assert_eq!(
            parse_log_level("podbox_guest=debug"),
            Some(LevelFilter::DEBUG)
        );
        assert_eq!(parse_log_level("a=b=error"), Some(LevelFilter::ERROR));
    }

    #[test]
    fn log_level_rejects_empty_and_unknown_values() {
        assert!(parse_log_level("").is_none());
        assert!(parse_log_level("bogus").is_none());
        assert!(parse_log_level("podbox_guest=").is_none());
        assert!(parse_log_level("podbox_guest").is_none());
    }

    #[test]
    fn guest_log_beats_rust_log_and_default_is_info() {
        assert_eq!(
            level_filter_from(Some("debug"), Some("error")),
            LevelFilter::DEBUG
        );
        assert_eq!(
            level_filter_from(Some("bogus"), Some("warn")),
            LevelFilter::WARN
        );
        assert_eq!(level_filter_from(None, None), LevelFilter::INFO);
        assert_eq!(level_filter_from(Some(""), None), LevelFilter::INFO);
    }
}
