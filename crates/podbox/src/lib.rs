//! `podbox` — Podman-native container environment manager.
//!
//! Turns a single TOML definition file into a fully integrated,
//! systemd-managed container environment with selective XDG directory
//! sharing, Wayland/audio passthrough, GPU acceleration, and desktop
//! integration (`.desktop` export, binary shims).

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Descriptive build string (`v0.9.6`, `v0.9.6-3-gabc123`, or `-dirty`).
/// Machine clients should read [`VERSION`] for semver and this for display.
pub const BUILD_VERSION: &str = env!("PODBOX_BUILD");

// Pure modules: config schema, validation, and Quadlet codegen. These have
// no Linux/host dependencies and compile for wasm32-unknown-unknown
// (see the `cli` feature below) so the website Studio can share them.
// Modules `podbox-wasm` does not use are `#[doc(hidden)]`: they stay `pub`
// for the host CLI and tests, but only the wasm-used surface above (`codegen`,
// `config`, `contract`, `env`, `error`, `tomlscan`, `xdg`) is documented API.
#[expect(
    clippy::print_stderr,
    reason = "generate_container prints non-fatal warnings to stderr; generate_container_with_warnings is the collecting twin"
)]
pub mod codegen;
pub mod config;
#[expect(
    clippy::print_stdout,
    reason = "JSON/NDJSON envelope emission is the stdout client contract (docs/clients.md)"
)]
pub mod contract;
#[doc(hidden)]
pub mod diagnose;
pub mod env;
pub mod error;
#[doc(hidden)]
pub mod fsutil;
#[doc(hidden)]
pub mod guest;
#[doc(hidden)]
pub mod profiles;
#[doc(hidden)]
pub mod protocol;
#[doc(hidden)]
pub mod publish;
pub mod tomlscan;
pub mod xdg;

// Linux / host CLI modules. Gated behind the `cli` feature (enabled by
// default) so `podbox-wasm` can depend on this crate with
// `default-features = false`.
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod app;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "build progress and --dry-run previews are intentional stdout; failure tails go to stderr"
)]
#[doc(hidden)]
pub mod build;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod cli;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "command data output, dry-run previews, and progress confirmations are intentional stdout; warnings go to stderr"
)]
#[doc(hidden)]
pub mod commands;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod compositor;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod diff;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod editor;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "export confirmations are user-facing stdout output; warnings go to stderr"
)]
#[doc(hidden)]
pub mod export;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod history;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stderr,
    reason = "podbox.schema mismatch warning is diagnostic stderr output"
)]
#[doc(hidden)]
pub mod labels;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod lock;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod podman;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod ports;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod process;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "install previews (dry-run) and confirmations are intentional stdout; warnings go to stderr"
)]
#[doc(hidden)]
pub mod quadlet_install;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod socket_host;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod stats;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stderr,
    reason = "linger/heal warnings are diagnostic stderr output"
)]
#[doc(hidden)]
pub mod systemd;
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod ui;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "interactive wizard terminal UI: prompts/summaries on stdout, validation errors on stderr"
)]
#[doc(hidden)]
pub mod wizard;
