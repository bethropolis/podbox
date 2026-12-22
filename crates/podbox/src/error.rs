use std::io;
use std::path::PathBuf;

#[derive(thiserror::Error, Debug)]
pub enum PodboxError {
    #[error("container '{0}' not found -- run `podbox build` and `podbox enable` first")]
    ContainerMissing(String),

    /// An explicit `--config <PATH>` that does not exist. Never falls back to
    /// the embedded default: a typo must not act on some other box.
    #[error("config file not found: {}", path.display())]
    ConfigFileMissing { path: PathBuf },

    #[error("definition file not found at {path}")]
    DefinitionNotFound { path: PathBuf },

    #[error("failed to read definition file: {0}")]
    DefinitionReadFailed(#[from] io::Error),

    #[error("failed to parse definition file: {0}")]
    DefinitionParseFailed(#[from] toml::de::Error),

    #[error("podman not found in PATH")]
    PodmanNotFound,

    #[error("home directory '{path}' could not be created: {source}")]
    HomeCreateFailed { path: PathBuf, source: io::Error },

    #[error("podman inspect failed for '{name}': {stderr}")]
    PodmanInspectFailed { name: String, stderr: String },

    #[error("build failed: {0}")]
    BuildFailed(String),

    #[error("export failed: {details}")]
    ExportFailed { details: String },

    #[error("xdg-user-dir not found in PATH -- install xdg-user-dirs")]
    XdgUserDirNotFound,

    #[error("failed to pull image '{image}'")]
    PullFailed { image: String },

    #[error("failed to tag image as '{image}'")]
    TagFailed { image: String },

    #[error("protocol version mismatch: host speaks v{expected}, guest speaks v{got}")]
    ProtocolMismatch { expected: u32, got: u32 },

    /// A project `.podbox.toml` whose risk surface is not in the trust
    /// store refused a command that would act on it (build/create/start/
    /// enter/exec/run/enable/install/export/up). Read-only commands and
    /// `--dry-run` never produce this error.
    #[error(
        "project definition '{}' is not trusted -- run `podbox trust {}` to review and approve its risk surface",
        path.display(),
        path.display()
    )]
    ProjectUntrusted { path: PathBuf },

