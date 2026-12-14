//! Build engine: podman or buildx.
//!
//! I/O shell: spawns `podman build`/`podman push` or `docker buildx build`.
//! Behind a trait so tests can fake it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::PodboxError;
use crate::publish::plan::PlanImage;

/// Build engine trait.
pub trait Engine: Send + Sync {
    fn name(&self) -> &str;
    /// Build a single image+tag for one platform from an emitted context dir.
    /// `push` asks the engine to publish at build time when it can (buildx);
    /// otherwise the caller pushes afterwards.
    #[expect(
        clippy::too_many_arguments,
        reason = "one full build job, threaded through"
    )]
    fn build(
        &self,
        image: &PlanImage,
        tags: &[String],
        platform: &str,
        context_dir: &Path,
        containerfile: &Path,
        labels: &BTreeMap<String, String>,
        push: bool,
    ) -> Result<(), PodboxError>;
    /// Push a single tag. Engines that pushed during `build` treat this as a
    /// no-op.
    fn push(&self, image: &PlanImage, tag: &str, context_dir: &Path) -> Result<(), PodboxError>;
    /// Create and push an OCI manifest list at `tag` (a full `ref:tag`)
    /// referencing each per-platform manifest by digest.
    ///
    /// Only called for multi-platform pushes, once per planned tag,
    /// after every platform's image has been pushed under that tag (so
    /// each digest is resolvable in the registry). The default reports
    /// the engine unavailable: test doubles that never exercise
    /// multi-platform pushes need no implementation, and a real engine
    /// without the operation fails as a per-image push error instead of
    /// silently publishing the last platform under every tag.
    fn create_manifest_list(&self, _tag: &str, _digests: &[String]) -> Result<(), PodboxError> {
        Err(PodboxError::EngineUnavailable {
            engine: self.name().into(),
        })
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "publish engine probe kept raw behind the Engine seam (publish wave owns this spawn)"
)]
fn podman_available() -> bool {
    Command::new("podman")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Select an engine: `explicit` wins; otherwise `buildx` for `--ci github`,
/// else `podman` if available, else `buildx`.
pub fn select_engine(
    prefer_ci: bool,
    explicit: Option<&str>,
) -> Result<Box<dyn Engine>, PodboxError> {
    match explicit {
        Some("buildx") => return Ok(Box::new(BuildxEngine)),
        Some("podman") => {
            if podman_available() {
                return Ok(Box::new(PodmanEngine));
            }
            return Err(PodboxError::EngineUnavailable {
                engine: "podman".into(),
            });
        }
        Some(other) => {
            return Err(PodboxError::EngineUnavailable {
                engine: other.into(),
            });
        }
        None => {}
    }
    if prefer_ci {
        return Ok(Box::new(BuildxEngine));
    }
    if podman_available() {
        return Ok(Box::new(PodmanEngine));
    }
    Ok(Box::new(BuildxEngine))
}

/// podman engine: `podman build` + `podman push` per tag.
pub struct PodmanEngine;

impl Engine for PodmanEngine {
    fn name(&self) -> &'static str {
        "podman"
    }

    fn build(
        &self,
        _image: &PlanImage,
        tags: &[String],
        platform: &str,
        context_dir: &Path,
        containerfile: &Path,
        labels: &BTreeMap<String, String>,
        _push: bool,
    ) -> Result<(), PodboxError> {
        let args = podman_build_args(tags, platform, context_dir, containerfile, labels);
        run_checked("podman", &args, Some(containerfile))?;
        Ok(())
    }

    fn push(&self, _image: &PlanImage, tag: &str, _context_dir: &Path) -> Result<(), PodboxError> {
        run_checked_push(
            "podman",
            tag,
            &[OsString::from("push"), OsString::from(tag)],
        )
    }

    fn create_manifest_list(&self, tag: &str, digests: &[String]) -> Result<(), PodboxError> {
        run_manifest_checked("podman", &podman_manifest_create_args(tag, digests), tag)?;
        run_manifest_checked("podman", &podman_manifest_push_args(tag), tag)
    }
}

