//! Container phase: base image/profile choice, name, shell, packages,
//! memory/cpus, and the guided extra-mounts editor.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::config::{Config, MountSpec, expand_tilde};
use crate::profiles;

use super::{confirm_default, input_or_empty, print_list, split_list};
use crate::wizard::prompter::{Prompter, Question};
use crate::wizard::shell::ShellInfo;

pub(crate) enum ProfileChoice<'a> {
    Custom,
    Named(&'a profiles::Profile),
}

pub(crate) fn prompt_profile<'a>(
    prompter: &mut dyn Prompter,
    profiles: &'a [profiles::Profile],
) -> Result<ProfileChoice<'a>> {
    let items: Vec<String> = {
        let mut v = vec!["Custom (from scratch)".to_string()];
        for p in profiles {
            v.push(format!("{}  —  {}", p.label, p.description));
        }
        v
    };
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let selection = prompter.select(&Question::new("Configuration type"), &refs, 0)?;
    if selection == 0 {
        Ok(ProfileChoice::Custom)
    } else {
        Ok(ProfileChoice::Named(&profiles[selection - 1]))
    }
}

pub(crate) fn prompt_custom_image(prompter: &mut dyn Prompter) -> Result<(Config, String)> {
    println!("\n── Image ──\n");
    let is_prebuilt = prompter.confirm(
        &Question::new("Use a prebuilt image? (No = build from distro base)"),
        true,
    )?;

    let (mut cfg, default_name) = if is_prebuilt {
        let ref_str = prompter.input(
            &Question::new("Image reference (e.g. ghcr.io/user/image:tag)"),
            "ghcr.io/bethropolis/podbox:fedora-latest",
        )?;
        let mut c = Config::embedded();
        c.image.image_ref = Some(ref_str.clone());
        c.image.base = ref_str
            .rsplit_once(':')
            .map(|(_, t)| t)
            .unwrap_or("latest")
            .to_string();
        let name = ref_str
            .rsplit_once('/')
            .map(|(_, n)| n.split_once(':').map(|(n, _)| n).unwrap_or(n))
            .unwrap_or("container")
            .to_string();
        (c, name)
    } else {
        let base = prompter.input(&Question::new("Base image (e.g. fedora:44)"), "fedora:44")?;
        let mut c = Config::embedded();
        c.image.base.clone_from(&base);
        c.image.packages.manager = Some(detect_package_manager(&base));
        let name = base
            .split_once(':')
            .map(|(n, _)| n)
            .unwrap_or(&base)
            .split('/')
            .next_back()
            .unwrap_or(&base)
            .to_string();
        (c, name)
    };

    cfg.image.packages.install = prompt_packages(prompter, &["fastfetch".to_string()])?;

    if !is_prebuilt {
        let run_cmds = prompter.input(
            &Question::new("Extra RUN commands (one per line, \\n separated)"),
            "",
        )?;
        cfg.image.run.commands = run_cmds
            .split("\\n")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    Ok((cfg, default_name))
}

pub(crate) fn prompt_packages(
    prompter: &mut dyn Prompter,
    default: &[String],
) -> Result<Vec<String>> {
    let packages = prompter.input(
        &Question::new("Packages to install (space- or comma-separated)"),
        &default.join(" "),
    )?;
    let packages = split_list(&packages);
    print_list("package(s)", &packages);
    Ok(packages)
}

pub(crate) fn detect_package_manager(image: &str) -> crate::config::PackageManager {
    crate::codegen::distros::detect_package_manager(image)
}

/// Ask for a container name, re-asking until it validates (typed answer
/// rules + no config clash), mirroring the old dialoguer validator.
pub(crate) fn prompt_name(prompter: &mut dyn Prompter, default: &str) -> Result<String> {
    loop {
        let name = prompter.input(&Question::new("Container name"), default)?;
        let name = name.trim().to_string();
        if let Err(err) = validate_prompt_name(&name) {
            eprintln!("  {err}");
            continue;
        }
        return Ok(name);
    }
}

pub(crate) fn validate_prompt_name(name: &str) -> std::result::Result<(), String> {
    if name.contains('/') || name.contains('\\') {
        return Err("Name must not contain slashes".to_string());
    }
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Name must be alphanumeric, hyphens, or underscores".to_string());
    }
    if crate::config::validate_container_name("container", name).is_err() {
        return Err("Name must be 1-63 chars, starting alphanumeric".to_string());
    }
    if crate::config::find_config_path(name).is_some() {
        return Err("A config with this name already exists".to_string());
    }
    Ok(())
}

