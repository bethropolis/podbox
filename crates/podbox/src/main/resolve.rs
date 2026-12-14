//! The single config-resolution chain.
//!
//! Everything that wants a definition file comes through here in one shape:
//! an explicit `--config` path first, otherwise a container name (positional
//! → `-C` → `$PODBOX_CONTAINER` → active context), otherwise a project
//! `.podbox.toml` enclosing the working directory, otherwise the single
//! on-disk config (with an interactive choice, or a refusal for scripts, when
//! there are several). Failures are typed ([`ConfigResolveError`]) instead of
//! matched from strings, so a caller that can act on a specific failure (the
//! doctor's bare-`memory` offer) matches the variant, and one conversion
//! ([`ConfigResolveError::into_report`]) pins the dispatch contract's exit
//! codes and error-text wording in exactly one place.

use std::path::PathBuf;

use podbox::cli::{Cli, Command};
use podbox::config::project::ConfigOrigin;
use podbox::config::{self, Config};
use podbox::error::PodboxError;
use podbox::ui;

/// Why the chain refused to produce a definition.
#[derive(Debug)]
pub(crate) enum ConfigResolveError {
    /// No definition file for the container a command named.
    ///
    /// Converted to [`PodboxError::ContainerMissing`]: exit code 3 and the
    /// `container_missing` JSON code for clients.
    ContainerMissing(String),

    /// Several definition files could serve the command, and there is no
    /// interactive session to pick one in.
    Ambiguous { names: Vec<String> },

    /// No config exists and there is no fallback definition to load.
    NotFound,

    /// A definition file was found, but loading or validating it failed.
    ///
    /// The wrapped error keeps its typed source ([`PodboxError`] variants),
    /// so exit codes survive the conversion; `hint` marks the named-lookup
    /// path, whose report carries the `--config`/`-C` pointer the old chain
    /// appended. Auto-detected configs report the raw error unchanged. The
    /// `path` is logged at debug by [`Self::into_report`] (the reports
    /// deliberately keep the old wording without it).
    Invalid {
        /// Offending definition file; logged at debug on conversion, never
        /// shown in the report text (wording pinned for existing clients).
        path: PathBuf,
        err: anyhow::Error,
        hint: bool,
    },

    /// An already-final message built while resolving (the first-run wizard
    /// offers and its fallbacks). Printed as-is.
    Report(anyhow::Error),
}

impl ConfigResolveError {
    /// The dispatch contract's final report for this failure.
    ///
    /// `main`/`exit_code_for_error` downcasts the returned chain, so the
    /// typed variants below keep their exit codes and JSON error codes.
    pub(crate) fn into_report(self) -> anyhow::Error {
        match self {
            Self::ContainerMissing(name) => PodboxError::ContainerMissing(name).into(),
            Self::Report(err) => err,
            Self::NotFound => anyhow::anyhow!(
                "No container configs found. Create one with `podbox init --interactive` \
                 or specify a config with `--config <PATH>` / `-C <NAME>`."
            ),
            Self::Ambiguous { names } => anyhow::anyhow!(
                "Multiple container configs found ({}).\n\n\
                 Hint: Pass `-C <NAME>`, set $PODBOX_CONTAINER, or pin one with\n\
                `podbox use <NAME>` for non-interactive use.",
                names.join(", ")
            ),
            Self::Invalid {
                err,
                hint: false,
                path,
            } => {
                tracing::debug!(path = %path.display(), "config resolution: definition failed to load");
                err
            }
            Self::Invalid { err, path, .. } => {
                tracing::debug!(path = %path.display(), "config resolution: definition failed to load");
                anyhow::anyhow!(
                    "{err}\n\nHint: Use `--config <PATH>` to specify a config file, or `-C <NAME>` to use a config from {}",
                    config::config_dir().display()
                )
            }
        }
    }

