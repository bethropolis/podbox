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
}