/// Expand `~` in a host path input; offer to create a missing directory.
pub(crate) fn prompt_host_dir(prompter: &mut dyn Prompter, raw: &str) -> Result<PathBuf> {
    let path = expand_tilde(raw.trim());
    if !path.exists()
        && prompter.confirm(
            &Question::new(format!(
                "Directory {} does not exist — create it?",
                path.display()
            )),
            false,
        )?
    {
        std::fs::create_dir_all(&path)?;
        println!("  created {}", path.display());
    }
    Ok(path)
}

pub(crate) fn prompt_home(prompter: &mut dyn Prompter, default: &Path) -> Result<PathBuf> {
    let home = prompter.input(
        &Question::new("Container home directory"),
        &default.display().to_string(),
    )?;
    if home.trim().is_empty() {
        Ok(default.to_path_buf())
    } else {
        prompt_host_dir(prompter, &home)
    }
}

pub(crate) fn prompt_shell(
    prompter: &mut dyn Prompter,
    detected: &ShellInfo,
    current: &str,
) -> Result<ShellInfo> {
    let current = current.trim();
    if detected.detected {
        let same = current == detected.full_path || current == detected.bin_name;
        let ok = prompter.confirm(
            &Question::new(format!("Use detected shell {}?", detected.full_path)),
            same,
        )?;
        if ok {
            return Ok(crate::wizard::shell::shell_info_from_bin(
                &detected.bin_name,
            ));
        }
    }
    let fallback = if current.is_empty() {
        "/usr/bin/bash"
    } else {
        current
    };
    let input = prompter.input(&Question::new("Shell path"), fallback)?;
    let bin = Path::new(&input)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "bash".to_string());
    let mut info = crate::wizard::shell::shell_info_from_bin(&bin);
    info.full_path = input;
    info.detected = false;
    Ok(info)
}

/// Memory limit with inline re-ask: empty means no limit, anything else
/// must satisfy the same rule config validation applies.
pub(crate) fn prompt_memory(
    prompter: &mut dyn Prompter,
    default: Option<&str>,
) -> Result<Option<String>> {
    loop {
        let value = input_or_empty(
            prompter,
            "Memory limit (e.g. 2g, 512m) — leave empty for no limit",
            default.unwrap_or(""),
        )?;
        match &value {
            None => return Ok(None),
            Some(mem) if crate::config::validation::is_valid_memory(mem) => {
                return Ok(value);
            }
            Some(mem) => {
                eprintln!("  '{mem}' is not a valid memory limit (e.g. '2g', '512m'); try again.");
            }
        }
    }
}

/// CPU limit with inline re-ask: a finite number in `(0, 1024]`.
pub(crate) fn prompt_cpus(
    prompter: &mut dyn Prompter,
    default: Option<&str>,
) -> Result<Option<String>> {
    loop {
        let value = input_or_empty(
            prompter,
            "CPU limit (e.g. 2, 1.5) — leave empty for no limit",
            default.unwrap_or(""),
        )?;
        match &value {
            None => return Ok(None),
            Some(cpus)
                if cpus
                    .parse::<f64>()
                    .is_ok_and(|v| v.is_finite() && v > 0.0 && v <= 1024.0) =>
            {
                return Ok(value);
            }
            Some(cpus) => {
                eprintln!("  '{cpus}' is not a valid CPU limit (e.g. '2', '1.5'); try again.");
            }
        }
    }
}

