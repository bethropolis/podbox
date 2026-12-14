//! Dispatch-level context carried into command handlers.

use podbox::cli::Cli;

/// Global CLI state a command handler needs beyond its own arguments.
///
/// The dry-run flag plus, once resolution has run, whether the definition
/// is project-origin: created so the dispatch layer has one struct to
/// thread instead of loose parameters, and so a `--dry-run` command can
/// never be plumbed through by accident — handlers take `&Ctx` rather
/// than re-derive this from the raw CLI. `from_cli` starts the origin bit
/// false; dispatch enriches it via [`Ctx::with_project_origin`]. (The
/// full `ConfigOrigin` travels on the resolve result and the config's
/// stamped fields, which is where codegen and the gate read it.)
#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub dry_run: bool,
    /// True when the resolved definition came from a project file.
    pub project_origin: bool,
}

impl Ctx {
    pub(crate) fn from_cli(cli: &Cli) -> Self {
        Self {
            dry_run: cli.global.dry_run,
            project_origin: false,
        }
    }

    /// A copy of this context with the project-origin bit resolution
    /// determined.
    pub(crate) fn with_project_origin(self, project_origin: bool) -> Self {
        Self {
            project_origin,
            ..self
        }
    }
}
