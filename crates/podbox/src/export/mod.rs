//! Host-side export of container binaries and `.desktop` files: bubblewrap/
//! shim export, symlinking, and per-container uninstall.
//!
//! Split by concern: `.desktop` discovery/rewrite lives in [`desktop`], app
//! launchers in [`app`], bin shims in [`bin`], bulk cleanup in [`unexport`],
//! and host inventory in [`inventory`].

use std::path::Path;

use crate::config::Config;

mod app;
mod bin;
mod desktop;
mod inventory;
mod unexport;

pub use app::{desktop_exec_container, export_app, unexport_app};
pub use bin::{export_bin, shim_exec_container, unexport_bin};
pub use inventory::{
    ExportInventory, ExportedApp, ExportedBin, inventory, list_exports, print_inventory_text,
};
pub use unexport::unexport_all;

/// Host executable to embed in exported launchers and shims.
///
/// `current_exe()` under a dev build resolves into `target/debug`, an mbx
/// cache dir, or `/tmp` — all rebuilt or garbage-collected, so a launcher
/// pointing at one rots (mbx gc evicts it silently). Those paths fall back
/// to a PATH lookup; an installed binary uses its own absolute path.
pub(crate) fn stable_exe() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "podbox".to_string());
    const EPHEMERAL: [&str; 4] = ["/target/debug/", "/target/release/", "/.cache/", "/tmp/"];
    if EPHEMERAL.iter().any(|m| exe.contains(m)) {
        "podbox".to_string()
    } else {
        exe
    }
}

/// Export every app and bin declared in `[integration.export]`.
///
/// Warn-and-continue: a missing .desktop file must not fail a start.
/// Call only once the container is running — app discovery shells out to
/// `podman exec`, which cannot see a stopped container. (This used to run at
/// `enable` time, where it always failed on fresh boxes for exactly that
/// reason.)
pub fn ensure_exports(config: &Config, name: &str) {
    for app in &config.integration.export.apps {
        if let Err(e) = export_app(name, app) {
            eprintln!("Warning: auto-export app '{app}' failed: {e}");
        }
    }
    for bin in &config.integration.export.bins {
        if let Err(e) = export_bin(name, bin) {
            eprintln!("Warning: auto-export bin '{bin}' failed: {e}");
        }
    }
}

/// Container named by a `podbox` command line, if the program is ours and
/// it carries `--container`/`-C`.
fn podbox_container_from_argv(line: &str) -> Option<String> {
    let args = shell_words::split(line).ok()?;
    let mut idx = 0;
    // Skip `exec` and leading `KEY=value` assignments.
    while idx < args.len() && (args[idx] == "exec" || args[idx].contains('=')) {
        idx += 1;
    }
    let program = Path::new(args.get(idx)?).file_name()?.to_str()?;
    if program != "podbox" {
        return None;
    }
    let pos = args.iter().position(|a| a == "--container" || a == "-C")?;
    args.get(pos + 1).cloned()
}

/// Read at most `limit` bytes, as UTF-8.
fn read_prefix(path: &Path, limit: usize) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; limit];
    let n = file.read(&mut buf).ok()?;
    String::from_utf8(buf[..n].to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::stable_exe;

    #[test]
    fn stable_exe_falls_back_for_dev_builds() {
        // Test binaries live under target/debug (or an mbx cache dir), both
        // classified ephemeral — so this must resolve to the PATH fallback.
        assert_eq!(stable_exe(), "podbox");
    }
}
