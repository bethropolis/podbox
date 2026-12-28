use anyhow::Result;

use super::super::ctx::Ctx;
use super::super::resolve::{self, ConfigResolveError};
use crate::cli::Cli;
use crate::ui;

/// `--edit` on build, start and enter: open the config in the editor, or only
/// say so under `--dry-run` (an editor session is not a dry-run action).
///
/// Edits the file the command actually runs against: the explicit `--config`
/// path when given, otherwise the already-resolved target (positional name
/// wins over `-C`, then `$PODBOX_CONTAINER` and the active context).
pub(super) fn edit_config_for_command(ctx: &Ctx, cli: &Cli, target: Option<&str>) -> Result<()> {
    let config_path = match &cli.global.config {
        Some(path) => path.clone(),
        None => resolve::resolve_config_path(target).map_err(ConfigResolveError::into_report)?,
    };
    if ctx.dry_run {
        ui::would(&format!("open '{}' in $EDITOR", config_path.display()));
        return Ok(());
    }
    let ed = crate::editor::resolve()?;
    crate::editor::open(&ed, &config_path)
}
