//! CLI / unit tracing setup (spec 14/G1), lifted out of `main.rs` for
//! the M1 module move. Interactive commands log to stderr; long-running
//! units prefer journald and only fall back to stderr.

use crate::cli::Command;
use crate::commands;

/// Whether `command` is a long-running unit process rather than an
/// interactive CLI invocation. Units log to the journal; the CLI logs to
/// stderr so `-v` is visible in the terminal on systemd hosts.
fn is_unit_command(command: &Command) -> bool {
    matches!(
        command,
        Command::Serve(_) | Command::Compositor(_) | Command::InternalStdinWatchdog(_)
    )
}

/// Default tracing level when neither `PODBOX_LOG` nor `RUST_LOG` is set.
/// Interactive CLI defaults to `warn` (diagnostics only); long-running
/// units keep `info` in the journal.
fn default_level(verbosity: u8, unit: bool) -> &'static str {
    match verbosity {
        0 if unit => "info",
        0 => "warn",
        1 => "debug",
        _ => "trace",
    }
}

/// Build the env filter: `PODBOX_LOG` wins over `RUST_LOG`, which wins over
/// the verbosity-derived default. An empty or invalid value falls through
/// to the next source.
fn env_filter_from(
    verbosity: u8,
    unit: bool,
    podbox_log: Option<&str>,
    rust_log: Option<&str>,
) -> tracing_subscriber::EnvFilter {
    for value in [podbox_log, rust_log].into_iter().flatten() {
        let value = value.trim();
        if !value.is_empty() {
            if let Ok(filter) = tracing_subscriber::EnvFilter::try_new(value) {
                return filter;
            }
        }
    }
    tracing_subscriber::EnvFilter::new(default_level(verbosity, unit))
}

pub(super) fn init_tracing(verbosity: u8, command: &Command) {
    use tracing_subscriber::prelude::*;
    let unit = is_unit_command(command);
    let env_filter = env_filter_from(
        verbosity,
        unit,
        std::env::var("PODBOX_LOG").ok().as_deref(),
        std::env::var("RUST_LOG").ok().as_deref(),
    );
    if unit {
        // Long-running host units (serve/compositor/watchdog) run under
        // systemd: journald is the right sink, stderr only as fallback
        // when no journal socket is reachable (manual runs, tests).
        // The syslog identifier tags each role's events so they can be
        // filtered (`podbox events` reads the host one); event fields
        // are emitted unprefixed so the journal record reads
        // `container=… cap=… action=… outcome=… ms=…` (spec 14/G4).
        let identifier = match command {
            Command::Serve(_) => commands::events::HOST_EVENT_IDENTIFIER,
            Command::Compositor(_) => "podbox-compositor",
            _ => "podbox-unit",
        };
        if let Ok(layer) = tracing_journald::layer() {
            let layer = layer
                .with_syslog_identifier(identifier.to_string())
                .with_field_prefix(None);
            drop(
                tracing_subscriber::registry() // best effort: tracing init at startup; already-initialized must not abort the process
                    .with(env_filter)
                    .with(layer)
                    .try_init(),
            );
            return;
        }
    }
    // Interactive CLI: always stderr, even on systemd hosts. Installing
    // only the journald layer here made `-v`/`RUST_LOG` produce no visible
    // output on any systemd machine.
    drop(
        tracing_subscriber::fmt() // best effort: tracing init at startup; already-initialized must not abort the process
            .compact()
            .without_time()
            .with_target(verbosity >= 2)
            .with_env_filter(env_filter)
            .with_writer(std::io::stderr)
            .try_init(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::command::{CompositorArgs, InternalStdinWatchdogArgs, ServeArgs};

    #[test]
    fn unit_commands_are_serve_compositor_and_watchdog() {
        assert!(is_unit_command(&Command::Serve(ServeArgs {
            name: "dev".into(),
        })));
        assert!(is_unit_command(&Command::Compositor(CompositorArgs {
            name: "dev".into(),
        })));
        assert!(is_unit_command(&Command::InternalStdinWatchdog(
            InternalStdinWatchdogArgs { parent_pid: 1 }
        )));
    }

    #[test]
    fn cli_defaults_to_warn_and_units_to_info() {
        assert_eq!(default_level(0, false), "warn");
        assert_eq!(default_level(0, true), "info");
        assert_eq!(default_level(1, false), "debug");
        assert_eq!(default_level(1, true), "debug");
        assert_eq!(default_level(2, false), "trace");
    }

    #[test]
    fn podbox_log_wins_over_rust_log_and_verbosity() {
        let filter = env_filter_from(0, false, Some("podbox=debug"), Some("trace"));
        assert!(filter.to_string().contains("podbox=debug"), "{filter}");

        let filter = env_filter_from(0, false, None, Some("trace"));
        assert!(filter.to_string().contains("trace"), "{filter}");

        // Empty and invalid values fall through to the verbosity default.
        let filter = env_filter_from(1, false, Some("  "), Some("=not a filter="));
        assert!(filter.to_string().contains("debug"), "{filter}");
    }
}
