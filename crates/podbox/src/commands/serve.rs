use std::path::PathBuf;

use anyhow::Result;

use crate::config;

/// Run the host-side socket server for a container.
pub fn run_serve(cli_config_path: Option<&PathBuf>, serve_name: &str, dry_run: bool) -> Result<()> {
    if dry_run {
        println!("podbox serve {serve_name}");
        return Ok(());
    }
    let (config_path, explicit) = if let Some(path) = cli_config_path {
        if !path.is_file() {
            return Err(
                crate::error::PodboxError::DefinitionNotFound { path: path.clone() }.into(),
            );
        }
        (path.clone(), true)
    } else {
        let path = config::find_by_runtime_or_stem(serve_name)
            .ok_or_else(|| config::missing_config_error(serve_name))?;
        (path, false)
    };
    let origin = config::project::origin_for_path(&config_path, explicit);
    let mut serve_config = config::project::load_definition(&config_path)?;
    config::project::stamp_origin(&mut serve_config, &config_path, &origin);
    crate::commands::trust::ensure_trusted(&origin, &serve_config, false)?;
    let socket_path = crate::protocol::sysutil::xdg_runtime_dir()
        .join("podbox")
        .join(format!("{serve_name}.sock"));
    crate::socket_host::run(&socket_path, &serve_config, serve_name)?;
    Ok(())
}