    /// True when a config failed `container.memory` validation — the only
    /// resolution failure `doctor --fix` can repair in place. Matched on the
    /// typed [`PodboxError::ConfigValidationFailed`] entry list, not on
    /// whole-message text.
    pub(crate) fn is_bare_memory(&self) -> bool {
        match self {
            Self::Invalid { err, .. } => {
                err.downcast_ref::<PodboxError>().is_some_and(|e| {
                    matches!(e, PodboxError::ConfigValidationFailed { details }
                    if details.lines().any(|line| {
                        // Validation joins later entries with an indented
                        // bullet (`"  - "`), which strips off with the
                        // surrounding whitespace.
                        line.trim_start()
                            .trim_start_matches("- ")
                            .starts_with("container.memory:")
                    }))
                })
            }
            _ => false,
        }
    }
}

/// One rung of the resolution chain (spec 13/SM4), logged at debug as
/// the chain walks so "why this config?" is answerable after the fact.
/// Trace-only: no rung's behaviour depends on this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolveStep {
    /// An explicit `--config <PATH>` flag won.
    ExplicitFlag,
    /// An explicit container name (positional/`-C`) was looked up.
    Named,
    /// `$PODBOX_CONTAINER` outranked the project file.
    Env,
    /// The active context (`podbox use`) outranked the project file.
    Active,
    /// A project `.podbox.toml` enclosing the cwd won.
    Project,
    /// Exactly one on-disk config existed.
    Single,
    /// Several configs: the user was prompted (TTY).
    Prompt,
    /// Several configs and no TTY: refused as ambiguous.
    Ambiguous,
    /// Nothing matched: the chain came up empty.
    NotFound,
    /// Empty chain on a TTY: the first-run wizard was offered.
    WizardOffer,
    /// Named lookup matched path-only (F9 `StemOnly`): the definition
    /// did not load/verify, so the load that follows will report it.
    StemOnly,
}

fn trace_resolve(step: ResolveStep, detail: &str) {
    tracing::debug!(step = ?step, detail = detail, "config resolution");
}

/// Resolve the definition file path for `target` (or auto-detect one).
///
/// The path-only stage of the chain: commands that re-read the file
/// themselves (`config set`/`validate`, the editor commands) stop here and
/// never see a merged config, so a broken file still gets its precise
/// report instead of dying in shared resolution.
pub(crate) fn resolve_config_path(
    target: Option<&str>,
) -> std::result::Result<PathBuf, ConfigResolveError> {
    if let Some(name) = target {
        trace_resolve(ResolveStep::Named, name);
        // Config-dir stem first; the project registry (runtime name →
        // recorded `.podbox.toml`) second, so a project box stays
        // addressable by name from anywhere.
        let Some(path) = config::find_config_path(name).or_else(|| {
            // F9: prefer the classifying lookup so a stem-only match
            // (broken definition still owning its name) is visible in
            // the trace instead of indistinguishable from an exact one.
            config::find_by_runtime_match(name).map(|m| {
                if !m.is_exact() {
                    trace_resolve(ResolveStep::StemOnly, &m.path().display().to_string());
                }
                m.path().clone()
            })
        }) else {
            // Human detail stays on stderr; the typed error carries exit 3
            // and the `container_missing` code for JSON-mode clients.
            ui::hint(&[&format!(
                "no config for '{name}' at '{}' — use `--config <PATH>` or `-C <NAME>` from {}",
                config::profiles_dir()
                    .join(format!("{name}.toml"))
                    .display(),
                config::config_dir().display(),
            )]);
            return Err(ConfigResolveError::ContainerMissing(name.to_string()));
        };
        return Ok(path);
    }

    // No explicit target. The main dispatch folds positional → `-C` →
    // `$PODBOX_CONTAINER` → active context into `target`, so in that flow
    // reaching here means none of them named a box. Direct callers pass only
    // a subset of those rungs, so mirror the env/context detection before
    // consulting the project file: a set `$PODBOX_CONTAINER` or an active
    // context outranks it, exactly as in the main chain.
    // Short-circuit preserved: `read_active_context` is not called when
    // the env var already settles it (reading it can clean up a stale
    // `.active` file, which untargeted runs should not do needlessly).
    let env_present = std::env::var_os("PODBOX_CONTAINER").is_some();
    let has_context = env_present || config::read_active_context().is_some();
    if env_present {
        trace_resolve(ResolveStep::Env, "PODBOX_CONTAINER");
    } else if has_context {
        trace_resolve(ResolveStep::Active, "active context");
    }
    let project = if has_context {
        None
    } else {
        std::env::current_dir()
            .ok()
            .and_then(|cwd| config::ProjectLocator::find(&cwd))
            .map(|found| found.path)
    };
    match choose_auto(has_context, project, &config::list_configs()) {
        AutoChoice::Project(path) => {
            trace_resolve(ResolveStep::Project, &path.display().to_string());
            ui::step(&format!("using {} (.podbox.toml)", path.display()));
            Ok(path)
        }
        // Nothing on disk and no project file: `find_definition`'s choices
        // are exactly the project file and these configs, both considered.
        AutoChoice::Empty => {
            trace_resolve(ResolveStep::NotFound, "no configs and no project file");
            Err(ConfigResolveError::NotFound)
        }
        AutoChoice::Only(path) => {
            trace_resolve(ResolveStep::Single, &path.display().to_string());
            Ok(path)
        }
        AutoChoice::Many(many) => {
            if podbox::codegen::distros::is_tty() {
                trace_resolve(ResolveStep::Prompt, &format!("{} configs", many.len()));
                let selection = config::select_config_interactive(&many, "Select container")
                    .map_err(ConfigResolveError::Report)?;
                Ok(selection)
            } else {
                trace_resolve(
                    ResolveStep::Ambiguous,
                    &format!("{} configs, no tty", many.len()),
                );
                let names: Vec<String> = many
                    .iter()
                    .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                    .collect();
                Err(ConfigResolveError::Ambiguous { names })
            }
        }
    }
}

