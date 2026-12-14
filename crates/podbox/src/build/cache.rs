use crate::lock::LockFile;

/// Why a local image is or is not a valid cache hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCacheState {
    NoLock,
    RecipeChanged,
    ImageMissing,
    ImageChanged,
    Hit,
}

impl ImageCacheState {
    /// Whether the cached image can be reused without rebuilding.
    pub fn is_hit(self) -> bool {
        matches!(self, Self::Hit)
    }
}

/// The one image-build decision (spec 13/SM11), shared by the local
/// build (`build.rs`) and the prebuilt pull (`prebuilt.rs`): both used
/// to open-code the same "`--rebuild` or cache miss decides" shape.
/// `prebuilt_overlay` in [`BuildPlan::decide`] is `None` for a local
/// build and `Some(needed)` for the prebuilt path, where `needed` is
/// `codegen::containerfile::prebuilt_overlay_needed` — the exact
/// predicate `generate_prebuilt_overlay` returns `None` on, so the
/// plan cannot disagree with the overlay/tag branch that executes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildPlan {
    /// Cache hit and not `--rebuild`: reuse the local image, done.
    Cached,
    /// Build the image locally from the rendered Containerfile.
    BuildLocal,
    /// Pull the prebuilt image and layer the overlay build on top.
    PullAndOverlay,
    /// Pull the prebuilt image and tag it as the local image.
    PullAndTag,
}

impl BuildPlan {
    /// Decide from the rebuild flag, a precomputed cache hit (callers
    /// only classify when not rebuilding, preserving the lazy lock
    /// read/digest probes), and the build mode (see enum docs).
    pub fn decide(rebuild: bool, cache_hit: bool, prebuilt_overlay: Option<bool>) -> Self {
        if !rebuild && cache_hit {
            return Self::Cached;
        }
        match prebuilt_overlay {
            None => Self::BuildLocal,
            Some(true) => Self::PullAndOverlay,
            Some(false) => Self::PullAndTag,
        }
    }
}

/// Classify a cache candidate from the lock, current recipe key, and the
/// digest podman currently reports for the local image tag.
pub fn classify_image_cache(
    lock: Option<&LockFile>,
    recipe_key: &str,
    current_image_digest: Option<&str>,
) -> ImageCacheState {
    let Some(lock) = lock else {
        return ImageCacheState::NoLock;
    };
    if lock.config_checksum != recipe_key {
        return ImageCacheState::RecipeChanged;
    }
    let Some(current_image_digest) = current_image_digest.filter(|digest| !digest.is_empty())
    else {
        return ImageCacheState::ImageMissing;
    };
    if lock.image_digest != current_image_digest {
        return ImageCacheState::ImageChanged;
    }
    ImageCacheState::Hit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(key: &str, digest: &str) -> LockFile {
        LockFile {
            config_checksum: key.into(),
            image_digest: digest.into(),
        }
    }

    #[test]
    fn classifies_every_cache_outcome() {
        assert_eq!(
            classify_image_cache(None, "key", Some("digest")),
            ImageCacheState::NoLock
        );
        assert_eq!(
            classify_image_cache(Some(&lock("old", "digest")), "key", Some("digest")),
            ImageCacheState::RecipeChanged
        );
        assert_eq!(
            classify_image_cache(Some(&lock("key", "digest")), "key", None),
            ImageCacheState::ImageMissing
        );
        assert_eq!(
            classify_image_cache(Some(&lock("key", "digest")), "key", Some("other")),
            ImageCacheState::ImageChanged
        );
        assert_eq!(
            classify_image_cache(Some(&lock("key", "digest")), "key", Some("digest")),
            ImageCacheState::Hit
        );
    }

    /// SM11 decision table: cache hit wins unless rebuilding; the mode
    /// (local vs prebuilt±overlay) decides what a miss means.
    #[test]
    fn build_plan_decide_table() {
        let cases: Vec<(bool, bool, Option<bool>, BuildPlan)> = vec![
            // Hit + no rebuild ⇒ cached, in every mode.
            (false, true, None, BuildPlan::Cached),
            (false, true, Some(true), BuildPlan::Cached),
            (false, true, Some(false), BuildPlan::Cached),
            // Rebuild beats a hit.
            (true, true, None, BuildPlan::BuildLocal),
            (true, true, Some(true), BuildPlan::PullAndOverlay),
            (true, true, Some(false), BuildPlan::PullAndTag),
            // Miss ⇒ mode decides.
            (false, false, None, BuildPlan::BuildLocal),
            (false, false, Some(true), BuildPlan::PullAndOverlay),
            (false, false, Some(false), BuildPlan::PullAndTag),
            (true, false, None, BuildPlan::BuildLocal),
        ];
        for (rebuild, hit, overlay, want) in cases {
            assert_eq!(
                BuildPlan::decide(rebuild, hit, overlay),
                want,
                "rebuild={rebuild} hit={hit} overlay={overlay:?}"
            );
        }
    }
}
