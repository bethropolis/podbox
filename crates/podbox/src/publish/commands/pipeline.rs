use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;

use crate::config::Config;
use crate::contract;
use crate::error::PodboxError;
use crate::publish::build_key::{combined_guest_hash, compute_build_key, guest_hash};
use crate::publish::context::PublishContext;
use crate::publish::engine::Engine;
use crate::publish::events::{ImageEvent, step_event};
use crate::publish::labels::{build_labels, integration_label_pairs};
use crate::publish::plan::Plan;
use crate::publish::registry::Registry;

use super::artifacts::{emit_context, generate_containerfile};
use super::probe::{Action, ProbeOutcome, probe_decision, resolve_base_digest};
use super::{OutputFormat, PublishOpts};

#[derive(Clone, Copy)]
pub(super) struct PipelineInput<'a> {
    pub(super) plan: &'a Plan,
    pub(super) definitions: &'a BTreeMap<String, Config>,
    pub(super) containerfile_names: &'a BTreeMap<String, String>,
    /// Embedded guests keyed by Rust target arch (production:
    /// `crate::guest::PODBOX_GUEST_TABLE`); the pipeline selects per
    /// platform from it. Tests inject fakes.
    pub(super) guest_table: &'a [(&'static str, &'static [u8])],
    /// Host-arch guest, used only when the platform is unspecified or
    /// names the host arch (production: `crate::guest::PODBOX_GUEST`).
    pub(super) host_guest: Option<&'static [u8]>,
    pub(super) context: &'a PublishContext,
    pub(super) opts: &'a PublishOpts,
    pub(super) registry: &'a dyn Registry,
    pub(super) engine: &'a dyn Engine,
    pub(super) output: OutputFormat,
}

pub(super) struct PublishSummary {
    pub(super) events: Vec<ImageEvent>,
    pub(super) failed: usize,
    pub(super) pushed: usize,
    pub(super) skipped: usize,
}

/// Guest binary baked into `platform`'s context for image `image_key`.
///
/// Mirrors `crate::build::custom_build_guest` / `crate::guest::pick_guest`:
/// the arch for an explicit platform comes from `guest_table`
/// (`linux/amd64` -> `x86_64`, `linux/arm64` -> `aarch64`, via
/// `crate::guest::arch_for_platform`); the host guest is only a fallback
/// for an unspecified platform or one naming the host arch. An explicit
/// platform with no embedded guest for its arch is a hard error —
/// listing the embedded arches — never a silent wrong-arch bake.
fn select_guest_for_platform<'a>(
    image_key: &str,
    platform: &str,
    guest_table: &[(&str, &'a [u8])],
    host_guest: Option<&'a [u8]>,
) -> Result<&'a [u8], PodboxError> {
    let Some(arch) = crate::guest::arch_for_platform(platform) else {
        // Unspecified platform (empty arch segment): host guest.
        return host_guest.ok_or(PodboxError::GuestBinaryUnavailable);
    };
    if let Some((_, bytes)) = guest_table.iter().find(|(a, _)| *a == arch) {
        return Ok(*bytes);
    }
    if arch == std::env::consts::ARCH {
        return host_guest.ok_or(PodboxError::GuestBinaryUnavailable);
    }
    if host_guest.is_none() && guest_table.is_empty() {
        return Err(PodboxError::GuestBinaryUnavailable);
    }
    let embedded = if guest_table.is_empty() {
        "<none>".to_string()
    } else {
        guest_table
            .iter()
            .map(|(a, _)| *a)
            .collect::<Vec<_>>()
            .join(", ")
    };
    Err(PodboxError::PublishBuildFailed {
        key: image_key.to_string(),
        details: format!(
            "no podbox-guest embedded for platform '{platform}' (arch '{arch}'; \
             embedded arches: {embedded}) — rebuild podbox with \
             PODBOX_GUEST_ARCHES including {arch} (and its \
             {arch}-unknown-linux-musl target installed) to embed it"
        ),
    })
}