/// What an untargeted lookup settles on, decided purely from presence flags
/// so the precedence (project file before the single on-disk config, both
/// after an env/active context) is testable without touching the
/// environment or the config directory.
#[derive(Debug, PartialEq, Eq)]
enum AutoChoice {
    /// A `.podbox.toml` enclosing the working directory won.
    Project(PathBuf),
    /// Exactly one on-disk config exists.
    Only(PathBuf),
    /// No project file and no on-disk configs.
    Empty,
    /// Several on-disk configs and no project file: prompt or refuse.
    Many(Vec<PathBuf>),
}

fn choose_auto(has_context: bool, project: Option<PathBuf>, configs: &[PathBuf]) -> AutoChoice {
    if !has_context && let Some(path) = project {
        return AutoChoice::Project(path);
    }
    match configs {
        [] => AutoChoice::Empty,
        [only] => AutoChoice::Only(only.clone()),
        many => AutoChoice::Many(many.to_vec()),
    }
}

/// Classify a resolved definition file's origin.
///
/// A `.podbox.toml` found outside the config directory is a project file
/// (gated, same-path mount by default); everything under the config
/// directory is a profile; an explicit `--config` anywhere else is
/// explicit (trusted, no default mount). The comparison canonicalizes
/// both sides when possible so a symlinked config dir still classifies
/// as `Profile`.
fn origin_for_path(path: &std::path::Path, explicit: bool) -> ConfigOrigin {
    let config_dir = config::config_dir();
    let under_config = {
        let path_canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let dir_canon = std::fs::canonicalize(&config_dir).unwrap_or_else(|_| config_dir.clone());
        path_canon.starts_with(&dir_canon) || path.starts_with(&config_dir)
    };
    let is_project_file = path.file_name().is_some_and(|name| name == ".podbox.toml");
    if under_config {
        return ConfigOrigin::Profile(path.to_path_buf());
    }
    if is_project_file && !explicit {
        let root = path.parent().map_or_else(
            || std::path::PathBuf::from("."),
            std::path::Path::to_path_buf,
        );
        return ConfigOrigin::Project {
            path: path.to_path_buf(),
            root,
        };
    }
    if explicit {
        ConfigOrigin::Explicit(path.to_path_buf())
    } else {
        // A registry-recorded file that is not literally named
        // `.podbox.toml` still came from a project: its parent queued it.
        // Treat non-config-dir files as project files so the gate applies.
        let root = path.parent().map_or_else(
            || std::path::PathBuf::from("."),
            std::path::Path::to_path_buf,
        );
        ConfigOrigin::Project {
            path: path.to_path_buf(),
            root,
        }
    }
}

