//! Host CLI application layer (spec 11/M1): the library half of the
//! `podbox` binary. `main.rs` only calls [`main_entry`]; everything
//! testable lives here so unit tests can reach it.
//!
//! Submodules mirror the former `main/*` helpers plus the pieces lifted
//! out of `main.rs`: [`dispatch`] classifies and runs commands, [`resolve`]
//! is the single config-resolution chain, [`handlers`] holds shared command
//! helpers, [`ctx`] threads dispatch-level flags into handlers, and
//! `tracing_init` / `last_error` own startup diagnostics.

mod ctx;
mod dispatch;
pub mod entry;
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "profile listing is stdout contract output; rebuild hints go to stderr"
)]
mod handlers;
mod last_error;
#[expect(
    clippy::print_stderr,
    reason = "first-run wizard offer is a diagnostic stderr notice"
)]
mod resolve;
mod tracing_init;

pub use ctx::Ctx;
pub use entry::main_entry;
