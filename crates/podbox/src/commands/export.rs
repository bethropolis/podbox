use anyhow::Result;

use crate::cli::ExportCommand;
use crate::config::Config;

/// Export an app (desktop entry) or binary from the container.
pub fn run_export(
    name: &str,
    config: Option<&Config>,
    export_cmd: &ExportCommand,
    dry_run: bool,
) -> Result<()> {
    // The export helpers write desktop entries and wrappers directly, so
    // there is no plan to print. Refuse rather than act under --dry-run.
    if dry_run && !matches!(export_cmd, ExportCommand::List(_)) {
        anyhow::bail!("--dry-run is not supported for `podbox export` (only `export list`)");
    }
    match export_cmd {
        ExportCommand::App(args) => {
            if args.all {
                let cfg =
                    config.ok_or_else(|| anyhow::anyhow!("Config required for --all export"))?;
                for app in &cfg.integration.export.apps {
                    if let Err(e) = crate::export::export_app(name, app) {
                        eprintln!("Warning: export app '{app}' failed: {e}");
                    }
                }
            } else if let Some(app_name) = &args.name {
                crate::export::export_app(name, app_name)?;
            }
        }
        ExportCommand::Bin(args) => {
            if args.all {
                let cfg =
                    config.ok_or_else(|| anyhow::anyhow!("Config required for --all export"))?;
                for bin in &cfg.integration.export.bins {
                    if let Err(e) = crate::export::export_bin(name, bin) {
                        eprintln!("Warning: export bin '{bin}' failed: {e}");
                    }
                }
            } else if let Some(bin_name) = &args.name {
                crate::export::export_bin(name, bin_name)?;
            }
        }
        ExportCommand::Clean => {
            crate::export::unexport_all(name)?;
        }
        ExportCommand::Remove(args) => match args.target {
            crate::cli::ExportTarget::App => {
                crate::export::unexport_app(name, &args.item)?;
            }
            crate::cli::ExportTarget::Bin => {
                crate::export::unexport_bin(name, &args.item)?;
            }
        },
        ExportCommand::List(args) => {
            let (declared_apps, declared_bins): (&[String], &[String]) = match config {
                Some(cfg) => (&cfg.integration.export.apps, &cfg.integration.export.bins),
                None => (&[], &[]),
            };
            let inv = crate::export::inventory(name, declared_apps, declared_bins);
            match args.output {
                crate::cli::TextJson::Json => {
                    crate::contract::print_json(serde_json::to_value(&inv)?)?;
                }
                crate::cli::TextJson::Text => {
                    crate::export::print_inventory_text(name, &inv);
                }
            }
        }
    }
    Ok(())
}
