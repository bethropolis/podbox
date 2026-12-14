use std::collections::HashSet;
use std::os::unix::net::UnixStream;

pub(super) fn install_interceptors(
    accepted: &HashSet<String>,
    bin_dir: &std::path::Path,
    host_exec_shims: &[String],
) -> std::io::Result<()> {
    let self_path = std::env::current_exe()?;

    // Everything this daemon should expose. Links for anything not in this
    // set are stale and removed below, so revoked capabilities/shims stop
    // resolving.
    let mut desired: HashSet<String> = HashSet::new();
    for (name, cap) in crate::protocol::INTERCEPTORS {
        if accepted.contains(*cap) {
            desired.insert((*name).to_string());
        }
    }
    if accepted.contains(crate::protocol::CAP_HOST_EXEC) {
        for shim in host_exec_shims {
            if shim == "podbox-guest"
                || shim.contains('/')
                || shim.contains("..")
                || shim.contains('\0')
                || shim.is_empty()
            {
                tracing::warn!("skipping invalid host-exec shim name: {shim:?}");
                continue;
            }
            // Guard against overwriting core interceptors.
            let is_core = crate::protocol::INTERCEPTORS
                .iter()
                .any(|(name, _)| *name == shim);
            if is_core {
                continue;
            }
            desired.insert(shim.clone());
        }
    }

    for name in &desired {
        let link = bin_dir.join(name);
        let _ = std::fs::remove_file(&link); // best effort: clear the stale link; the symlink create below surfaces real errors
        std::os::unix::fs::symlink(&self_path, &link)?;
    }
    prune_stale_links(bin_dir, &self_path, &desired);

    for name in &desired {
        if crate::protocol::INTERCEPTORS.iter().any(|(n, _)| n == name) {
            tracing::debug!("installed interceptor: /run/podbox/bin/{name}");
        } else {
            tracing::info!("installed host-exec shim: /run/podbox/bin/{name}");
        }
    }
    Ok(())
}

/// Remove symlinks in `bin_dir` that point at this binary but are no longer
/// in `desired` (a capability or host-exec shim was revoked on reconnect).
fn prune_stale_links(
    bin_dir: &std::path::Path,
    self_path: &std::path::Path,
    desired: &HashSet<String>,
) {
    let Ok(entries) = std::fs::read_dir(bin_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if desired.contains(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        let Ok(target) = std::fs::read_link(&path) else {
            continue;
        };
        if target == self_path {
            let _ = std::fs::remove_file(&path); // best effort: prune our own stale shim; a survivor is retried next start
        }
    }
}

pub(super) fn check_version_drift(
    accepted: &HashSet<String>,
    _host_stream: &mut UnixStream,
    container_name: &str,
    live_host_version: &str,
) {
    let Ok(baked_host_version) = std::env::var("PODBOX_HOST_VERSION") else {
        return;
    };

    // Hosts older than the `host_version` handshake field send an empty
    // value; that is not drift.
    if live_host_version.is_empty() {
        return;
    }

    if baked_host_version == live_host_version {
        return;
    }

    let summary = "podbox: container image is outdated";
    let body = format!(
        "Container '{container_name}' was built with podbox {baked_host_version} but host is now {live_host_version}. Run `podbox build --rebuild`."
    );

    if accepted.contains(crate::protocol::CAP_NOTIFY) {
        let msg = crate::protocol::GuestMessage::Notify {
            summary: summary.to_string(),
            body,
            urgency: "normal".to_string(),
            actions: vec![],
            app_name: "podbox".to_string(),
        };
        let _ = crate::socket::connect_and_send_oneshot(&msg, crate::protocol::CAP_NOTIFY); // best effort: one-shot setup notification; the host socket may not be up yet during setup
    } else {
        tracing::warn!(
            "image is outdated (built with {baked_host_version}, host is now {live_host_version}). Run `podbox build --rebuild`."
        );
    }
}

pub(super) fn write_path_injection(bin_dir: &std::path::Path) -> std::io::Result<()> {
    // Shell-integration scripts first (spec 09/O2), so the profile
    // snippets below never source a missing file. Best-effort like the
    // fish writer: a read-only share dir must not fail daemon setup.
    write_shell_integration();

    let conf_dir = std::path::PathBuf::from("/etc/profile.d");
    std::fs::create_dir_all(&conf_dir)?;
    let conf_path = conf_dir.join("podbox.sh");
    // The integration source is gated on PODBOX_TERMINAL_OSC inside the
    // generated snippet too; checking here keeps shells without the env
    // (every old guest/config) from even opening the file.
    let content = format!(
        "export PATH={}:$PATH\n\
         [ -n \"${{PODBOX_TERMINAL_OSC:-}}\" ] && [ -f /usr/local/share/podbox/shell-integration.sh ] && . /usr/local/share/podbox/shell-integration.sh\n",
        bin_dir.to_string_lossy()
    );
    std::fs::write(conf_path, content)?;

    let fish_dir = std::path::PathBuf::from("/etc/fish/conf.d");
    if fish_dir.is_dir() || std::fs::create_dir_all(&fish_dir).is_ok() {
        let fish_path = fish_dir.join("podbox.fish");
        let fish_content = format!(
            "fish_add_path -m {}\n\
             if test -n \"$PODBOX_TERMINAL_OSC\"; and test -f /usr/local/share/podbox/shell-integration.fish\n\
             \x20   source /usr/local/share/podbox/shell-integration.fish\n\
             end\n",
            bin_dir.to_string_lossy()
        );
        let _ = std::fs::write(fish_path, fish_content); // best effort: shell-integration file; a miss only loses the fish integration
    }

    Ok(())
}

/// Write the OSC shell-integration snippets (spec 09/O2) where the
/// profile.d/conf.d writers look for them. Silent on every failure,
/// like the fish path writer above: missing integration degrades to
/// plain shells, never a failed daemon start.
fn write_shell_integration() {
    let dir = std::path::PathBuf::from("/usr/local/share/podbox");
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(
            // best effort: shell-integration snippet; a miss only loses the integration
            dir.join("shell-integration.sh"),
            super::shell_integration::posix_snippet(),
        );
        let _ = std::fs::write(
            // best effort: shell-integration snippet; a miss only loses the integration
            dir.join("shell-integration.fish"),
            super::shell_integration::fish_snippet(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn prune_stale_links_removes_only_links_to_this_binary() {
        let dir = std::env::temp_dir().join(format!("podbox-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
        std::fs::create_dir_all(&dir).unwrap();
        let self_path = std::path::Path::new("/tmp/podbox-self-target");
        std::os::unix::fs::symlink(self_path, dir.join("stale")).unwrap();
        std::os::unix::fs::symlink("/bin/false", dir.join("other")).unwrap();
        std::os::unix::fs::symlink("/bin/true", dir.join("keep")).unwrap();
        let desired = HashSet::from(["keep".to_string()]);

        prune_stale_links(&dir, self_path, &desired);

        assert!(dir.join("keep").exists(), "desired link was removed");
        assert!(!dir.join("stale").exists(), "stale link survived");
        assert!(dir.join("other").exists(), "unrelated link was removed");
        let _ = std::fs::remove_dir_all(&dir); // best effort: temp-dir teardown (tests and pre-cleanup); a leftover dir is harmless and retried next run
    }
}
