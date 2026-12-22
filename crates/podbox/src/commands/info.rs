use anyhow::Result;

use crate::cli::OutputFormat;

/// Show podbox/podman versions and client-contract capabilities.
///
/// Needs no config and never touches a container: safe as the first probe
/// a client runs. `podman` is best-effort — a missing podman reports null,
/// it never fails the command.
pub fn run_info(output: OutputFormat) -> Result<()> {
    let podman = crate::podman::podman_version()
        .ok()
        .map(|v| format!("{}.{}.{}", v.major, v.minor, v.patch));
    match output {
        OutputFormat::Json => {
            crate::contract::print_json(serde_json::json!({
                "podbox": crate::VERSION,
                "build": crate::BUILD_VERSION,
                "podman": podman,
                "features": crate::contract::CONTRACT_FEATURES,
            }))?;
        }
        OutputFormat::Ndjson => return Err(crate::contract::bail_ndjson("info")),
        OutputFormat::Text => {
            println!("podbox {} (build {})", crate::VERSION, crate::BUILD_VERSION);
            match &podman {
                Some(v) => println!("podman {v}"),
                None => println!("podman not installed"),
            }
            println!("contract schema {}", crate::contract::CONTRACT_SCHEMA);
            println!(
                "features: {}",
                crate::contract::CONTRACT_FEATURES.join(", ")
            );
        }
    }
    Ok(())
}
