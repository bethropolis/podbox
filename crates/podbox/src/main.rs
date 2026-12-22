//! Binary entrypoint. All CLI behaviour lives in the library
//! (`podbox::app`) so it is unit-testable; this file only hands `main`
//! to [`podbox::app::main_entry`].

use std::process::ExitCode;

fn main() -> ExitCode {
    podbox::app::main_entry()
}
