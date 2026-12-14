//! Review phase: show the generated TOML, confirm the write, and offer
//! to create the container immediately.

use anyhow::Result;

use super::confirm_default;
use crate::wizard::prompter::Prompter;

/// Print the TOML and ask whether to write it. An ephemeral run never
/// reaches here (the caller treats it as confirmed without writing).
pub(crate) fn prompt_write_confirm(prompter: &mut dyn Prompter, toml: &str) -> Result<bool> {
    println!("{toml}\n");
    confirm_default(prompter, "Write to config file?", true)
}

/// Offer to build/start right after writing ("Create now? [Y/n]").
pub(crate) fn prompt_create_now(prompter: &mut dyn Prompter) -> Result<bool> {
    confirm_default(prompter, "Create now?", true)
}