#[expect(
    clippy::expect_used,
    reason = "invariant: definitions/tags were validated against the plan in the prepare step"
)]
pub(super) fn execute(input: PipelineInput<'_>) -> Result<PublishSummary> {
    let PipelineInput {
        plan,
        definitions,
        containerfile_names,
        guest_table,
        host_guest,
        context,
        opts,
        registry,
        engine,
        output,
    } = input;
    let dry_run = opts.dry_run;
    let push = opts.push && !opts.no_push;

    // Fail before any probe or build if some planned platform has no
    // embedded guest — a later image must not discover this only after
    // earlier images were already built or pushed.
    for image in &plan.images {
        for platform in &image.platforms {
            select_guest_for_platform(&image.key, platform, guest_table, host_guest)?;
        }
    }

    let mut events: Vec<ImageEvent> = Vec::new();
    let mut failed = 0usize;
    let mut pushed = 0usize;
    let mut skipped = 0usize;

    for (index, image) in plan.images.iter().enumerate() {
        let total = plan.images.len();
        if output == OutputFormat::Ndjson {
            contract::emit_event(step_event(
                index + 1,
                total,
                &format!("Resolving base image for '{}'", image.key),
            ));
        } else if output == OutputFormat::Text {
            eprintln!("{} / {}: {}", index + 1, total, image.key);
        }

        let config = definitions.get(&image.key).expect("validated definition");

        // Resolve base digest.
        let base_digest = resolve_base_digest(registry, config)?;

        // Select the guest for every platform up front, before the build
        // key, probe or any build: an explicit platform whose arch was
        // not embedded fails here rather than baking a wrong-arch guest.
        let guests: Vec<(&str, &'static [u8])> = image
            .platforms
            .iter()
            .map(|platform| {
                select_guest_for_platform(&image.key, platform, guest_table, host_guest)
                    .map(|bytes| (platform.as_str(), bytes))
            })
            .collect::<Result<Vec<_>, PodboxError>>()?;

        // Compute build key. The guest component combines the
        // per-platform guest hashes, so amd64/arm64 contexts never share
        // a key; a single platform keeps the plain guest hash (and thus
        // its pre-existing key) via `combined_guest_hash`.
        let containerfile = generate_containerfile(config)?;
        let platform_guest_hashes: Vec<(String, String)> = guests
            .iter()
            .map(|(platform, bytes)| (platform.to_string(), guest_hash(bytes)))
            .collect();
        let platform_guest_hash_refs: Vec<(&str, &str)> = platform_guest_hashes
            .iter()
            .map(|(platform, hash)| (platform.as_str(), hash.as_str()))
            .collect();
        let guest_hash_str = combined_guest_hash(&platform_guest_hash_refs);
        let integration_labels =
            integration_label_pairs(&config.integration, &config.explicit_keys);
        let build_key = compute_build_key(
            &containerfile,
            &guest_hash_str,
            crate::VERSION,
            &base_digest,
            &image.platforms,
            &integration_labels,
        );

        // Probe tag: first planned tag whose token is not sha or date.
        let probe_tag = image
            .tags
            .iter()
            .find(|t| {
                *t != "sha" && !t.starts_with("sha-") && *t != "date" && !t.starts_with("date")
            })
            .cloned();

        // Decide. `--force` skips the probe entirely (and with it the
        // remote-digest/existence facts below).
        let outcome = if opts.force {
            ProbeOutcome {
                action: Action::Build,
                retagged: Vec::new(),
                remote_digest: None,
                remote_exists: None,
            }
        } else {
            probe_decision(registry, &image.ref_str, probe_tag.clone(), &build_key)?
        };
        let ProbeOutcome {
            action,
            retagged,
            remote_digest,
            remote_exists,
        } = outcome;

        // A pushing run needs to know whether anything existed at the
        // probe ref before it overwrites it — that is what `first_push`
        // reports. When the probe already answered, reuse it; otherwise
        // (`--force`, or no probe tag) ask once, before any build.
        let mut prior_remote = remote_exists;
        if push && prior_remote.is_none() {
            let probe_ref = match (&probe_tag, image.tags.first()) {
                (Some(tag), _) => format!("{}:{tag}", image.ref_str),
                (None, Some(tag)) => format!("{}:{tag}", image.ref_str),
                (None, None) => unreachable!("plan images have at least one tag"),
            };
            prior_remote = Some(registry.inspect(&probe_ref)?.is_some());
        }
        // Multi-platform images report their platforms on every event;
        // single-platform events keep their historical shape.
        let platforms_field: Option<Vec<String>> =
            (image.platforms.len() > 1).then(|| image.platforms.clone());

        match action {
            Action::Skip => {
                skipped += 1;
                events.push(ImageEvent {
                    key: image.key.clone(),
                    ref_str: image.ref_str.clone(),
                    tags: image.tags.clone(),
                    pushed: false,
                    skipped: true,
                    // The probe already fetched the remote manifest; a
                    // skipped image reports the digest it has.
                    digest: remote_digest,
                    build_key: Some(build_key.clone()),
                    retagged: Some(retagged),
                    first_push: None,
                    platforms: platforms_field,
                    error: None,
                    error_code: None,
                });
                if output == OutputFormat::Text {
                    eprintln!("  skipped (up to date)");
                }
                continue;
            }
            Action::Build => {}
        }

        // Build.
        if dry_run {
            eprintln!("  would: build '{}' -> {}", image.key, image.ref_str);
            if push && image.platforms.len() > 1 {
                for tag in &image.tags {
                    eprintln!(
                        "  would: create manifest list '{}:{}' from {} platform digests",
                        image.ref_str,
                        tag,
                        image.platforms.len()
                    );
                }
            }
            events.push(ImageEvent {
                key: image.key.clone(),
                ref_str: image.ref_str.clone(),
                tags: image.tags.clone(),
                pushed: false,
                skipped: false,
                digest: None,
                build_key: Some(build_key),
                retagged: None,
                first_push: None,
                platforms: platforms_field,
                error: None,
                error_code: None,
            });
            continue;
        }

        // Build every platform once, with all planned tags. Each platform
        // gets its own freshly emitted context carrying that platform's
        // selected guest; every `TempDir` stays alive in `contexts` for
        // the whole build/push loop (dropping one would delete its
        // Containerfile before the engine reads it).
        let tags: Vec<String> = image
            .tags
            .iter()
            .map(|tag| format!("{}:{}", image.ref_str, tag))
            .collect();
        let labels = build_labels(
            context,
            &config.integration,
            &config.explicit_keys,
            &image.key,
            &build_key,
        );
        let mut contexts = Vec::new();
        let mut image_failed = false;
        let mut pushed_digest: Option<String> = None;

        if push && image.platforms.len() > 1 {
            // Multi-platform push: build, push and digest-capture each
            // platform in turn — the next platform overwrites the
            // shared tags, so its digest must be captured before then —
            // then point every tag at a manifest list over all digests.
            // Pushing the platforms under the real tags first keeps
            // every digest resolvable in the registry for the list.
            let mut digests: Vec<String> = Vec::new();
            for (platform, guest_bytes) in &guests {
                let ctx = emit_context(
                    &containerfile,
                    &containerfile_names[&image.key],
                    guest_bytes,
                )?;
                let step: Result<String, (PodboxError, &'static str)> = (|| {
                    engine
                        .build(
                            image,
                            &tags,
                            platform,
                            ctx.dir.path(),
                            &ctx.containerfile,
                            &labels.map,
                            true,
                        )
                        .map_err(|e| (e, "build_failed"))?;
                    for tag in &image.tags {
                        let full_tag = format!("{}:{}", image.ref_str, tag);
                        engine
                            .push(image, &full_tag, ctx.dir.path())
                            .map_err(|e| (e, "push_failed"))?;
                    }
                    let first = format!(
                        "{}:{}",
                        image.ref_str,
                        image
                            .tags
                            .first()
                            .expect("plan images have at least one tag")
                    );
                    let img = registry.inspect(&first).map_err(|e| (e, "push_failed"))?;
                    img.map(|i| i.digest).ok_or_else(|| {
                        (
                            PodboxError::PublishPushFailed {
                                key: image.key.clone(),
                                details: format!(
                                    "registry has no image at {first} after pushing '{platform}'"
                                ),
                            },
                            "push_failed",
                        )
                    })
                })();
                contexts.push(ctx);
                match step {
                    Ok(digest) => digests.push(digest),
                    Err((e, code)) => {
                        image_failed = true;
                        failed += 1;
                        events.push(ImageEvent {
                            key: image.key.clone(),
                            ref_str: image.ref_str.clone(),
                            tags: image.tags.clone(),
                            pushed: false,
                            skipped: false,
                            digest: None,
                            build_key: Some(build_key.clone()),
                            retagged: None,
                            first_push: None,
                            platforms: platforms_field.clone(),
                            error: Some(e.to_string()),
                            error_code: Some(code.into()),
                        });
                        break;
                    }
                }
            }
            if !image_failed {
                for tag in &image.tags {
                    let full_tag = format!("{}:{}", image.ref_str, tag);
                    if let Err(e) = engine.create_manifest_list(&full_tag, &digests) {
                        image_failed = true;
                        failed += 1;
                        events.push(ImageEvent {
                            key: image.key.clone(),
                            ref_str: image.ref_str.clone(),
                            tags: image.tags.clone(),
                            pushed: false,
                            skipped: false,
                            digest: None,
                            build_key: Some(build_key.clone()),
                            retagged: None,
                            first_push: None,
                            platforms: platforms_field.clone(),
                            error: Some(e.to_string()),
                            error_code: Some("push_failed".into()),
                        });
                        break;
                    }
                }
            }
            if !image_failed
                && let Some(first) = image.tags.first()
                && let Ok(Some(img)) = registry.inspect(&format!("{}:{}", image.ref_str, first))
            {
                // The tags now resolve to the manifest list, so this
                // is the list digest the event reports.
                pushed_digest = Some(img.digest);
            }
        } else {
            for (platform, guest_bytes) in &guests {
                let ctx = emit_context(
                    &containerfile,
                    &containerfile_names[&image.key],
                    guest_bytes,
                )?;
                let build_result = engine.build(
                    image,
                    &tags,
                    platform,
                    ctx.dir.path(),
                    &ctx.containerfile,
                    &labels.map,
                    push,
                );
                contexts.push(ctx);
                if let Err(e) = build_result {
                    image_failed = true;
                    failed += 1;
                    events.push(ImageEvent {
                        key: image.key.clone(),
                        ref_str: image.ref_str.clone(),
                        tags: image.tags.clone(),
                        pushed: false,
                        skipped: false,
                        digest: None,
                        build_key: Some(build_key.clone()),
                        retagged: None,
                        first_push: None,
                        platforms: platforms_field.clone(),
                        error: Some(e.to_string()),
                        error_code: Some("build_failed".into()),
                    });
                    break;
                }
            }

            if !image_failed {
                // Push, then report the digest the registry now answers
                // with. Engines push by tag (podman) or not at all
                // (buildx folded the push into the build), so any
                // platform's context dir serves; `contexts` merely
                // keeps them alive until the pushes are done.
                let push_context_dir: PathBuf = contexts
                    .first()
                    .map_or_else(PathBuf::new, |ctx| ctx.dir.path().to_path_buf());
                if push {
                    for tag in &image.tags {
                        let full_tag = format!("{}:{}", image.ref_str, tag);
                        if let Err(e) = engine.push(image, &full_tag, &push_context_dir) {
                            failed += 1;
                            events.push(ImageEvent {
                                key: image.key.clone(),
                                ref_str: image.ref_str.clone(),
                                tags: image.tags.clone(),
                                pushed: false,
                                skipped: false,
                                digest: None,
                                build_key: Some(build_key.clone()),
                                retagged: None,
                                first_push: None,
                                platforms: platforms_field.clone(),
                                error: Some(e.to_string()),
                                error_code: Some("push_failed".into()),
                            });
                            image_failed = true;
                            break;
                        }
                    }
                    if !image_failed
                        && let Some(first) = image.tags.first()
                        && let Ok(Some(img)) =
                            registry.inspect(&format!("{}:{}", image.ref_str, first))
                    {
                        pushed_digest = Some(img.digest);
                    }
                }
            }
        }

        if image_failed {
            continue;
        }

        if push {
            pushed += 1;
        }
        events.push(ImageEvent {
            key: image.key.clone(),
            ref_str: image.ref_str.clone(),
            tags: image.tags.clone(),
            pushed: push,
            skipped: false,
            digest: pushed_digest,
            build_key: Some(build_key),
            retagged: None,
            // Only an actual push can be a first push, and only when
            // nothing existed at the probe ref beforehand.
            first_push: push.then(|| prior_remote.is_some_and(|existed| !existed)),
            platforms: platforms_field,
            error: None,
            error_code: None,
        });
    }

    Ok(PublishSummary {
        events,
        failed,
        pushed,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::error::PodboxError;
    use crate::publish::context::RefType;
    use crate::publish::plan::{Plan, PlanImage};
    use crate::publish::registry::RemoteImage;

    struct FakeRegistry {
        probe_key: Option<String>,
        pushed: bool,
    }

    impl Registry for FakeRegistry {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn inspect(&self, ref_str: &str) -> Result<Option<RemoteImage>, PodboxError> {
            if ref_str == "alpine:latest" {
                return Ok(Some(RemoteImage {
                    ref_str: ref_str.into(),
                    manifest_json: String::new(),
                    digest: "sha256:base".into(),
                    labels: BTreeMap::new(),
                }));
            }
            if ref_str == "ghcr.io/o/env:latest" {
                if let Some(key) = &self.probe_key {
                    return Ok(Some(RemoteImage {
                        ref_str: ref_str.into(),
                        manifest_json: String::new(),
                        digest: "sha256:existing".into(),
                        labels: BTreeMap::from([("podbox.build-key".into(), key.clone())]),
                    }));
                }
                if self.pushed {
                    return Ok(Some(RemoteImage {
                        ref_str: ref_str.into(),
                        manifest_json: String::new(),
                        digest: "sha256:pushed".into(),
                        labels: BTreeMap::new(),
                    }));
                }
            }
            Ok(None)
        }
    }

    const FAKE_GUEST: &[u8] = b"fake-guest";
    const FAKE_GUEST_TABLE: &[(&str, &[u8])] = &[("x86_64", FAKE_GUEST)];

    struct FakeEngine {
        builds: AtomicUsize,
        pushes: AtomicUsize,
        fail_build: bool,
        fail_push: bool,
        fail_manifest: bool,
        /// `podbox-guest` bytes seen in each build context, in build order.
        guest_bytes: Mutex<Vec<Vec<u8>>>,
        /// `(tag, digests)` of every manifest-list call, in call order.
        manifest_calls: Mutex<Vec<(String, Vec<String>)>>,
    }

    impl FakeEngine {
        fn new() -> Self {
            Self {
                builds: AtomicUsize::new(0),
                pushes: AtomicUsize::new(0),
                fail_build: false,
                fail_push: false,
                fail_manifest: false,
                guest_bytes: Mutex::new(Vec::new()),
                manifest_calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl Engine for FakeEngine {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn build(
            &self,
            _image: &PlanImage,
            _tags: &[String],
            _platform: &str,
            context_dir: &Path,
            _containerfile: &Path,
            _labels: &BTreeMap<String, String>,
            _push: bool,
        ) -> Result<(), PodboxError> {
            self.builds.fetch_add(1, Ordering::SeqCst);
            if let Ok(bytes) = std::fs::read(context_dir.join("podbox-guest")) {
                self.guest_bytes.lock().unwrap().push(bytes);
            }
            if self.fail_build {
                Err(PodboxError::PublishBuildFailed {
                    key: "env".into(),
                    details: "build exploded".into(),
                })
            } else {
                Ok(())
            }
        }

        fn push(
            &self,
            _image: &PlanImage,
            _tag: &str,
            _context_dir: &Path,
        ) -> Result<(), PodboxError> {
            self.pushes.fetch_add(1, Ordering::SeqCst);
            if self.fail_push {
                Err(PodboxError::PublishPushFailed {
                    key: "env".into(),
                    details: "push exploded".into(),
                })
            } else {
                Ok(())
            }
        }

        fn create_manifest_list(&self, tag: &str, digests: &[String]) -> Result<(), PodboxError> {
            self.manifest_calls
                .lock()
                .unwrap()
                .push((tag.to_string(), digests.to_vec()));
            if self.fail_manifest {
                Err(PodboxError::PublishPushFailed {
                    key: "env".into(),
                    details: "manifest exploded".into(),
                })
            } else {
                Ok(())
            }
        }
    }

    /// Registry fake handing out a scripted sequence of answers for
    /// `ghcr.io/o/env:latest` (prior-existence probe, per-platform
    /// digest captures, post-list digest), so a test can tell the
    /// calls apart even though they all read the same ref.
    struct SequencedRegistry {
        env_answers: Mutex<std::collections::VecDeque<Option<String>>>,
    }

    impl SequencedRegistry {
        fn new(answers: Vec<Option<&str>>) -> Self {
            Self {
                env_answers: Mutex::new(
                    answers.into_iter().map(|a| a.map(str::to_string)).collect(),
                ),
            }
        }
    }

    impl Registry for SequencedRegistry {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn inspect(&self, ref_str: &str) -> Result<Option<RemoteImage>, PodboxError> {
            let found = |digest: String| {
                Ok(Some(RemoteImage {
                    ref_str: ref_str.into(),
                    manifest_json: String::new(),
                    digest,
                    labels: BTreeMap::new(),
                }))
            };
            if ref_str == "alpine:latest" {
                return found("sha256:base".into());
            }
            if ref_str == "ghcr.io/o/env:latest" {
                return match self.env_answers.lock().unwrap().pop_front() {
                    Some(Some(digest)) => found(digest),
                    _ => Ok(None),
                };
            }
            Ok(None)
        }
    }

    fn config() -> Config {
        Config::parse(
            "[image]\nbase = \"alpine:latest\"\nname = \"env\"\n\
             [container]\nname = \"env\"\nhome = \"~/env\"\n",
        )
        .unwrap()
    }

    fn plan() -> Plan {
        Plan {
            images: vec![PlanImage {
                key: "env".into(),
                config: "env.toml".into(),
                ref_str: "ghcr.io/o/env".into(),
                tags: vec!["latest".into()],
                platforms: vec!["linux/amd64".into()],
                lone_podbox_toml: false,
            }],
        }
    }

    fn context() -> PublishContext {
        PublishContext {
            owner: "o".into(),
            repo: "repo".into(),
            sha: "abc123456789".into(),
            ref_name: "main".into(),
            ref_type: RefType::Branch,
            event: "push".into(),
            default_branch: Some("main".into()),
            source_url: None,
            now: std::time::SystemTime::now(),
        }
    }

    fn opts(dry_run: bool, force: bool, push: bool) -> PublishOpts {
        PublishOpts {
            keys: Vec::new(),
            manifest: None,
            dir: PathBuf::new(),
            registry: None,
            containerfile: None,
            push,
            no_push: false,
            force,
            list: false,
            dry_run,
            engine: None,
            ci: None,
            owner: None,
            repo: None,
            sha: None,
            ref_name: None,
            ref_type: None,
            event: None,
            default_branch: None,
            output: OutputFormat::Text,
        }
    }

    fn run(registry: &FakeRegistry, engine: &FakeEngine, opts: &PublishOpts) -> PublishSummary {
        run_plan(
            &plan(),
            FAKE_GUEST_TABLE,
            Some(FAKE_GUEST),
            registry,
            engine,
            opts,
        )
        .unwrap()
    }

    fn run_plan(
        plan: &Plan,
        guest_table: &[(&'static str, &'static [u8])],
        host_guest: Option<&'static [u8]>,
        registry: &dyn Registry,
        engine: &FakeEngine,
        opts: &PublishOpts,
    ) -> Result<PublishSummary> {
        let config = config();
        let context = context();
        let definitions = BTreeMap::from([("env".to_string(), config)]);
        let containerfile_names =
            BTreeMap::from([("env".to_string(), "Containerfile".to_string())]);
        execute(PipelineInput {
            plan,
            definitions: &definitions,
            containerfile_names: &containerfile_names,
            guest_table,
            host_guest,
            context: &context,
            opts,
            registry,
            engine,
            output: opts.output,
        })
    }

    fn matching_build_key() -> String {
        let config = config();
        let containerfile = generate_containerfile(&config).unwrap();
        let labels = integration_label_pairs(&config.integration, &config.explicit_keys);
        compute_build_key(
            &containerfile,
            &guest_hash(FAKE_GUEST),
            crate::VERSION,
            "sha256:base",
            &["linux/amd64".to_string()],
            &labels,
        )
    }

    #[test]
    fn dry_run_plans_a_build_without_calling_the_engine() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine::new();
        let summary = run(&registry, &engine, &opts(true, true, false));
        assert_eq!(summary.events.len(), 1);
        assert!(!summary.events[0].skipped);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 0);
        assert_eq!(engine.pushes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn matching_remote_key_skips_the_build() {
        let registry = FakeRegistry {
            probe_key: Some(matching_build_key()),
            pushed: false,
        };
        let engine = FakeEngine::new();
        let summary = run(&registry, &engine, &opts(true, false, false));
        assert_eq!(summary.skipped, 1);
        assert!(summary.events[0].skipped);
        // The skipped image reports the digest the probe already saw.
        assert_eq!(summary.events[0].digest.as_deref(), Some("sha256:existing"));
        assert_eq!(summary.events[0].first_push, None);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn build_failure_is_reported_in_the_summary() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine {
            fail_build: true,
            ..FakeEngine::new()
        };
        let summary = run(&registry, &engine, &opts(false, true, false));
        assert_eq!(summary.failed, 1);
        assert_eq!(
            summary.events[0].error_code.as_deref(),
            Some("build_failed")
        );
    }

    #[test]
    fn push_failure_is_reported_in_the_summary() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine {
            fail_push: true,
            ..FakeEngine::new()
        };
        let summary = run(&registry, &engine, &opts(false, true, true));
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.pushed, 0);
        assert_eq!(summary.events[0].error_code.as_deref(), Some("push_failed"));
    }

    #[test]
    fn successful_push_reports_the_registry_digest() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: true,
        };
        let engine = FakeEngine::new();
        let summary = run(&registry, &engine, &opts(false, true, true));
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.pushed, 1);
        assert_eq!(summary.events[0].digest.as_deref(), Some("sha256:pushed"));
        assert_eq!(engine.pushes.load(Ordering::SeqCst), 1);
        // Single-platform pushes never assemble a manifest list, and
        // the remote already had an image, so this is not a first push.
        assert!(engine.manifest_calls.lock().unwrap().is_empty());
        assert_eq!(summary.events[0].first_push, Some(false));
        assert_eq!(summary.events[0].platforms, None);
    }

    fn multi_platform_plan() -> Plan {
        let mut image = plan().images.remove(0);
        image.platforms = vec!["linux/amd64".into(), "linux/arm64".into()];
        Plan {
            images: vec![image],
        }
    }

    #[test]
    fn multi_platform_build_bakes_each_platforms_guest() {
        const TABLE: &[(&str, &[u8])] = &[("x86_64", b"amd64-guest"), ("aarch64", b"arm64-guest")];
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine::new();
        let summary = run_plan(
            &multi_platform_plan(),
            TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(false, true, false),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 2);
        assert_eq!(
            *engine.guest_bytes.lock().unwrap(),
            vec![b"amd64-guest".to_vec(), b"arm64-guest".to_vec()]
        );
        // The combined per-platform guest hash moves the key off the
        // amd64-only one.
        assert_ne!(
            summary.events[0].build_key.as_deref(),
            Some(matching_build_key().as_str())
        );
    }

    #[test]
    fn missing_platform_guest_fails_before_any_build() {
        // No embedded guests at all: whichever of amd64/arm64 is not the
        // host arch must be a hard error before the engine runs, not a
        // wrong-arch bake. (Host-arch fallback alone cannot cover both.)
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine::new();
        let err = run_plan(
            &multi_platform_plan(),
            &[],
            Some(FAKE_GUEST),
            &registry,
            &engine,
            &opts(false, true, false),
        )
        .err()
        .unwrap();
        let message = format!("{err:#}");
        assert!(
            message.contains("no podbox-guest embedded for platform"),
            "{message}"
        );
        assert!(message.contains("PODBOX_GUEST_ARCHES"), "{message}");
        assert_eq!(engine.builds.load(Ordering::SeqCst), 0);
        assert!(engine.manifest_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn select_guest_falls_back_to_host_only_for_host_or_unspecified() {
        let (host_platform, foreign_platform, host_arch) = if std::env::consts::ARCH == "aarch64" {
            ("linux/arm64", "linux/amd64", "aarch64")
        } else {
            ("linux/amd64", "linux/arm64", "x86_64")
        };
        let table: &[(&str, &[u8])] = &[(host_arch, b"table-guest")];
        // Explicit platform present in the table wins over the host guest.
        assert_eq!(
            select_guest_for_platform("env", host_platform, table, Some(b"host")).unwrap(),
            b"table-guest".as_slice()
        );
        // Unspecified platform falls back to the host guest.
        assert_eq!(
            select_guest_for_platform("env", "", table, Some(b"host")).unwrap(),
            b"host".as_slice()
        );
        // Host-named platform also falls back when the table misses it.
        assert_eq!(
            select_guest_for_platform("env", host_platform, &[], Some(b"host")).unwrap(),
            b"host".as_slice()
        );
        // Explicit foreign arch with no embedded guest: hard error
        // naming the platform and the embedded arches.
        let err =
            select_guest_for_platform("env", foreign_platform, table, Some(b"host")).unwrap_err();
        assert!(matches!(err, PodboxError::PublishBuildFailed { .. }));
        assert!(err.to_string().contains(foreign_platform), "{err}");
        assert!(err.to_string().contains(host_arch), "{err}");
        // No guest anywhere keeps the typed unavailable error.
        let err = select_guest_for_platform("env", host_platform, &[], None).unwrap_err();
        assert!(matches!(err, PodboxError::GuestBinaryUnavailable));
    }

    const MULTI_GUEST_TABLE: &[(&str, &[u8])] =
        &[("x86_64", b"amd64-guest"), ("aarch64", b"arm64-guest")];

    fn multi_platform_two_tag_plan() -> Plan {
        let mut image = plan().images.remove(0);
        image.platforms = vec!["linux/amd64".into(), "linux/arm64".into()];
        image.tags = vec!["latest".into(), "sha-abc1234".into()];
        Plan {
            images: vec![image],
        }
    }

    #[test]
    fn multi_platform_push_assembles_one_manifest_list_per_tag() {
        // Inspect order for env:latest: prior-existence (nothing there
        // yet), amd64 capture, arm64 capture, post-list digest.
        let registry = SequencedRegistry::new(vec![
            None,
            Some("sha256:amd64-manifest"),
            Some("sha256:arm64-manifest"),
            Some("sha256:list-manifest"),
        ]);
        let engine = FakeEngine::new();
        let summary = run_plan(
            &multi_platform_two_tag_plan(),
            MULTI_GUEST_TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(false, true, true),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.pushed, 1);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 2);
        let expected = vec![
            "sha256:amd64-manifest".to_string(),
            "sha256:arm64-manifest".to_string(),
        ];
        assert_eq!(
            *engine.manifest_calls.lock().unwrap(),
            vec![
                ("ghcr.io/o/env:latest".to_string(), expected.clone()),
                ("ghcr.io/o/env:sha-abc1234".to_string(), expected),
            ]
        );
        // One event per image: the list digest, first-push semantics
        // preserved across platforms, platforms listed additively.
        assert_eq!(summary.events.len(), 1);
        let event = &summary.events[0];
        assert!(event.pushed);
        assert_eq!(event.digest.as_deref(), Some("sha256:list-manifest"));
        assert_eq!(event.first_push, Some(true));
        assert_eq!(
            event.platforms,
            Some(vec!["linux/amd64".to_string(), "linux/arm64".to_string()])
        );
    }

    #[test]
    fn multi_platform_push_with_prior_remote_is_not_a_first_push() {
        let registry = SequencedRegistry::new(vec![
            Some("sha256:prior"),
            Some("sha256:amd64-manifest"),
            Some("sha256:arm64-manifest"),
            Some("sha256:list-manifest"),
        ]);
        let engine = FakeEngine::new();
        let summary = run_plan(
            &multi_platform_plan(),
            MULTI_GUEST_TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(false, true, true),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.events[0].first_push, Some(false));
        assert_eq!(engine.manifest_calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn multi_platform_no_push_never_calls_the_manifest_op() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine::new();
        let summary = run_plan(
            &multi_platform_plan(),
            MULTI_GUEST_TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(false, true, false),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 2);
        assert!(engine.manifest_calls.lock().unwrap().is_empty());
        let event = &summary.events[0];
        assert!(!event.pushed);
        // Nothing was pushed, so no first-push claim and no digest.
        assert_eq!(event.first_push, None);
        assert_eq!(event.digest, None);
    }

    #[test]
    fn manifest_list_failure_is_a_per_image_push_error() {
        let registry = SequencedRegistry::new(vec![
            None,
            Some("sha256:amd64-manifest"),
            Some("sha256:arm64-manifest"),
        ]);
        let engine = FakeEngine {
            fail_manifest: true,
            ..FakeEngine::new()
        };
        let summary = run_plan(
            &multi_platform_plan(),
            MULTI_GUEST_TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(false, true, true),
        )
        .unwrap();
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.pushed, 0);
        assert_eq!(summary.events.len(), 1);
        assert_eq!(summary.events[0].error_code.as_deref(), Some("push_failed"));
        assert!(!summary.events[0].pushed);
    }

    #[test]
    fn dry_run_multi_platform_push_calls_no_engine_ops() {
        let registry = FakeRegistry {
            probe_key: None,
            pushed: false,
        };
        let engine = FakeEngine::new();
        let summary = run_plan(
            &multi_platform_plan(),
            MULTI_GUEST_TABLE,
            Some(b"amd64-guest"),
            &registry,
            &engine,
            &opts(true, true, true),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(engine.builds.load(Ordering::SeqCst), 0);
        assert_eq!(engine.pushes.load(Ordering::SeqCst), 0);
        assert!(engine.manifest_calls.lock().unwrap().is_empty());
        assert!(!summary.events[0].pushed);
        assert_eq!(summary.events[0].first_push, None);
        assert_eq!(
            summary.events[0].platforms,
            Some(vec!["linux/amd64".to_string(), "linux/arm64".to_string()])
        );
    }

    #[test]
    fn single_platform_first_push_when_no_prior_remote() {
        // Prior-existence probe finds nothing; the post-push inspect
        // then answers with the pushed digest.
        let registry = SequencedRegistry::new(vec![None, Some("sha256:pushed")]);
        let engine = FakeEngine::new();
        let summary = run_plan(
            &plan(),
            FAKE_GUEST_TABLE,
            Some(FAKE_GUEST),
            &registry,
            &engine,
            &opts(false, true, true),
        )
        .unwrap();
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.events[0].first_push, Some(true));
        assert_eq!(summary.events[0].digest.as_deref(), Some("sha256:pushed"));
        assert!(engine.manifest_calls.lock().unwrap().is_empty());
    }
}
