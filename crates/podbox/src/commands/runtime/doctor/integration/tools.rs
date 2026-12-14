//! Host-side tool presence checks (`xdg-user-dir`, clipboard, D-Bus proxy).

use podbox::config::Config;

use super::super::Check;

pub(crate) fn check_xdg_user_dir() -> Vec<Check> {
    match which::which("xdg-user-dir") {
        Ok(_) => vec![Check::new("xdg-user-dir", "pass", "found")],
        Err(_) => vec![Check::new("xdg-user-dir", "warn", "not found")],
    }
}

pub(crate) fn check_toolchain(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    // ── wl-copy / wl-paste / xdg-dbus-proxy ──
    // Clipboard tools are only expected when the matching direction is
    // granted: `wl-copy` serves clipboard-set, `wl-paste` clipboard-read.
    let clipboard = config.integration.clipboard;
    let mut tools: Vec<(&str, &str)> = Vec::new();
    if clipboard.allows_set() {
        tools.push(("wl-copy", "clipboard copy from container"));
    }
    if clipboard.allows_read() {
        tools.push(("wl-paste", "clipboard paste to container"));
    }
    tools.push(("xdg-dbus-proxy", "D-Bus proxy"));
    for &(bin, desc) in &tools {
        match which::which(bin) {
            Ok(_) => out.push(Check::new(bin, "pass", "found")),
            Err(_) => out.push(Check::new(
                bin,
                "warn",
                format!("not found — {desc} will fail"),
            )),
        }
    }
    out
}
