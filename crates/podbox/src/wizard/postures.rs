//! Wizard prompt for the shared posture presets.
//!
//! The posture data itself (overlays, labels, summaries, aliases) lives in
//! [`crate::profiles::postures`] so the wizard and the website Studio read
//! one source.

pub use crate::profiles::postures::Posture;

use anyhow::Result;

use super::prompter::{Prompter, Question};

/// Ask for the posture. Defaults to Desktop — the profile fast path this
/// replaces was already a desktop-shaped setup.
pub fn prompt_posture(prompter: &mut dyn Prompter) -> Result<Posture> {
    let items: Vec<&str> = Posture::ALL.iter().map(|p| p.label()).collect();
    let selection = prompter.select(
        &Question::new("Setup style (posture)"),
        &items,
        Posture::ALL
            .iter()
            .position(|p| *p == Posture::Desktop)
            .unwrap_or(0),
    )?;
    Ok(Posture::ALL[selection])
}
