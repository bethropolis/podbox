//! Desktop integration phase: Wayland/X11/audio/D-Bus/GPU prompts gated
//! by [`HostFacts`], the integration-extras multiselect, XDG dirs, and
//! app/bin exports.

use anyhow::Result;

use crate::config::{ClipboardAccess, Config, ExportConfig, GpuMode, XdgDirConfig, XdgDirValue};
use crate::env::{HostFacts, PromptTopic, XDG_DIR_NAMES};

use super::{confirm_default, confirm_risky, print_list, split_list};
use crate::wizard::prompter::{Prompter, Question};

/// Print the one-line `skipped: <reason>` notice for a gated-off prompt.
pub(crate) fn print_skipped(facts: &HostFacts, topic: PromptTopic) {
    if let Some(reason) = facts.skip_reason(topic) {
        println!("  skipped: {reason}");
    }
}

pub(crate) fn prompt_desktop_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
    facts: &HostFacts,
) -> Result<()> {
    println!("\n── Desktop integration ──\n");

    if facts.prompt_applies(PromptTopic::Wayland) {
        config.integration.wayland =
            confirm_default(prompter, "Wayland support?", config.integration.wayland)?;
    } else {
        print_skipped(facts, PromptTopic::Wayland);
        config.integration.wayland = false;
    }

    if facts.prompt_applies(PromptTopic::X11) {
        config.integration.x11 = confirm_default(
            prompter,
            "X11 application support (uses Wayland)?",
            config.integration.x11,
        )?;
    } else {
        print_skipped(facts, PromptTopic::X11);
        config.integration.x11 = false;
    }
    if config.integration.x11 && !config.integration.wayland {
        config.integration.wayland = true;
        println!("  X11 needs Wayland; enabling Wayland.");
    }

    if facts.prompt_applies(PromptTopic::Audio) {
        config.integration.audio = confirm_default(
            prompter,
            "Audio support (PipeWire/PulseAudio)?",
            config.integration.audio,
        )?;
    } else {
        print_skipped(facts, PromptTopic::Audio);
        config.integration.audio = false;
    }

    if facts.prompt_applies(PromptTopic::Dbus) {
        config.integration.dbus = confirm_risky(
            prompter,
            "D-Bus session bus access?",
            "! the container can talk to host services over the session bus (filtered by xdg-dbus-proxy)",
            config.integration.dbus,
        )?;
    } else {
        print_skipped(facts, PromptTopic::Dbus);
        config.integration.dbus = false;
    }

    if facts.prompt_applies(PromptTopic::Gpu) {
        config.integration.gpu = prompt_gpu(prompter, config.integration.gpu)?;
    } else {
        print_skipped(facts, PromptTopic::Gpu);
        config.integration.gpu = GpuMode::Disabled;
    }

    config.integration.sync_themes = confirm_default(
        prompter,
        "Sync themes from host?",
        config.integration.sync_themes,
    )?;
    config.integration.sync_icons = confirm_default(
        prompter,
        "Sync icons from host?",
        config.integration.sync_icons,
    )?;
    config.integration.sync_fonts = confirm_default(
        prompter,
        "Sync fonts from host?",
        config.integration.sync_fonts,
    )?;

    let extras = prompt_integration_extras(prompter, config, facts)?;
    config.integration.notify = extras.0;
    config.integration.clipboard = extras.1;
    config.integration.xdg_open.enabled = extras.2;
    config.integration.ssh_agent = extras.3;
    config.integration.git_identity = extras.4;
    config.integration.gpg_agent = extras.5;

    if facts.prompt_applies(PromptTopic::XdgDirs) {
        config.integration.xdg_dirs =
            prompt_xdg_dirs(prompter, &config.integration.xdg_dirs, facts)?;
    } else {
        print_skipped(facts, PromptTopic::XdgDirs);
    }

    config.integration.export = prompt_export(prompter, &config.integration.export)?;
    Ok(())
}

pub(crate) fn prompt_gpu(prompter: &mut dyn Prompter, default: GpuMode) -> Result<GpuMode> {
    let items = ["auto", "enabled (DRI)", "nvidia", "disabled"];
    let default_index = match default {
        GpuMode::Auto => 0,
        GpuMode::Enabled => 1,
        GpuMode::Nvidia => 2,
        GpuMode::Disabled => 3,
    };
    let selection = prompter.select(&Question::new("GPU acceleration"), &items, default_index)?;
    Ok(match selection {
        0 => GpuMode::Auto,
        1 => GpuMode::Enabled,
        2 => GpuMode::Nvidia,
        _ => GpuMode::Disabled,
    })
}

/// Which integration extra a multiselect row toggles. Agent/identity rows
/// are dropped entirely when the host has no such socket/identity, and
/// isolation-reducing rows carry the `!` glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extra {
    Notify,
    Clipboard,
    XdgOpen,
    SshAgent,
    GitIdentity,
    GpgAgent,
}

