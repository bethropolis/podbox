use std::collections::HashMap;

use crate::config::{
    ClipboardAccess, Config, GpuMode, IntegrationConfig, XdgDirConfig, XdgDirValue,
};

/// Raw OCI labels read from `podman inspect`.
pub type LabelMap = HashMap<String, String>;

/// Fetch the OCI labels for a local image tag.
pub fn fetch(image_ref: &str) -> anyhow::Result<LabelMap> {
    let output = crate::process::run_piped(
        "podman",
        &crate::process::args(&["inspect", "--format", "{{json .Labels}}", image_ref]),
    )?;

    if !output.status.success() {
        return Ok(LabelMap::new());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let map: LabelMap = serde_json::from_str(stdout.trim()).unwrap_or_default();
    Ok(map)
}

/// Boolean integration flags an image label may fill in. The label key is
/// `podbox.integration.<name>`; the explicit path is the matching
/// `integration.<name>` definition key.
///
/// `xdg_open` is not here: as a table-or-bool shape its label only flips
/// `enabled`, so it is applied separately below.
const BOOL_FIELDS: &[&str] = &[
    "wayland",
    "audio",
    "dbus",
    "notify",
    "sync_fonts",
    "sync_icons",
    "sync_themes",
];

/// XDG directory flags an image label may fill in, same key scheme under
/// `podbox.xdg_dirs.<name>`.
const XDG_FIELDS: &[&str] = &[
    "documents",
    "downloads",
    "pictures",
    "music",
    "videos",
    "desktop",
    "projects",
];

fn bool_field<'a>(integration: &'a mut IntegrationConfig, name: &str) -> Option<&'a mut bool> {
    Some(match name {
        "wayland" => &mut integration.wayland,
        "audio" => &mut integration.audio,
        "dbus" => &mut integration.dbus,
        "notify" => &mut integration.notify,
        "sync_fonts" => &mut integration.sync_fonts,
        "sync_icons" => &mut integration.sync_icons,
        "sync_themes" => &mut integration.sync_themes,
        _ => return None,
    })
}

fn xdg_field<'a>(dirs: &'a mut XdgDirConfig, name: &str) -> Option<&'a mut XdgDirValue> {
    Some(match name {
        "documents" => &mut dirs.documents,
        "downloads" => &mut dirs.downloads,
        "pictures" => &mut dirs.pictures,
        "music" => &mut dirs.music,
        "videos" => &mut dirs.videos,
        "desktop" => &mut dirs.desktop,
        "projects" => &mut dirs.projects,
        _ => return None,
    })
}