    /// A name (container, image, profile, tag) that would be unsafe as a file
    /// name, unit name or podman argument.
    #[error(
        "invalid {kind} name '{name}': use 1-63 letters, digits, '.', '_' or '-', starting with a letter or digit"
    )]
    InvalidName { kind: &'static str, name: String },

    /// A child process exited non-zero. Its own diagnostics were already shown
    /// (stdio is inherited), so `main` exits with this code without adding a line.
    #[error("command exited with status {0}")]
    ChildExit(i32),

    /// The user declined a confirmation prompt.
    #[error("cancelled")]
    Cancelled,

    /// A destructive command needs confirmation but stdin is not a TTY and
    /// `--yes`/`--force` was not given.
    #[error("confirmation required: re-run with --yes (or --force)")]
    ConfirmationRequired,

    #[error("config validation failed:\n{details}")]
    ConfigValidationFailed { details: String },

    #[error("provision steps pending or stale")]
    StepsPending,

    #[error("{0} check(s) failed")]
    ChecksFailed(u32),

    #[error("configuration invalid: {0} error(s)")]
    ConfigInvalid(usize),

    #[error(
        "this build of podbox has no embedded guest binary and can only manage prebuilt images -- use a release binary or a source build with the podbox-guest workspace present to build custom images"
    )]
    GuestBinaryUnavailable,

    /// Publish: no manifest found.
    #[error("no images.toml, envs/*.toml or podbox.toml found in '{dir}'")]
    ManifestMissing { dir: String },

    /// Publish: manifest parse/validation error.
    #[error("manifest invalid: {details}")]
    ManifestInvalid { details: String },

    /// Publish: definition loading error.
    #[error("publish definition load failed for '{key}': {details}")]
    PublishDefinitionLoad { key: String, details: String },

    /// Publish: image key not found in manifest.
    #[error("image '{key}' not found in manifest")]
    ImageMissing { key: String },

    /// Publish: tags expand to nothing for this context.
    #[error("image '{key}' expands to no tags in this context ({context})")]
    NoTags { key: String, context: String },

    /// Publish: prebuilt definition with nothing to layer.
    #[error("image '{key}' is not buildable: prebuilt image with no packages or run commands")]
    NotBuildable { key: String },

    /// Publish: engine not available.
    #[error("publish engine '{engine}' not available")]
    EngineUnavailable { engine: String },

    /// Publish: base image digest could not be resolved (the image is not in
    /// the registry and not available locally either).
    #[error("cannot resolve base image digest for '{image}'")]
    BaseUnresolved { image: String },

    /// Publish: the registry probe ran but failed for a reason other than a
    /// missing image (bad reference, auth, registry error, unparseable reply).
    #[error("registry probe failed for '{reference}': {details}")]
    RegistryProbeFailed { reference: String, details: String },

    /// Publish: neither `skopeo` nor `podman` is installed to probe with.
    #[error("registry probe unavailable: install skopeo (or podman) to resolve base image digests")]
    RegistryProbeUnavailable,

    /// Publish: build failed.
    #[error("publish build failed for '{key}': {details}")]
    PublishBuildFailed { key: String, details: String },

    /// Publish: the generated build file's name is unusable.
    #[error("invalid Containerfile name '{name}': {reason}")]
    ContainerfileNameInvalid { name: String, reason: String },

    /// Publish: at least one image failed. The per-image report was already
    /// printed, so `main` must not append a second JSON document.
    #[error("publish failed: {failed} image(s) failed")]
    PublishFailed { failed: usize },

    /// A CLI option carried a value outside its allowed set.
    #[error("invalid {option} value '{value}': expected {expected}")]
    InvalidOptionValue {
        option: &'static str,
        value: String,
        expected: &'static str,
    },

    /// Publish: registry rejected credentials.
    #[error("registry authentication failed for '{registry}'")]
    AuthFailed { registry: String },

    /// Publish: push failed for another reason.
    #[error("publish push failed for '{key}': {details}")]
    PublishPushFailed { key: String, details: String },

    /// Publish: missing context field.
    #[error(
        "publish context missing field '{0}' — pass --{0} to set it, or use --ci github to fill from GITHUB_* variables"
    )]
    MissingContextField(&'static str),

    /// Publish: missing environment variable.
    #[error("publish context missing environment variable '{0}'")]
    MissingEnv(&'static str),

    /// Publish: invalid environment variable.
    #[error("publish context invalid environment variable '{0}': {1}")]
    InvalidEnv(&'static str, &'static str),
}

impl PodboxError {
    /// Stable lowercase identifier for the client contract
    /// (`docs/clients.md`). Messages are for people; codes are for parsers.
    /// Only extended, never renamed.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ContainerMissing(_) => "container_missing",
            Self::ProjectUntrusted { .. } => "project_untrusted",
            Self::ConfigFileMissing { .. } => "config_missing",
            Self::DefinitionNotFound { .. } => "definition_missing",
            Self::DefinitionReadFailed(_) => "definition_unreadable",
            Self::DefinitionParseFailed(_) | Self::ConfigValidationFailed { .. } => {
                "definition_invalid"
            }
            Self::PodmanNotFound => "podman_missing",
            Self::HomeCreateFailed { .. } => "home_create_failed",
            Self::PodmanInspectFailed { .. } => "inspect_failed",
            Self::BuildFailed(_) => "build_failed",
            Self::ExportFailed { .. } => "export_failed",
            Self::XdgUserDirNotFound => "xdg_user_dir_missing",
            Self::PullFailed { .. } => "image_pull_failed",
            Self::TagFailed { .. } => "image_tag_failed",
            Self::StepsPending => "steps_pending",
            Self::ChecksFailed(_) => "checks_failed",
            Self::ConfigInvalid(_) => "config_invalid",
            Self::ProtocolMismatch { .. } => "protocol_mismatch",
            Self::ChildExit(_) => "child_exit",
            Self::Cancelled => "cancelled",
            Self::ConfirmationRequired => "confirmation_required",
            Self::InvalidName { .. } => "invalid_name",
            Self::GuestBinaryUnavailable => "guest_binary_unavailable",
            Self::ManifestMissing { .. } => "manifest_missing",
            Self::ManifestInvalid { .. } => "manifest_invalid",
            Self::PublishDefinitionLoad { .. } => "publish_definition_load",
            Self::ImageMissing { .. } => "image_missing",
            Self::NoTags { .. } => "no_tags",
            Self::NotBuildable { .. } => "not_buildable",
            Self::EngineUnavailable { .. } => "engine_unavailable",
            Self::BaseUnresolved { .. } => "base_unresolved",
            Self::RegistryProbeFailed { .. } => "registry_probe_failed",
            Self::RegistryProbeUnavailable => "registry_probe_unavailable",
            Self::PublishBuildFailed { .. } => "build_failed",
            Self::ContainerfileNameInvalid { .. } => "containerfile_name_invalid",
            Self::PublishFailed { .. } => "publish_failed",
            Self::InvalidOptionValue { .. } => "invalid_option_value",
            Self::AuthFailed { .. } => "auth_failed",
            Self::PublishPushFailed { .. } => "push_failed",
            Self::MissingContextField { .. } => "publish_context_missing",
            Self::MissingEnv { .. } => "publish_env_missing",
            Self::InvalidEnv { .. } => "publish_env_invalid",
        }
    }

    /// Process exit status for this error's client-contract class
    /// (`docs/cli.md` exit-code table, `docs/clients.md` "Errors and exit
    /// codes"). Exhaustive on purpose: a new variant must choose a class
    /// here rather than inherit a catch-all.
    ///
    /// `ChildExit` is the one dynamic arm — the child's own status clamped
    /// to `u8`, falling back to 1; `EngineUnavailable` exits 5 only for
    /// `podman`, matching "podman not installed", and 1 for any other
    /// publish engine.
    pub fn exit_code(&self) -> u8 {
        match self {
            // 2: definition file missing/unreadable/invalid, plus the
            // publish definition errors that mean the same thing.
            Self::DefinitionNotFound { .. }
            | Self::ConfigFileMissing { .. }
            | Self::ProjectUntrusted { .. }
            | Self::DefinitionReadFailed(_)
            | Self::DefinitionParseFailed(_)
            | Self::ManifestMissing { .. }
            | Self::ManifestInvalid { .. }
            | Self::PublishDefinitionLoad { .. }
            | Self::ContainerfileNameInvalid { .. }
            | Self::InvalidOptionValue { .. } => 2,
            Self::ContainerMissing(_) | Self::ImageMissing { .. } => 3,
            Self::BuildFailed(_) | Self::PodmanInspectFailed { .. } => 4,
            Self::PodmanNotFound | Self::RegistryProbeUnavailable => 5,
            // 64 is EX_USAGE: a name that cannot be used. Not 2, which is
            // the definition-file code above.
            Self::InvalidName { .. } => 64,
            Self::ChildExit(code) => u8::try_from(*code).unwrap_or(1),
            Self::PullFailed { .. }
            | Self::TagFailed { .. }
            | Self::BaseUnresolved { .. }
            | Self::RegistryProbeFailed { .. }
            | Self::AuthFailed { .. }
            | Self::PublishPushFailed { .. } => 6,
            Self::EngineUnavailable { engine, .. } => {
                if engine == "podman" {
                    5
                } else {
                    1
                }
            }
            // 1: everything else — operational refusals, checks, build/push
            // failures that already printed their own report, context errors.
            Self::HomeCreateFailed { .. }
            | Self::ExportFailed { .. }
            | Self::XdgUserDirNotFound
            | Self::ProtocolMismatch { .. }
            | Self::Cancelled
            | Self::ConfirmationRequired
            | Self::ConfigValidationFailed { .. }
            | Self::StepsPending
            | Self::ChecksFailed(_)
            | Self::ConfigInvalid(_)
            | Self::GuestBinaryUnavailable
            | Self::NoTags { .. }
            | Self::NotBuildable { .. }
            | Self::PublishBuildFailed { .. }
            | Self::PublishFailed { .. }
            | Self::MissingContextField(_)
            | Self::MissingEnv(_)
            | Self::InvalidEnv(..) => 1,
        }
    }

    /// Presentable form of this error: stable `code`, one-line `summary`,
    /// an optional actionable `hint`, and the subsystem it came from.
    /// `detail` stays `None` here; raw stderr / the anyhow chain is attached
    /// at render time (`Problem::from_anyhow`) or at the wrap site that
    /// captured it (e.g. `systemd::start_unit_friendly`).
    pub fn problem(&self) -> Problem {
        let (source, hint) = match self {
            Self::ProjectUntrusted { .. } => (
                Source::Config,
                Some(
                    "run `podbox trust` in the project directory to review and approve its risk surface"
                        .into(),
                ),
            ),
            Self::PodmanNotFound => (
                Source::Podman,
                Some("install podman with your package manager, then re-run".into()),
            ),
            Self::ContainerMissing(_)
            | Self::ConfigFileMissing { .. }
            | Self::DefinitionNotFound { .. }
            | Self::DefinitionParseFailed(_)
            | Self::InvalidName { .. }
            | Self::ConfigValidationFailed { .. }
            | Self::ConfigInvalid(_)
            | Self::ManifestMissing { .. }
            | Self::ManifestInvalid { .. }
            | Self::PublishDefinitionLoad { .. }
            | Self::ImageMissing { .. }
            | Self::NoTags { .. }
            | Self::NotBuildable { .. }
            | Self::ContainerfileNameInvalid { .. }
            | Self::InvalidOptionValue { .. }
            | Self::MissingContextField(_)
            | Self::MissingEnv(_)
            | Self::InvalidEnv(..) => (Source::Config, None),
            Self::DefinitionReadFailed(_)
            | Self::HomeCreateFailed { .. }
            | Self::ExportFailed { .. } => (Source::Io, None),
            Self::PodmanInspectFailed { .. }
            | Self::BuildFailed(_)
            | Self::PullFailed { .. }
            | Self::TagFailed { .. }
            | Self::PublishBuildFailed { .. }
            | Self::PublishPushFailed { .. } => (Source::Podman, None),
            Self::ProtocolMismatch { .. } | Self::GuestBinaryUnavailable => (Source::Guest, None),
            Self::XdgUserDirNotFound
            | Self::ChildExit(_)
            | Self::Cancelled
            | Self::ConfirmationRequired
            | Self::StepsPending
            | Self::ChecksFailed(_)
            | Self::EngineUnavailable { .. }
            | Self::BaseUnresolved { .. }
            | Self::RegistryProbeFailed { .. }
            | Self::RegistryProbeUnavailable
            | Self::AuthFailed { .. }
            | Self::PublishFailed { .. } => (Source::Host, None),
        };
        Problem {
            code: self.code(),
            summary: single_line(&self.to_string()),
            hint,
            source,
            detail: None,
        }
    }

    /// True when the failure's structured JSON report was already printed
    /// on stdout and the error only carries the exit status. `main` skips
    /// the error envelope for these so stdout stays a single JSON document.
    pub fn json_reported(&self) -> bool {
        matches!(
            self,
            Self::StepsPending
                | Self::ChecksFailed(_)
                | Self::ConfigInvalid(_)
                | Self::PublishFailed { .. }
        )
    }
}