/// Stamp the host-resolved origin facts onto the config (the skip-
/// serialized fields codegen reads) and enforce the same-path deny-list
/// for strict loads.
fn stamp_origin(
    config: &mut Config,
    path: &std::path::Path,
    origin: &ConfigOrigin,
    strict: bool,
) -> std::result::Result<(), ConfigResolveError> {
    if let ConfigOrigin::Project { root, .. } = origin {
        config.project_origin = true;
        config.project_root = Some(root.clone());
    } else if path.file_name().is_some_and(|name| name == ".podbox.toml") {
        // `--config <repo>/.podbox.toml`: trusted by definition, but an
        // explicit same-path mount still needs its root.
        if let Some(root) = path.parent() {
            config.project_root = Some(root.to_path_buf());
        }
    }
    if strict
        && config.project.effective_mount(config.project_origin)
            == podbox::config::types::project::ProjectMount::SamePath
        && let Some(root) = &config.project_root
    {
        config::project::check_same_path_allowed(root).map_err(|err| {
            ConfigResolveError::Invalid {
                path: path.to_path_buf(),
                err,
                hint: false,
            }
        })?;
    }
    Ok(())
}

/// Load strict or lenient, project-aware: project files go through
/// [`config::project::load_project_file`] (local override merged, derived
/// name injected); lenient cleanup loads stay on the plain loader so a
/// validation-rejected legacy file can still be deleted.
fn load_resolved(
    path: &std::path::Path,
    origin: &ConfigOrigin,
    lenient: bool,
    hint: bool,
) -> std::result::Result<Config, ConfigResolveError> {
    let result = if lenient {
        Config::load_lenient(path)
    } else if origin.is_project() {
        config::project::load_project_file(path)
    } else {
        Config::load(path)
    };
    let mut config = result.map_err(|err| ConfigResolveError::Invalid {
        path: path.to_path_buf(),
        err,
        hint,
    })?;
    stamp_origin(&mut config, path, origin, !lenient)?;
    Ok(config)
}

/// Resolve and load the definition for a command.
///
/// Returns the merged config together with its runtime name (the name podman
/// and systemd know; a config file name may differ). A named target carries
/// the `--config`/`-C` hint on load failures; auto-detected ones keep the
/// raw typed error.
pub(crate) fn resolve_config(
    cli: &Cli,
    target_name: Option<String>,
) -> std::result::Result<(Config, String), ConfigResolveError> {
    let (config, name, _) = resolve_config_with_origin(cli, target_name)?;
    Ok((config, name))
}

/// [`resolve_config`] plus the definition's [`ConfigOrigin`] — the gate
/// in dispatch needs the origin, and codegen reads the stamped fields.
pub(crate) fn resolve_config_with_origin(
    cli: &Cli,
    target_name: Option<String>,
) -> std::result::Result<(Config, String, ConfigOrigin), ConfigResolveError> {
    let (path, origin, hint) = resolve_origin_path(cli, target_name)?;
    let mut config = load_resolved(&path, &origin, false, hint)?;
    let name = config.container.name.clone();
    apply_image_labels(&cli.command, &mut config);
    Ok((config, name, origin))
}

/// The `(path, origin, hint)` triple shared by the strict and lenient
/// loaders: explicit `--config` first (a missing path is an error, never
/// the embedded default — `--config typo.toml rm --force` must not act on
/// some other box), otherwise the lookup chain.
fn resolve_origin_path(
    cli: &Cli,
    target_name: Option<String>,
) -> std::result::Result<(std::path::PathBuf, ConfigOrigin, bool), ConfigResolveError> {
    match &cli.global.config {
        Some(path) => {
            trace_resolve(ResolveStep::ExplicitFlag, &path.display().to_string());
            if !path.is_file() {
                return Err(ConfigResolveError::Invalid {
                    path: path.clone(),
                    err: PodboxError::ConfigFileMissing { path: path.clone() }.into(),
                    hint: false,
                });
            }
            Ok((path.clone(), origin_for_path(path, true), false))
        }
        None => {
            let hinted = target_name.is_some();
            let path = lookup_path_with_wizard(cli, target_name)?;
            let origin = origin_for_path(&path, false);
            Ok((path, origin, hinted))
        }
    }
}

