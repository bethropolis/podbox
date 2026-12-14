//! Lifecycle phase: Quadlet/autostart, on-stop behaviour, auto-update
//! and auto-checkpoint toggles.

use anyhow::Result;

use crate::config::{Config, OnStop};

use super::confirm_default;
use crate::wizard::prompter::{Prompter, Question};

pub(crate) fn prompt_lifecycle_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
) -> Result<()> {
    println!("\n── Lifecycle ──\n");
    let (quadlet, autostart) = prompt_lifecycle(
        prompter,
        config.lifecycle.quadlet,
        config.lifecycle.autostart,
    )?;
    config.lifecycle.quadlet = quadlet;
    config.lifecycle.autostart = autostart;
    config.lifecycle.on_stop = prompt_on_stop(prompter, config.lifecycle.on_stop)?;
    config.lifecycle.auto_update = prompt_auto_update(prompter, config)?;
    config.lifecycle.auto_checkpoint =
        prompt_auto_checkpoint(prompter, config.lifecycle.auto_checkpoint)?;
    Ok(())
}

pub(crate) fn prompt_lifecycle(
    prompter: &mut dyn Prompter,
    quadlet: bool,
    autostart: bool,
) -> Result<(bool, bool)> {
    let quadlet = confirm_default(prompter, "Quadlet + systemd management?", quadlet)?;
    let autostart = if quadlet {
        confirm_default(prompter, "Auto-start at login?", autostart)?
    } else {
        false
    };
    Ok((quadlet, autostart))
}

pub(crate) fn prompt_on_stop(prompter: &mut dyn Prompter, default: OnStop) -> Result<OnStop> {
    let items = [
        "keep    (container stays stopped until started again)",
        "remove  (auto-clean container on stop)",
    ];
    let default_index = match default {
        OnStop::Keep => 0,
        OnStop::Remove => 1,
    };
    let selection = prompter.select(&Question::new("On-stop behavior"), &items, default_index)?;
    Ok(if selection == 0 {
        OnStop::Keep
    } else {
        OnStop::Remove
    })
}

pub(crate) fn prompt_auto_update(prompter: &mut dyn Prompter, config: &Config) -> Result<bool> {
    let is_prebuilt = matches!(
        config.image.source(),
        crate::config::ImageSource::Prebuilt { .. }
    );
    if !is_prebuilt {
        let enabled = confirm_default(
            prompter,
            "Auto-update image? (only works with prebuilt images)",
            config.lifecycle.auto_update,
        )?;
        if enabled {
            eprintln!(
                "Warning: auto_update is enabled but the image is built from source. Auto-update requires a prebuilt image."
            );
        }
        return Ok(enabled);
    }
    confirm_default(prompter, "Auto-update image?", config.lifecycle.auto_update)
}

pub(crate) fn prompt_auto_checkpoint(prompter: &mut dyn Prompter, default: bool) -> Result<bool> {
    confirm_default(
        prompter,
        "Checkpoint before updates and rebuilds (enables rollback)?",
        default,
    )
}