pub(crate) fn prompt_integration_extras(
    prompter: &mut dyn Prompter,
    config: &Config,
    facts: &HostFacts,
) -> Result<(bool, ClipboardAccess, bool, bool, bool, bool)> {
    let mut rows: Vec<(Extra, &'static str, bool)> = vec![
        (
            Extra::Notify,
            "notify         (desktop notifications passthrough)",
            config.integration.notify,
        ),
        (
            Extra::Clipboard,
            "clipboard      (wl-copy/wl-paste passthrough)",
            config.integration.clipboard.allows_set(),
        ),
        (
            Extra::XdgOpen,
            "xdg_open       (open URIs on the host)",
            config.integration.xdg_open.enabled,
        ),
    ];
    if facts.prompt_applies(PromptTopic::SshAgent) {
        rows.push((
            Extra::SshAgent,
            "! ssh_agent     (forward SSH_AUTH_SOCK)",
            config.integration.ssh_agent,
        ));
    }
    if facts.prompt_applies(PromptTopic::GitIdentity) {
        rows.push((
            Extra::GitIdentity,
            "! git_identity  (host git name/email and safe.directory)",
            config.integration.git_identity,
        ));
    }
    if facts.prompt_applies(PromptTopic::GpgAgent) {
        rows.push((
            Extra::GpgAgent,
            "! gpg_agent     (forward the GPG agent socket)",
            config.integration.gpg_agent,
        ));
    }

    let items: Vec<&str> = rows.iter().map(|(_, label, _)| *label).collect();
    let defaults: Vec<bool> = rows.iter().map(|(_, _, on)| *on).collect();
    let selections = prompter.multiselect(
        &Question::with_help(
            "Integration extras (space to toggle, enter to confirm)",
            "! rows reach the host beyond the container sandbox",
        ),
        &items,
        &defaults,
    )?;

    // Unchecked means off (the historical multiselect semantics); rows
    // that were not offered at all (gated agents) also land here: off.
    let mut out = (false, ClipboardAccess::Off, false, false, false, false);
    for index in selections {
        match rows[index].0 {
            Extra::Notify => out.0 = true,
            // Checked means the pre-S5 `clipboard = true` behaviour: full access.
            Extra::Clipboard => out.1 = ClipboardAccess::Full,
            Extra::XdgOpen => out.2 = true,
            Extra::SshAgent => out.3 = true,
            Extra::GitIdentity => out.4 = true,
            Extra::GpgAgent => out.5 = true,
        }
    }
    Ok(out)
}

pub(crate) fn prompt_xdg_dirs(
    prompter: &mut dyn Prompter,
    current: &XdgDirConfig,
    facts: &HostFacts,
) -> Result<XdgDirConfig> {
    let current_values = [
        &current.documents,
        &current.downloads,
        &current.pictures,
        &current.music,
        &current.videos,
        &current.desktop,
        &current.projects,
    ];
    // Only offer directories that exist on this host (when we probed any).
    let offered: Vec<usize> = XDG_DIR_NAMES
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            facts.existing_xdg_dirs.is_empty() || facts.existing_xdg_dirs.contains(name)
        })
        .map(|(index, _)| index)
        .collect();
    let items: Vec<&str> = offered.iter().map(|&i| XDG_DIR_NAMES[i]).collect();
    let defaults: Vec<bool> = offered
        .iter()
        .map(|&i| current_values[i].is_enabled())
        .collect();
    let selections = prompter.multiselect(
        &Question::new("XDG directories to share (space to toggle, enter to confirm)"),
        &items,
        &defaults,
    )?;
    let selected: Vec<usize> = selections.iter().map(|&s| offered[s]).collect();

    let mut next = current.clone();
    let mut values = [
        &mut next.documents,
        &mut next.downloads,
        &mut next.pictures,
        &mut next.music,
        &mut next.videos,
        &mut next.desktop,
        &mut next.projects,
    ];
    for (index, value) in values.iter_mut().enumerate() {
        **value = xdg_value(current_values[index], selected.contains(&index));
    }
    Ok(next)
}

/// Keep a configured read-write choice when the directory stays enabled.
pub(crate) fn xdg_value(current: &XdgDirValue, selected: bool) -> XdgDirValue {
    if !selected {
        return XdgDirValue::Simple(false);
    }
    match current {
        XdgDirValue::Detailed { read_write, .. } => XdgDirValue::Detailed {
            enabled: true,
            read_write: *read_write,
        },
        XdgDirValue::Simple(_) => XdgDirValue::Simple(true),
    }
}

pub(crate) fn prompt_export(
    prompter: &mut dyn Prompter,
    current: &ExportConfig,
) -> Result<ExportConfig> {
    let apps = prompter.input(
        &Question::new("Apps to export to the host menu (comma/space-separated; empty for none)"),
        &current.apps.join(", "),
    )?;
    let apps = split_list(&apps);
    print_list("exported app(s)", &apps);
    let bins = prompter.input(
        &Question::new(
            "Binaries to shim into ~/.local/bin (comma/space-separated; empty for none)",
        ),
        &current.bins.join(", "),
    )?;
    let bins = split_list(&bins);
    print_list("exported bin(s)", &bins);
    Ok(ExportConfig { apps, bins })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_value_keeps_an_existing_read_write_choice() {
        let current = XdgDirValue::Detailed {
            enabled: true,
            read_write: true,
        };
        assert!(matches!(
            xdg_value(&current, true),
            XdgDirValue::Detailed {
                enabled: true,
                read_write: true
            }
        ));
        assert!(matches!(
            xdg_value(&current, false),
            XdgDirValue::Simple(false)
        ));
        assert!(matches!(
            xdg_value(&XdgDirValue::Simple(false), true),
            XdgDirValue::Simple(true)
        ));
    }
}