/// Collapse whitespace (including newlines) so a message is one line.
fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Which subsystem a [`Problem`] came from. Pure data: no OS dependencies,
/// so this compiles for wasm alongside the rest of the lib.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// systemd / systemctl / journal failures.
    Systemd,
    /// podman failures.
    Podman,
    /// Definition-file and configuration failures.
    Config,
    /// Host-environment failures (missing tools, registries, checks).
    Host,
    /// Guest-binary / guest-protocol failures.
    Guest,
    /// Filesystem and other I/O failures.
    Io,
}

/// A presentable error (spec 12/E1): what the user sees by default, plus raw
/// `detail` held back for the debug tier and `last-error.log`.
///
/// Carried inside `anyhow` like [`PodboxError`] (it implements
/// `std::error::Error`, with `Display` = `summary`), so `main` can downcast
/// it back out and render exactly once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Stable lowercase identifier for the client contract
    /// (`docs/clients.md`). Only extended, never renamed.
    pub code: &'static str,
    /// One line, no newlines: the default-tier headline.
    pub summary: String,
    /// One actionable next step, shown after the summary when present.
    pub hint: Option<String>,
    /// Subsystem the failure came from.
    pub source: Source,
    /// Raw stderr / journal tail / anyhow chain. Shown only in the debug
    /// tier (and written to `last-error.log`); `None` when there is nothing
    /// beyond `summary` worth hiding.
    pub detail: Option<String>,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.summary)
    }
}