/// [`resolve_config`] for cleanup commands (`remove` the container): resolve
/// the file the same way, but load it leniently so a definition the
/// validator rejects — a legacy file the D-Bus rule now flags, say — can
/// still be deleted. Structural failures refuse exactly as before.
pub(crate) fn resolve_config_lenient(
    cli: &Cli,
    target_name: Option<String>,
) -> std::result::Result<(Config, String), ConfigResolveError> {
    let (path, origin, hint) = resolve_origin_path(cli, target_name)?;
    let config = load_resolved(&path, &origin, true, hint)?;
    let name = config.container.name.clone();
    Ok((config, name))
}

/// Resolve the file a name chain points to, walking a fresh user through
/// the first-run wizard when nothing exists yet. Both the strict and the
/// lenient loaders share this.
fn lookup_path_with_wizard(
    cli: &Cli,
    target_name: Option<String>,
) -> std::result::Result<PathBuf, ConfigResolveError> {
    let mut retried_after_wizard = false;
    loop {
        match resolve_config_path(target_name.as_deref()) {
            Ok(path) => return Ok(path),
            Err(err @ ConfigResolveError::NotFound) if !retried_after_wizard => {
                // No configs at all — welcome the user and offer the wizard
                // (TTY only; scripts get the typed refusal instead of a
                // prompt they could never answer).
                if !podbox::codegen::distros::is_tty() {
                    return Err(ConfigResolveError::Report(anyhow::anyhow!(
                        "No container configs found.\n\n\
                         Hint: Run `podbox init -i` to create one interactively, or\n\
                        `podbox create <profile>` for a one-shot setup, or\n\
                        point at a file with `--config <PATH>`."
                    )));
                }
                trace_resolve(ResolveStep::WizardOffer, "empty chain, tty");
                eprintln!(
                    "Welcome to podbox! It looks like you don't have any containers set up yet."
                );
                let launch =
                    dialoguer::Confirm::with_theme(&dialoguer::theme::ColorfulTheme::default())
                        .with_prompt("Would you like to run the interactive setup wizard?")
                        .default(true)
                        .interact()
                        .unwrap_or(false);
                if !launch {
                    // The chain's own refusal wording covers the declined
                    // wizard; nothing special left to add here.
                    return Err(err);
                }
                crate::commands::create::run_init(
                    cli.global.dry_run,
                    None,
                    None,
                    true,
                    None,
                    false,
                    false,
                    false,
                )
                .map_err(ConfigResolveError::Report)?;
                // Continue with the config the wizard wrote, not the embedded
                // default. The retry sees a non-empty list, so it cannot loop.
                if config::list_configs().is_empty() {
                    return Err(ConfigResolveError::Report(anyhow::anyhow!(
                        "Setup finished without creating a config. Run `podbox init` to create one."
                    )));
                }
                retried_after_wizard = true;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Commands that need image label defaults applied to the config.
///
/// These generate Quadlet files or build the image — the rest can skip
/// the ~100ms `podman inspect` fork.
fn needs_image_labels(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::Build(_) | Command::Enable(_) | Command::Update(_)
    )
}

/// Apply the built image's stored defaults (packages, settings the image
/// was built with) onto the command's view of the config.
fn apply_image_labels(cmd: &Command, config: &mut Config) {
    if !needs_image_labels(cmd) {
        return;
    }
    let local_tag = config.local_image_tag();
    if let Ok(true) = podbox::podman::image_exists(&local_tag)
        && let Ok(labels) = podbox::labels::fetch(&local_tag)
    {
        podbox::labels::apply_defaults(config, &labels);
    }
}

#[cfg(test)]
mod tests {
    use super::ConfigResolveError;
    use podbox::error::PodboxError;

    fn invalid_validation(details: &str) -> ConfigResolveError {
        invalid_validation_hint(details, true)
    }

    /// `hint` mirrors the named-lookup path: `true` wraps the report with the
    /// `--config`/`-C` pointer, `false` is the auto-detected case.
    fn invalid_validation_hint(details: &str, hint: bool) -> ConfigResolveError {
        ConfigResolveError::Invalid {
            path: std::path::PathBuf::from("dev.toml"),
            err: PodboxError::ConfigValidationFailed {
                details: details.to_string(),
            }
            .into(),
            hint,
        }
    }

    #[test]
    fn bare_memory_recognizes_the_typed_validation_variant() {
        let err = invalid_validation("container.memory: '2' is not a valid memory limit");
        assert!(err.is_bare_memory());
    }

    #[test]
    fn bare_memory_recognizes_memory_among_several_failures() {
        // Validation joins later entries with an indented bullet.
        let err = invalid_validation(
            "container.cpus: 'x' is not a valid CPU count\n  \
             - container.memory: '2' is not a valid memory limit",
        );
        assert!(err.is_bare_memory());
    }

    #[test]
    fn other_validation_failures_are_not_the_memory_offer() {
        let err = invalid_validation("container.cpus: 'x' is not a valid CPU count (e.g. '2.0')");
        assert!(!err.is_bare_memory());
    }

    #[test]
    fn the_mention_of_the_key_in_unrelated_text_does_not_count() {
        // The old string match on the flattened message would hit this; the
        // per-validation-entry check must not.
        let err = invalid_validation(
            "container.mounts.extra[0]: '~/container.memory:notes' missing ':' separator",
        );
        assert!(!err.is_bare_memory());
    }

    #[test]
    fn missing_container_keeps_typedness_through_the_conversion() {
        let report = ConfigResolveError::ContainerMissing("dev".into()).into_report();
        let typed = report
            .downcast_ref::<PodboxError>()
            .expect("container-missing must stay a PodboxError");
        assert_eq!(typed.code(), "container_missing");
    }

    #[test]
    fn invalid_auto_reports_stay_raw_so_exit_codes_survive() {
        let report = invalid_validation_hint("some other invalid key: value", false).into_report();
        assert!(
            report
                .downcast_ref::<PodboxError>()
                .is_some_and(|e| matches!(e, PodboxError::ConfigValidationFailed { .. })),
            "auto-detected configs keep their typed error"
        );
    }

    #[test]
    fn project_beats_single_profile_when_untargeted() {
        use super::{AutoChoice, choose_auto};
        let project = std::path::PathBuf::from("/work/app/.podbox.toml");
        let only = std::path::PathBuf::from("/home/u/.config/podbox/profiles/dev.toml");
        assert_eq!(
            choose_auto(false, Some(project.clone()), std::slice::from_ref(&only)),
            AutoChoice::Project(project),
            "a project file outranks the single on-disk config"
        );
    }

    #[test]
    fn explicit_or_context_beats_project() {
        use super::{AutoChoice, choose_auto};
        // `resolve_config_path` never calls `choose_auto` with a named
        // target (that arm returns earlier), and with a context the project
        // path is not even consulted — it also loses here if passed in.
        let project = std::path::PathBuf::from("/work/app/.podbox.toml");
        let only = std::path::PathBuf::from("/home/u/.config/podbox/profiles/dev.toml");
        assert_eq!(
            choose_auto(true, Some(project.clone()), std::slice::from_ref(&only)),
            AutoChoice::Only(only),
            "an active context keeps its config over the project file"
        );
        assert_eq!(
            choose_auto(true, Some(project), &[]),
            AutoChoice::Empty,
            "a context with no configs left never falls back to the project file"
        );
    }

    #[test]
    fn untargeted_without_project_keeps_the_old_single_prompt_refusal_ladder() {
        use super::{AutoChoice, choose_auto};
        let only = std::path::PathBuf::from("/home/u/.config/podbox/profiles/dev.toml");
        let other = std::path::PathBuf::from("/home/u/.config/podbox/profiles/ops.toml");
        assert_eq!(
            choose_auto(false, None, std::slice::from_ref(&only)),
            AutoChoice::Only(only.clone())
        );
        assert_eq!(choose_auto(false, None, &[]), AutoChoice::Empty);
        assert_eq!(
            choose_auto(false, None, &[only, other.clone()]),
            AutoChoice::Many(vec![
                std::path::PathBuf::from("/home/u/.config/podbox/profiles/dev.toml"),
                other
            ])
        );
    }

    #[test]
    fn invalid_named_reports_carry_the_config_hint() {
        let report = invalid_validation("container.memory: '2' is not a valid memory limit")
            .into_report()
            .to_string();
        assert!(
            report.contains("Hint: Use `--config <PATH>`"),
            "named lookups keep the pointer: {report}"
        );
    }
}