/// buildx engine: `docker buildx build ... --push` or `--load`.
pub struct BuildxEngine;

impl Engine for BuildxEngine {
    fn name(&self) -> &'static str {
        "buildx"
    }

    fn build(
        &self,
        _image: &PlanImage,
        tags: &[String],
        platform: &str,
        context_dir: &Path,
        containerfile: &Path,
        labels: &BTreeMap<String, String>,
        push: bool,
    ) -> Result<(), PodboxError> {
        let args = buildx_build_args(tags, platform, context_dir, containerfile, labels, push);
        run_checked("docker", &args, Some(containerfile))?;
        Ok(())
    }

    fn push(&self, _image: &PlanImage, _tag: &str, _context_dir: &Path) -> Result<(), PodboxError> {
        // Folded into `build --push`.
        Ok(())
    }

    fn create_manifest_list(&self, tag: &str, digests: &[String]) -> Result<(), PodboxError> {
        // `imagetools create` assembles and pushes the list in one step;
        // sources are the per-platform manifests by digest ref.
        run_manifest_checked("docker", &buildx_imagetools_create_args(tag, digests), tag)
    }
}

/// `podman build` argv. `--file` is explicit: no engine default is relied on.
fn podman_build_args(
    tags: &[String],
    platform: &str,
    context_dir: &Path,
    containerfile: &Path,
    labels: &BTreeMap<String, String>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "build".into(),
        "--file".into(),
        containerfile.as_os_str().to_owned(),
        "--platform".into(),
        platform.into(),
    ];
    push_tags(&mut args, tags);
    push_labels(&mut args, labels);
    args.push(context_dir.as_os_str().to_owned());
    args
}

/// `docker buildx build` argv. Folds the push step into the build.
fn buildx_build_args(
    tags: &[String],
    platform: &str,
    context_dir: &Path,
    containerfile: &Path,
    labels: &BTreeMap<String, String>,
    push: bool,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "buildx".into(),
        "build".into(),
        "--file".into(),
        containerfile.as_os_str().to_owned(),
        "--platform".into(),
        platform.into(),
    ];
    push_tags(&mut args, tags);
    // buildx has no separate push step: publish at build time, or load the
    // result into the local image store for `--no-push`.
    args.push(if push { "--push" } else { "--load" }.into());
    push_labels(&mut args, labels);
    args.push(context_dir.as_os_str().to_owned());
    args
}

/// `podman manifest create <tag> <digest...>` argv: assemble a local
/// manifest list at `tag` from the per-platform digests.
fn podman_manifest_create_args(tag: &str, digests: &[String]) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["manifest".into(), "create".into(), tag.into()];
    args.extend(digests.iter().map(OsString::from));
    args
}

/// `podman manifest push <tag>` argv: publish the assembled list.
fn podman_manifest_push_args(tag: &str) -> Vec<OsString> {
    vec!["manifest".into(), "push".into(), tag.into()]
}

/// `docker buildx imagetools create -t <tag> <ref@digest...>` argv: the
/// sources are the per-platform manifests addressed by digest ref
/// (`<repo>@<digest>`), the same tagging convention `buildx build -t`
/// uses for its targets.
fn buildx_imagetools_create_args(tag: &str, digests: &[String]) -> Vec<OsString> {
    // The tag separator is the last `:`, which also keeps a registry
    // port (`ghcr.io:443/o/env:latest`) on the repository side.
    let repo = tag.rsplit_once(':').map_or(tag, |(repo, _)| repo);
    let mut args: Vec<OsString> = vec![
        "buildx".into(),
        "imagetools".into(),
        "create".into(),
        "-t".into(),
        tag.into(),
    ];
    args.extend(
        digests
            .iter()
            .map(|d| OsString::from(format!("{repo}@{d}"))),
    );
    args
}