impl std::error::Error for Problem {}

impl Problem {
    /// Build the presentable form of an anyhow failure at the top level.
    ///
    /// - A carried [`Problem`] is cloned (its `detail` is filled from the
    ///   anyhow chain when it has none and the chain has contexts).
    /// - A [`PodboxError`] maps through [`PodboxError::problem`], likewise
    ///   gaining chain detail when contexts were added above it.
    /// - Anything else becomes the generic `error` problem: `summary` is
    ///   the top context, `detail` the full `{err:#}` chain.
    pub fn from_anyhow(err: &anyhow::Error) -> Self {
        if let Some(problem) = err.downcast_ref::<Self>() {
            let mut problem = problem.clone();
            if problem.detail.is_none() {
                problem.detail = chain_detail(err);
            }
            return problem;
        }
        if let Some(podbox_err) = err.downcast_ref::<PodboxError>() {
            let mut problem = podbox_err.problem();
            problem.detail = chain_detail(err);
            return problem;
        }
        Self {
            code: "error",
            summary: single_line(&format!("{err}")),
            hint: None,
            source: Source::Host,
            detail: Some(format!("{err:#}")),
        }
    }
}

/// The anyhow chain as a detail block (`{err:?}` prints the top error plus a
/// `Caused by:` list), but only when contexts were layered above the root
/// error — a bare error's summary already says everything.
fn chain_detail(err: &anyhow::Error) -> Option<String> {
    (err.chain().count() > 1).then(|| format!("{err:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_has_a_stable_code_and_exit_status() {
        use std::path::PathBuf;

        // One sample per `PodboxError` variant, paired with its contract
        // code (`docs/clients.md`) and exit status (`docs/cli.md`). The
        // length tripwire makes adding a variant force a row here; the
        // exhaustive matches in `code`/`exit_code` keep production total.
        let samples: Vec<(PodboxError, &str, u8)> = vec![
            (
                PodboxError::ContainerMissing("x".into()),
                "container_missing",
                3,
            ),
            (
                PodboxError::ConfigFileMissing {
                    path: PathBuf::from("x"),
                },
                "config_missing",
                2,
            ),
            (
                PodboxError::DefinitionNotFound {
                    path: PathBuf::from("x"),
                },
                "definition_missing",
                2,
            ),
            (
                PodboxError::DefinitionReadFailed(io::Error::other("x")),
                "definition_unreadable",
                2,
            ),
            (
                PodboxError::DefinitionParseFailed(toml::from_str::<toml::Value>("=").unwrap_err()),
                "definition_invalid",
                2,
            ),
            (PodboxError::PodmanNotFound, "podman_missing", 5),
            (
                PodboxError::HomeCreateFailed {
                    path: PathBuf::from("x"),
                    source: io::Error::other("x"),
                },
                "home_create_failed",
                1,
            ),
            (
                PodboxError::PodmanInspectFailed {
                    name: "x".into(),
                    stderr: "x".into(),
                },
                "inspect_failed",
                4,
            ),
            (PodboxError::BuildFailed("x".into()), "build_failed", 4),
            (
                PodboxError::ExportFailed {
                    details: "x".into(),
                },
                "export_failed",
                1,
            ),
            (PodboxError::XdgUserDirNotFound, "xdg_user_dir_missing", 1),
            (
                PodboxError::PullFailed { image: "x".into() },
                "image_pull_failed",
                6,
            ),
            (
                PodboxError::TagFailed { image: "x".into() },
                "image_tag_failed",
                6,
            ),
            (
                PodboxError::ProtocolMismatch {
                    expected: 1,
                    got: 2,
                },
                "protocol_mismatch",
                1,
            ),
            (
                PodboxError::ProjectUntrusted {
                    path: PathBuf::from("x"),
                },
                "project_untrusted",
                2,
            ),
            (
                PodboxError::InvalidName {
                    kind: "container",
                    name: "x".into(),
                },
                "invalid_name",
                64,
            ),
            (PodboxError::ChildExit(42), "child_exit", 42),
            (PodboxError::Cancelled, "cancelled", 1),
            (
                PodboxError::ConfirmationRequired,
                "confirmation_required",
                1,
            ),
            (
                PodboxError::ConfigValidationFailed {
                    details: "x".into(),
                },
                "definition_invalid",
                1,
            ),
            (PodboxError::StepsPending, "steps_pending", 1),
            (PodboxError::ChecksFailed(1), "checks_failed", 1),
            (PodboxError::ConfigInvalid(1), "config_invalid", 1),
            (
                PodboxError::GuestBinaryUnavailable,
                "guest_binary_unavailable",
                1,
            ),
            (
                PodboxError::ManifestMissing { dir: "x".into() },
                "manifest_missing",
                2,
            ),
            (
                PodboxError::ManifestInvalid {
                    details: "x".into(),
                },
                "manifest_invalid",
                2,
            ),
            (
                PodboxError::PublishDefinitionLoad {
                    key: "x".into(),
                    details: "x".into(),
                },
                "publish_definition_load",
                2,
            ),
            (
                PodboxError::ImageMissing { key: "x".into() },
                "image_missing",
                3,
            ),
            (
                PodboxError::NoTags {
                    key: "x".into(),
                    context: "x".into(),
                },
                "no_tags",
                1,
            ),
            (
                PodboxError::NotBuildable { key: "x".into() },
                "not_buildable",
                1,
            ),
            (
                PodboxError::EngineUnavailable {
                    engine: "podman".into(),
                },
                "engine_unavailable",
                5,
            ),
            (
                PodboxError::BaseUnresolved { image: "x".into() },
                "base_unresolved",
                6,
            ),
            (
                PodboxError::RegistryProbeFailed {
                    reference: "x".into(),
                    details: "x".into(),
                },
                "registry_probe_failed",
                6,
            ),
            (
                PodboxError::RegistryProbeUnavailable,
                "registry_probe_unavailable",
                5,
            ),
            (
                PodboxError::PublishBuildFailed {
                    key: "x".into(),
                    details: "x".into(),
                },
                "build_failed",
                1,
            ),
            (
                PodboxError::ContainerfileNameInvalid {
                    name: "x".into(),
                    reason: "x".into(),
                },
                "containerfile_name_invalid",
                2,
            ),
            (
                PodboxError::PublishFailed { failed: 1 },
                "publish_failed",
                1,
            ),
            (
                PodboxError::InvalidOptionValue {
                    option: "x",
                    value: "x".into(),
                    expected: "x",
                },
                "invalid_option_value",
                2,
            ),
            (
                PodboxError::AuthFailed {
                    registry: "x".into(),
                },
                "auth_failed",
                6,
            ),
            (
                PodboxError::PublishPushFailed {
                    key: "x".into(),
                    details: "x".into(),
                },
                "push_failed",
                6,
            ),
            (
                PodboxError::MissingContextField("x"),
                "publish_context_missing",
                1,
            ),
            (PodboxError::MissingEnv("X"), "publish_env_missing", 1),
            (PodboxError::InvalidEnv("X", "x"), "publish_env_invalid", 1),
        ];
        assert_eq!(
            samples.len(),
            43,
            "one row per PodboxError variant; add a row for a new variant"
        );
        for (err, code, exit) in &samples {
            assert_eq!(err.code(), *code, "code for {err:?}");
            assert_eq!(err.exit_code(), *exit, "exit code for {err:?}");
        }

        // Dynamic arms: negative / out-of-range child statuses fall back to
        // 1, and a non-podman publish engine is not "podman not installed".
        assert_eq!(PodboxError::ChildExit(-1).exit_code(), 1);
        assert_eq!(PodboxError::ChildExit(i32::from(u8::MAX)).exit_code(), 255);
        assert_eq!(
            PodboxError::EngineUnavailable {
                engine: "buildah".into()
            }
            .exit_code(),
            1
        );
    }

    #[test]
    fn podman_not_found_problem_carries_install_hint() {
        let problem = PodboxError::PodmanNotFound.problem();
        assert_eq!(problem.code, "podman_missing");
        assert_eq!(problem.source, Source::Podman);
        assert!(
            problem
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("install podman"))
        );
        assert!(problem.detail.is_none());
    }

    #[test]
    fn problem_summary_is_single_line() {
        let problem = PodboxError::ConfigValidationFailed {
            details: "a\nb".into(),
        }
        .problem();
        assert!(!problem.summary.contains('\n'), "{problem:?}");
        assert_eq!(problem.source, Source::Config);
    }

    #[test]
    fn from_anyhow_wraps_plain_errors_as_generic_error() {
        let err = anyhow::anyhow!("boom").context("doing a thing");
        let problem = Problem::from_anyhow(&err);
        assert_eq!(problem.code, "error");
        assert_eq!(problem.summary, "doing a thing");
        assert_eq!(problem.detail.as_deref(), Some("doing a thing: boom"));
    }

    #[test]
    fn from_anyhow_round_trips_a_carried_problem() {
        let carried = Problem {
            code: "unit_failed",
            summary: "container 'dev' failed to start".into(),
            hint: Some("run `podbox logs dev`".into()),
            source: Source::Systemd,
            detail: Some("raw journal".into()),
        };
        let err = anyhow::Error::new(carried.clone());
        assert_eq!(Problem::from_anyhow(&err), carried);
    }
}
