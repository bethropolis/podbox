//! `podbox publish`: turn repo definitions into prebuilt OCI images.
//!
//! Pure core (manifest parsing, discovery, naming, tag expansion, plan,
//! build-key, labels) compiles without the `cli` feature so the wasm
//! engine can share it. I/O (registry probes, engine invocation, event
//! rendering) is behind `#[cfg(feature = "cli")]`.

pub mod build_context;
pub mod build_key;
pub mod context;
pub mod discover;
pub mod events;
pub mod labels;
pub mod manifest;
pub mod naming;
pub mod plan;
pub mod tags;

#[cfg(feature = "cli")]
pub mod engine;
#[cfg(feature = "cli")]
pub mod registry;

#[cfg(feature = "cli")]
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "publish progress and would/push previews are intentional output; failures go to stderr"
)]
pub mod commands;