/// Run a manifest-list command; a failure is a push failure for `tag`,
/// not a build failure.
#[expect(
    clippy::disallowed_methods,
    reason = "stdout nulled / stderr inherited with PodboxError mapping; process helpers do not shape this spawn (publish wave owns this spawn)"
)]
fn run_manifest_checked(bin: &str, args: &[OsString], tag: &str) -> Result<(), PodboxError> {
    let status = Command::new(bin)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|_e| PodboxError::EngineUnavailable { engine: bin.into() })?;
    if status.success() {
        Ok(())
    } else {
        let code = status.code().unwrap_or(1);
        Err(PodboxError::PublishPushFailed {
            key: tag.into(),
            details: format!("{bin} manifest exited {code}"),
        })
    }
}

/// One `-t` per planned tag, so a single build produces every tag.
fn push_tags(args: &mut Vec<OsString>, tags: &[String]) {
    for tag in tags {
        args.push("-t".into());
        args.push(tag.into());
    }
}

fn push_labels(args: &mut Vec<OsString>, labels: &BTreeMap<String, String>) {
    for (k, v) in labels {
        args.push("--label".into());
        args.push(format!("{k}={v}").into());
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "stdout nulled / stderr inherited with PodboxError mapping; process helpers do not shape this spawn (publish wave owns this spawn)"
)]
fn run_checked_push(bin: &str, tag: &str, args: &[OsString]) -> Result<(), PodboxError> {
    let status = Command::new(bin)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|_e| PodboxError::EngineUnavailable { engine: bin.into() })?;
    if status.success() {
        Ok(())
    } else {
        let code = status.code().unwrap_or(1);
        Err(PodboxError::PublishPushFailed {
            key: tag.into(),
            details: format!("{bin} push exited {code}"),
        })
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "stdout nulled / stderr inherited with PodboxError mapping; process helpers do not shape this spawn (publish wave owns this spawn)"
)]
fn run_checked(bin: &str, args: &[OsString], file: Option<&Path>) -> Result<(), PodboxError> {
    let status = Command::new(bin)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|_e| PodboxError::EngineUnavailable { engine: bin.into() })?;
    if status.success() {
        Ok(())
    } else {
        let code = status.code().unwrap_or(1);
        let details = match file {
            Some(path) => format!("{bin} exited {code} (--file {})", path.display()),
            None => format!("{bin} exited {code}"),
        };
        Err(PodboxError::PublishBuildFailed {
            key: "unknown".into(),
            details,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_engine_prefers_podman_locally() {
        // Can't control PATH here; just ensure it returns something.
        let _eng = select_engine(false, None).unwrap();
        let _eng = select_engine(true, None).unwrap();
        assert_eq!(
            select_engine(true, Some("buildx")).unwrap().name(),
            "buildx"
        );
    }

    #[test]
    fn unknown_explicit_engine_is_rejected() {
        let Err(err) = select_engine(false, Some("nerdctl")) else {
            panic!("unknown engine must be rejected");
        };
        assert!(matches!(err, PodboxError::EngineUnavailable { .. }));
    }

    fn rendered(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn labels() -> BTreeMap<String, String> {
        BTreeMap::from([("podbox.build-key".to_string(), "k".to_string())])
    }

    #[test]
    fn podman_build_passes_an_explicit_file_before_platform() {
        let tags = vec!["img:latest".to_string(), "img:1".to_string()];
        let args = rendered(&podman_build_args(
            &tags,
            "linux/amd64",
            Path::new("/ctx"),
            Path::new("/ctx/Dockerfile"),
            &labels(),
        ));
        assert_eq!(&args[..3], &["build", "--file", "/ctx/Dockerfile"]);
        let file = args.iter().position(|a| a == "--file").unwrap();
        let platform = args.iter().position(|a| a == "--platform").unwrap();
        assert!(file < platform, "--file must precede --platform");
        assert_eq!(args.iter().filter(|a| *a == "--file").count(), 1);
        assert_eq!(args.iter().filter(|a| *a == "-t").count(), tags.len());
        assert_eq!(
            args.iter().filter(|a| *a == "--label").count(),
            labels().len()
        );
        assert_eq!(args.last().unwrap(), "/ctx");
    }

    #[test]
    fn buildx_build_passes_an_explicit_file_before_platform() {
        for push in [false, true] {
            let tags = vec!["img:latest".to_string(), "img:1".to_string()];
            let args = rendered(&buildx_build_args(
                &tags,
                "linux/amd64",
                Path::new("/ctx"),
                Path::new("/ctx/Containerfile"),
                &labels(),
                push,
            ));
            assert_eq!(&args[..3], &["buildx", "build", "--file"]);
            assert_eq!(args[3], "/ctx/Containerfile");
            let file = args.iter().position(|a| a == "--file").unwrap();
            let platform = args.iter().position(|a| a == "--platform").unwrap();
            assert!(file < platform, "--file must precede --platform");
            assert_eq!(args.iter().filter(|a| *a == "--file").count(), 1);
            assert_eq!(args.iter().filter(|a| *a == "-t").count(), tags.len());
            assert!(args.contains(&if push { "--push" } else { "--load" }.to_string()));
            assert_eq!(args.last().unwrap(), "/ctx");
        }
    }

    #[test]
    fn podman_manifest_args_create_then_push_by_digest() {
        let digests = vec!["sha256:aaa".to_string(), "sha256:bbb".to_string()];
        assert_eq!(
            rendered(&podman_manifest_create_args(
                "ghcr.io/o/env:latest",
                &digests
            )),
            [
                "manifest",
                "create",
                "ghcr.io/o/env:latest",
                "sha256:aaa",
                "sha256:bbb"
            ]
        );
        assert_eq!(
            rendered(&podman_manifest_push_args("ghcr.io/o/env:latest")),
            ["manifest", "push", "ghcr.io/o/env:latest"]
        );
    }

    #[test]
    fn buildx_imagetools_args_tag_the_list_and_ref_sources_by_digest() {
        let digests = vec!["sha256:aaa".to_string(), "sha256:bbb".to_string()];
        assert_eq!(
            rendered(&buildx_imagetools_create_args(
                "ghcr.io/o/env:latest",
                &digests
            )),
            [
                "buildx",
                "imagetools",
                "create",
                "-t",
                "ghcr.io/o/env:latest",
                "ghcr.io/o/env@sha256:aaa",
                "ghcr.io/o/env@sha256:bbb",
            ]
        );
        // A registry port stays with the repository: only the last `:`
        // separates the tag.
        let args = rendered(&buildx_imagetools_create_args(
            "ghcr.io:443/o/env:latest",
            &digests[..1],
        ));
        assert_eq!(args.last().unwrap(), "ghcr.io:443/o/env@sha256:aaa");
    }

    /// Minimal engine relying on the trait default for manifest lists.
    struct MinimalEngine;

    impl Engine for MinimalEngine {
        fn name(&self) -> &'static str {
            "minimal"
        }

        fn build(
            &self,
            _image: &PlanImage,
            _tags: &[String],
            _platform: &str,
            _context_dir: &Path,
            _containerfile: &Path,
            _labels: &BTreeMap<String, String>,
            _push: bool,
        ) -> Result<(), PodboxError> {
            Ok(())
        }

        fn push(
            &self,
            _image: &PlanImage,
            _tag: &str,
            _context_dir: &Path,
        ) -> Result<(), PodboxError> {
            Ok(())
        }
    }

    #[test]
    fn manifest_list_defaults_to_engine_unavailable() {
        let err = MinimalEngine
            .create_manifest_list("ghcr.io/o/env:latest", &["sha256:aaa".to_string()])
            .unwrap_err();
        assert!(matches!(err, PodboxError::EngineUnavailable { .. }));
    }
}
