//! Hardware phase: device passthrough presets.

use anyhow::Result;

use crate::config::{Config, HardwareConfig};

use crate::wizard::prompter::{Prompter, Question};

pub(crate) fn prompt_hardware_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
) -> Result<()> {
    println!("\n── Hardware ──\n");
    config.integration.hardware = prompt_hardware(prompter, &config.integration.hardware)?;
    Ok(())
}

pub(crate) fn prompt_hardware(
    prompter: &mut dyn Prompter,
    current: &HardwareConfig,
) -> Result<HardwareConfig> {
    let items = [
        "kvm       — nested virtualisation / Android emulators",
        "joystick  — gamepads (/dev/input, /dev/uinput)",
        "webcam    — /dev/video*, /dev/media*",
        "serial    — microcontrollers (/dev/ttyUSB*, /dev/ttyACM*)",
        "yubikey   — smartcards and 2FA (pcscd, /dev/hidraw*)",
        "usb       — adb, fastboot, SDR (broad; /dev/bus/usb)",
    ];
    let defaults = [
        current.kvm,
        current.joystick,
        current.webcam,
        current.serial,
        current.yubikey,
        current.usb,
    ];
    let selections = prompter.multiselect(
        &Question::with_help(
            "Hardware passthrough (space to toggle, enter to confirm)",
            "! checked devices become visible to the container",
        ),
        &items,
        &defaults,
    )?;
    Ok(HardwareConfig {
        kvm: selections.contains(&0),
        joystick: selections.contains(&1),
        webcam: selections.contains(&2),
        serial: selections.contains(&3),
        yubikey: selections.contains(&4),
        usb: selections.contains(&5),
    })
}