/// Guided mounts editor: loop host path → container path → ro/rw/none,
/// instead of one raw `src:dst:opts` string. Existing mounts are kept;
/// each confirmed addition appends one [`MountSpec`] rendering.
pub(crate) fn prompt_extra_mounts(
    prompter: &mut dyn Prompter,
    current: &[String],
) -> Result<Vec<String>> {
    let mut mounts: Vec<String> = current.to_vec();
    if !mounts.is_empty() {
        println!("  current mounts: {}", mounts.join(", "));
    }
    loop {
        let add = confirm_default(prompter, "Add a mount?", false)?;
        if !add {
            break;
        }
        let host_raw = prompter.input(
            &Question::new("Host path (~/… expands; relative paths are kept as-is)"),
            "",
        )?;
        if host_raw.trim().is_empty() {
            continue;
        }
        let host = prompt_host_dir(prompter, &host_raw)?;
        let container = loop {
            let raw =
                prompter.input(&Question::new("Container path (absolute, e.g. /data)"), "")?;
            let raw = raw.trim().to_string();
            if raw.starts_with('/') {
                break raw;
            }
            eprintln!("  container path must be absolute (start with '/'); try again.");
        };
        let opt_items = ["rw — read-write", "ro — read-only", "none — no options"];
        let opt = prompter.select(
            &Question::with_help(
                "Mount options",
                "! a read-write mount lets the container change host files",
            ),
            &opt_items,
            0,
        )?;
        let opts = match opt {
            0 => vec!["rw".to_string()],
            1 => vec!["ro".to_string()],
            _ => Vec::new(),
        };
        let spec = MountSpec {
            host: host.display().to_string(),
            container,
            opts,
        };
        let rendered = spec.to_string();
        println!("  mount: {rendered}");
        mounts.push(rendered);
    }
    Ok(mounts)
}

/// The Container section prompts (home, memory, cpus, mounts), shared by
/// the straight-line Custom pass and the section menu.
pub(crate) fn prompt_container_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
) -> Result<()> {
    println!("\n── Container ──\n");
    config.container.home = prompt_home(prompter, &config.container.home.clone())?;
    config.container.memory = prompt_memory(prompter, config.container.memory.as_deref())?;
    config.container.cpus = prompt_cpus(prompter, config.container.cpus.as_deref())?;
    config.container.mounts.extra =
        prompt_extra_mounts(prompter, &config.container.mounts.extra.clone())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_package_manager_dnf() {
        assert_eq!(
            detect_package_manager("fedora:44"),
            crate::config::PackageManager::Dnf
        );
        assert_eq!(
            detect_package_manager("centos:stream"),
            crate::config::PackageManager::Dnf
        );
        assert_eq!(
            detect_package_manager("registry.fedoraproject.org/fedora:41"),
            crate::config::PackageManager::Dnf
        );
    }

    #[test]
    fn detect_package_manager_pacman() {
        assert_eq!(
            detect_package_manager("archlinux:latest"),
            crate::config::PackageManager::Pacman
        );
        assert_eq!(
            detect_package_manager("cachyos:latest"),
            crate::config::PackageManager::Pacman
        );
        assert_eq!(
            detect_package_manager("manjaro:latest"),
            crate::config::PackageManager::Pacman
        );
    }

    #[test]
    fn detect_package_manager_apt() {
        assert_eq!(
            detect_package_manager("ubuntu:26.04"),
            crate::config::PackageManager::Apt
        );
        assert_eq!(
            detect_package_manager("debian:bookworm"),
            crate::config::PackageManager::Apt
        );
    }

    #[test]
    fn detect_package_manager_apk() {
        assert_eq!(
            detect_package_manager("alpine:latest"),
            crate::config::PackageManager::Apk
        );
    }

    #[test]
    fn detect_package_manager_fallback() {
        assert_eq!(
            detect_package_manager("unknown:latest"),
            crate::config::PackageManager::Dnf
        );
    }

    #[test]
    fn prompt_name_validates_charset() {
        assert!(validate_prompt_name("good-name_1").is_ok());
        assert!(validate_prompt_name("bad/name").is_err());
        assert!(validate_prompt_name("-leading-dash").is_err());
        assert!(validate_prompt_name("").is_err());
    }
}
