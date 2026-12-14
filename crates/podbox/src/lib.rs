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
pub mod diagnose;
pub mod env;
pub mod error;
pub mod fsutil;
pub mod guest;
pub mod profiles;
pub mod protocol;
pub mod publish;
pub mod tomlscan;
pub mod xdg;

// Linux / host CLI modules. Gated behind the `cli` feature (enabled by
// default) so `podbox-wasm` can depend on this crate with
// `default-features = false`.
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "build progress and --dry-run previews are intentional stdout; failure tails go to stderr"
)]
pub mod build;
#[cfg(feature = "cli")]
pub mod cli;
#[cfg(feature = "cli")]
pub mod compositor;
#[cfg(feature = "cli")]
pub mod diff;
#[cfg(feature = "cli")]
pub mod editor;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "export confirmations are user-facing stdout output; warnings go to stderr"
)]
pub mod export;
#[cfg(feature = "cli")]
pub mod history;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stderr,
    reason = "podbox.schema mismatch warning is diagnostic stderr output"
)]
pub mod labels;
#[cfg(feature = "cli")]
pub mod lock;
#[cfg(feature = "cli")]
pub mod podman;
#[cfg(feature = "cli")]
pub mod ports;
#[cfg(feature = "cli")]
pub mod process;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "install previews (dry-run) and confirmations are intentional stdout; warnings go to stderr"
)]
pub mod quadlet_install;
#[cfg(feature = "cli")]
pub mod socket_host;
#[cfg(feature = "cli")]
pub mod stats;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stderr,
    reason = "linger/heal warnings are diagnostic stderr output"
)]
pub mod systemd;
#[cfg(feature = "cli")]
pub mod ui;
#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "interactive wizard terminal UI: prompts/summaries on stdout, validation errors on stderr"
)]
pub mod wizard;
