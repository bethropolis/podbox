//! Export and unexport of container binaries as host shim scripts.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use anyhow::Result;

use crate::error::PodboxError;

use super::{podbox_container_from_argv, read_prefix, stable_exe};

/// Validate a binary name before it reaches a host path or an argv.
fn validate_bin_name(bin: &str) -> Result<()> {
    if bin.is_empty()
        || bin == "."
        || bin == ".."
        || bin.starts_with('-')
        || bin.contains('/')
        || bin.contains('\\')
        || bin.contains("..")
        || bin.chars().any(char::is_whitespace)
    {
        return Err(PodboxError::ExportFailed {
            details: format!("invalid bin name: '{bin}'"),
        }
        .into());
    }
    Ok(())
}

/// POSIX single-quote escaping: inside single quotes only `'` needs special
/// handling, and `$`, backticks and backslashes stay inert.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Container referenced by a bin shim script, if it invokes podbox.
pub fn shim_exec_container(content: &str) -> Option<String> {
    content
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .find_map(podbox_container_from_argv)
}

/// Export a container binary as a host shim.
pub fn export_bin(container_name: &str, bin: &str) -> Result<()> {
    validate_bin_name(bin)?;
    let bin_dir = dirs::home_dir()
        .map(|h| h.join(".local/bin"))
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin"));
    std::fs::create_dir_all(&bin_dir)?;

    let exe = stable_exe();
    let shim = format!(
        "#!/bin/sh\nexec {} --container {} exec -- {} \"$@\"\n",
        shell_quote(&exe),
        shell_quote(container_name),
        shell_quote(bin)
    );

    let shim_path = bin_dir.join(bin);
    crate::fsutil::write_atomic(&shim_path, shim.as_bytes())?;
    // Propagate: an un-chmodded shim is not executable, so reporting
    // success would export a broken launcher.
    std::fs::set_permissions(&shim_path, std::fs::Permissions::from_mode(0o755))?;
    // The new shim's first invocation must refresh a stale container PATH
    // rather than trusting an old host stamp.
    crate::commands::runtime::invalidate_path_stamp(container_name);

    println!("Exported bin shim '{}' -> {}", bin, shim_path.display());
    Ok(())
}

/// Remove one exported bin shim from the host.
///
/// Only removes shims that reference this container, never a same-named
/// host binary. Errors when no such shim exists.
pub fn unexport_bin(container_name: &str, bin: &str) -> Result<()> {
    validate_bin_name(bin)?;
    let path = dirs::home_dir()
        .map(|h| h.join(".local/bin"))
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin"))
        .join(bin);
    let owned = read_prefix(&path, 4096)
        .and_then(|content| shim_exec_container(&content))
        .is_some_and(|name| name == container_name);
    if !owned {
        return Err(PodboxError::ExportFailed {
            details: format!("no exported bin '{bin}' for '{container_name}'"),
        }
        .into());
    }
    std::fs::remove_file(&path)?;
    println!("Unexported bin '{bin}' for '{container_name}'.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_keeps_metacharacters_inert() {
        assert_eq!(shell_quote("box"), "'box'");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(shell_quote("$(id)`whoami`\\$x"), "'$(id)`whoami`\\$x'");
    }

    #[test]
    fn export_bin_rejects_path_traversal() {
        for bad in [
            "",
            ".",
            "..",
            "../.bashrc",
            "sub/bin",
            "a..b",
            "/etc/passwd",
            "-weird",
            "a b",
        ] {
            let err = match validate_bin_name(bad) {
                Ok(()) => panic!("'{bad}' must be rejected"),
                Err(err) => err,
            };
            assert!(err.to_string().contains("invalid bin name"));
        }
        assert!(validate_bin_name("firefox").is_ok());
    }

    #[test]
    fn shim_marker_requires_podbox_and_container_flag() {
        assert_eq!(
            shim_exec_container(
                "#!/bin/sh\nexec podbox --container \"box\" exec \"firefox\" \"$@\"\n"
            )
            .as_deref(),
            Some("box")
        );
        assert_eq!(
            shim_exec_container(
                "#!/bin/sh\nexec '/usr/bin/podbox' --container 'box' exec -- 'firefox' \"$@\"\n"
            )
            .as_deref(),
            Some("box")
        );
        assert_eq!(
            shim_exec_container("#!/bin/sh\ngit -C \"$HOME/work\" status\n"),
            None
        );
        assert_eq!(
            shim_exec_container("#!/bin/sh\npodman --container foo ps\n"),
            None
        );
    }
}
