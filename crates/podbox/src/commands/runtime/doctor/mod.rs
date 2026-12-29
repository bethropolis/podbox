//! Doctor diagnostics for `podbox doctor`.
//!
//! Slim dispatcher module; Host checks live in [`host`], Integration checks
//! in [`integration`], Container checks in [`container`], the exposure
//! summary in [`exposure`], and `--fix` actions in [`fix`]. See `super` for
//! the rest of the runtime command surface.

mod container;
mod exposure;
mod fix;
mod host;
mod integration;

pub use fix::try_fix_bare_memory_for_target;

use anyhow::Result;
use owo_colors::{OwoColorize, Stream};
use serde::Serialize;

use crate::cli::OutputFormat;
use crate::config::Config;
use crate::env::HostEnv;

/// One collected check result. Collectors in the submodules return these;
/// [`run_doctor`] assigns the group and tallies pass/fail via `check!`.
#[derive(Debug)]
pub(crate) struct Check {
    name: String,
    status: &'static str,
    message: String,
}

impl Check {
    pub(crate) fn new(
        name: impl Into<String>,
        status: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            status,
            message: message.into(),
        }
    }
}

#[derive(Serialize)]
struct DoctorEntry {
    group: &'static str,
    name: String,
    status: String,
    message: String,
}

/// Report section for a doctor check. Host = machine/system prerequisites,
/// Container = this definition's lifecycle artifacts, Integration = the
/// host↔container bridges (Wayland, D-Bus, clipboard, exports).
fn group_for(check_name: &str) -> &'static str {
    match check_name {
        "podman"
        | "mount propagation"
        | "graph driver"
        | "/etc/subuid"
        | "/etc/subgid"
        | "loginctl linger"
        | "embedded guest binary" => "Host",
        "Quadlet files" | "orphaned snapshot" | "container state" | "memory" | "guest version"
        | "protocol" | "guest user" | "home ownership" | "guest locale" => "Container",
        _ => "Integration",
    }
}

pub fn run_doctor(
    config: &Config,
    env: &HostEnv,
    fix: bool,
    yes: bool,
    output: OutputFormat,
) -> Result<()> {
    let mut entries: Vec<DoctorEntry> = Vec::new();
    let mut passes = 0u32;
    let mut failures = 0u32;

    macro_rules! check {
        ($name:expr, $status:expr, $msg:expr $(,)?) => {{
            entries.push(DoctorEntry {
                group: group_for($name),
                name: $name.to_string(),
                status: $status.to_string(),
                message: $msg.to_string(),
            });
            match $status {
                "pass" => passes += 1,
                "fail" => failures += 1,
                _ => {}
            }
        }};
    }

    macro_rules! collect {
        ($checks:expr) => {{
            for c in $checks {
                check!(c.name.as_str(), c.status, c.message.as_str());
            }
        }};
    }

    collect!(host::check_podman());
    collect!(host::check_mount_propagation());
    collect!(host::check_graph_driver());
    collect!(integration::check_wayland(config, env, fix));
    collect!(integration::check_x11(config, env));
    collect!(integration::check_xdg_user_dir());
    collect!(host::check_sub_ids(env));
    collect!(host::check_embedded_guest());
    collect!(host::check_linger(config, fix, yes));
    collect!(container::check_quadlet(config));
    collect!(container::check_container_state(config));
    collect!(integration::check_host_exec(config));
    collect!(integration::check_hardware(config, env));
    collect!(integration::check_secrets(config));
    collect!(container::check_memory(config, fix, yes));
    collect!(container::check_guest_version(config));
    collect!(container::check_guest_user(config));
    collect!(container::check_home_ownership(config, env));
    collect!(container::check_guest_locale(config));
    collect!(container::check_guest_socket(config));
    collect!(integration::check_toolchain(config));
    collect!(integration::check_terminal(config));
    collect!(integration::check_stale_sockets(config, fix, yes));
    collect!(container::check_orphaned_snapshots());
    collect!(container::check_orphaned_projects());
    collect!(integration::check_dead_exports(fix, yes));
    collect!(integration::check_exported_bins(config, env, fix, yes));
    collect!(integration::check_desktop_entries());

    match output {
        OutputFormat::Json => {
            crate::contract::print_json(serde_json::json!({
                "checks": entries,
                "summary": {
                    "passes": passes,
                    "failures": failures,
                    "total": entries.len(),
                }
            }))?;
        }
        OutputFormat::Ndjson => return Err(crate::contract::bail_ndjson("doctor")),
        OutputFormat::Text => {
            // Header: which container this run is for, with active hint on default run.
            let active = crate::config::read_active_context();
            let is_active = active.as_deref() == Some(config.container.name.as_str());
            if is_active {
                println!(
                    "Doctor — container '{}' (active context)\n",
                    config.container.name
                );
            } else {
                println!("Doctor — container '{}'\n", config.container.name);
            }
            // Grouped sections in stable order; container-specific at the bottom.
            for group in ["Host", "Integration", "Container"] {
                let section: Vec<_> = entries.iter().filter(|e| e.group == group).collect();
                if section.is_empty() {
                    continue;
                }
                println!("{}", group.if_supports_color(Stream::Stdout, |s| s.bold()));
                for entry in &section {
                    let tag = match entry.status.as_str() {
                        "pass" => "PASS"
                            .if_supports_color(Stream::Stdout, |s| s.green())
                            .to_string(),
                        "warn" => "WARN"
                            .if_supports_color(Stream::Stdout, |s| s.yellow())
                            .to_string(),
                        "fail" => "FAIL"
                            .if_supports_color(Stream::Stdout, |s| s.red())
                            .to_string(),
                        _ => entry.status.clone(),
                    };
                    println!("  [{tag}] {}: {}", entry.name, entry.message);
                }
            }
            println!("\n{passes} / {} checks passed", entries.len());
            exposure::print_exposure_summary(config);
        }
    }

    if failures > 0 {
        Err(crate::error::PodboxError::ChecksFailed(failures).into())
    } else {
        Ok(())
    }
}