/// Apply podbox label defaults to a Config, with the user config winning
/// on every field that was explicitly set.
///
/// Precedence: an explicitly set definition value (including values from
/// `extends` profiles) beats an image label, which beats the built-in
/// default. Explicitness is tracked in [`Config::explicit_keys`].
///
/// Only `podbox.*` label keys are read; unknown keys are ignored.
pub fn apply_defaults(config: &mut Config, labels: &LabelMap) {
    // Schema check
    match labels.get("podbox.schema").map(|s| s.as_str()) {
        Some("1") => {}
        Some(v) => {
            eprintln!(
                "Warning: image declares podbox.schema={v}, host supports 1. \
                 Ignoring image labels."
            );
            return;
        }
        None => return,
    }

    let int = &mut config.integration;

    for name in BOOL_FIELDS {
        if config
            .explicit_keys
            .contains(&format!("integration.{name}"))
        {
            continue;
        }
        let key = format!("podbox.integration.{name}");
        if let Some(v) = labels.get(&key)
            && let Some(field) = bool_field(int, name)
        {
            *field = v == "true";
        }
    }

    // Clipboard is a bool-or-string mode, like gpu below: the label accepts
    // the legacy bool spellings plus the mode names the publisher writes.
    if !config.explicit_keys.contains("integration.clipboard") {
        if let Some(v) = labels.get("podbox.integration.clipboard") {
            int.clipboard = match v.as_str() {
                "true" | "full" => ClipboardAccess::Full,
                "write-only" => ClipboardAccess::WriteOnly,
                _ => ClipboardAccess::Off,
            };
        }
    }

    // xdg_open accepts the same label keys, but the definition side is the
    // bool-or-table shape, so only the enabled half is label-driven.
    if !config.explicit_keys.contains("integration.xdg_open") {
        if let Some(v) = labels.get("podbox.integration.xdg_open") {
            int.xdg_open.enabled = v == "true";
        }
    }

    for name in XDG_FIELDS {
        if config
            .explicit_keys
            .contains(&format!("integration.xdg_dirs.{name}"))
        {
            continue;
        }
        let key = format!("podbox.xdg_dirs.{name}");
        if let Some(v) = labels.get(&key)
            && let Some(field) = xdg_field(&mut int.xdg_dirs, name)
            && v == "true"
        {
            *field = XdgDirValue::Simple(true);
        }
    }

    if !config.explicit_keys.contains("integration.gpu") {
        if let Some(gpu_str) = labels.get("podbox.integration.gpu") {
            if config.integration.gpu == GpuMode::Auto {
                config.integration.gpu = match gpu_str.as_str() {
                    "true" => GpuMode::Enabled,
                    "false" => GpuMode::Disabled,
                    "nvidia" => GpuMode::Nvidia,
                    _ => GpuMode::Auto,
                };
            }
        }
    }

    if !config.explicit_keys.contains("container.shell") {
        if let Some(shell) = labels.get("podbox.default_shell") {
            if config.container.shell == "bash" {
                config.container.shell.clone_from(shell);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const BASE: &str = r#"
[image]
base = "fedora:41"
name = "env"
[container]
name = "env"
home = "~/env"
"#;

    fn labels(pairs: &[(&str, &str)]) -> LabelMap {
        let mut map = LabelMap::from([("podbox.schema".into(), "1".into())]);
        for (k, v) in pairs {
            map.insert((*k).into(), (*v).into());
        }
        map
    }

    fn config_with(extra: &str) -> Config {
        Config::parse(&format!("{BASE}\n{extra}")).unwrap()
    }

    #[test]
    fn explicit_false_beats_label_true() {
        let mut cfg = config_with("[integration]\naudio = false\n");
        apply_defaults(&mut cfg, &labels(&[("podbox.integration.audio", "true")]));
        assert!(!cfg.integration.audio);
    }

    #[test]
    fn unset_field_takes_label_true() {
        let mut cfg = config_with("");
        apply_defaults(&mut cfg, &labels(&[("podbox.integration.audio", "true")]));
        assert!(cfg.integration.audio);
    }

    #[test]
    fn explicit_true_beats_label_false() {
        let mut cfg = config_with("[integration]\naudio = true\n");
        apply_defaults(&mut cfg, &labels(&[("podbox.integration.audio", "false")]));
        assert!(cfg.integration.audio);
    }

    #[test]
    fn explicit_xdg_false_beats_label_true() {
        let mut cfg = config_with("[integration.xdg_dirs]\ndownloads = false\n");
        apply_defaults(&mut cfg, &labels(&[("podbox.xdg_dirs.downloads", "true")]));
        assert!(!cfg.integration.xdg_dirs.downloads.is_enabled());
    }

    #[test]
    fn unset_xdg_takes_label_true() {
        let mut cfg = config_with("");
        apply_defaults(&mut cfg, &labels(&[("podbox.xdg_dirs.downloads", "true")]));
        assert!(cfg.integration.xdg_dirs.downloads.is_enabled());
    }

    #[test]
    fn explicit_shell_beats_label() {
        let mut cfg = Config::parse(
            r#"
[image]
base = "fedora:41"
name = "env"
[container]
name = "env"
home = "~/env"
shell = "bash"
"#,
        )
        .unwrap();
        apply_defaults(&mut cfg, &labels(&[("podbox.default_shell", "fish")]));
        assert_eq!(cfg.container.shell, "bash");
    }

    #[test]
    fn podmgr_only_labels_leave_defaults_untouched() {
        let mut cfg = config_with("");
        apply_defaults(
            &mut cfg,
            &labels(&[
                ("podmgr.integration.audio", "true"),
                ("podmgr.integration.clipboard", "full"),
                ("podmgr.integration.xdg_open", "true"),
                ("podmgr.xdg_dirs.downloads", "true"),
                ("podmgr.integration.gpu", "true"),
                ("podmgr.default_shell", "fish"),
            ]),
        );
        assert!(!cfg.integration.audio, "podmgr.* labels must be ignored");
        assert_eq!(cfg.integration.clipboard, ClipboardAccess::Off);
        assert!(!cfg.integration.xdg_open.enabled);
        assert!(!cfg.integration.xdg_dirs.downloads.is_enabled());
        assert_eq!(cfg.integration.gpu, GpuMode::Auto);
        assert_eq!(cfg.container.shell, "bash");
    }
}
