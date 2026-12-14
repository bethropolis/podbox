use anyhow::Result;

use podbox::config::{Config, ImageSource};
use podbox::error::PodboxError;

/// Pull a container image and tag it for podbox use.
pub fn run_pull(config: &Config, image: &Option<String>, dry_run: bool) -> Result<()> {
    let image_ref = match image {
        Some(img) => img.clone(),
        None => match config.image.source() {
            ImageSource::Prebuilt { ref_str } => ref_str,
            ImageSource::Build { base } => base,
        },
    };
    if dry_run {
        println!("podman pull {image_ref}");
        println!("podman tag {} {}", image_ref, config.local_image_tag());
        return Ok(());
    }
    let local_tag = config.local_image_tag();
    // O6: coarse progress milestones; the helper gates on tty/env and
    // the pull streams the child's own output, so no intermediate
    // percentages are invented between start and completion.
    podbox::ui::osc_progress(0, "pull");
    println!("Pulling {image_ref}...");
    let status = std::process::Command::new("podman")
        .args(["pull", &image_ref])
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .map_err(|_| PodboxError::PullFailed {
            image: image_ref.clone(),
        })?;
    if !status.success() {
        return Err(PodboxError::PullFailed {
            image: image_ref.clone(),
        }
        .into());
    }
    println!("Tagging {image_ref} as {local_tag}...");
    let tag_status = std::process::Command::new("podman")
        .args(["tag", &image_ref, &local_tag])
        .status()
        .map_err(|_| PodboxError::TagFailed {
            image: image_ref.clone(),
        })?;
    if !tag_status.success() {
        return Err(PodboxError::TagFailed {
            image: image_ref.clone(),
        }
        .into());
    }
    // Only a plain prebuilt pull produces the same artifact as `build`.
    // Custom builds and prebuilt overlays still need their package/guest
    // layers, so they must not leave a lock that claims the work is done.
    if image.is_none()
        && config.image.source().is_prebuilt()
        && !podbox::codegen::containerfile::prebuilt_overlay_needed(config)
    {
        let context_dir = podbox::env::build_context_dir(&config.container.name);
        std::fs::create_dir_all(&context_dir)?;
        let digest = podbox::podman::image_digest(&local_tag)?;
        let base_digest = podbox::podman::image_digest(&image_ref).ok();
        let lock = podbox::lock::LockFile {
            config_checksum: podbox::build::prebuilt_image_cache_key(
                config,
                base_digest.as_deref(),
            ),
            image_digest: digest,
        };
        let lock_path = context_dir.join(".podbox.lock");
        podbox::lock::write(&lock_path, &lock)?;
        println!("Lock file written to {}", lock_path.display());
    }
    podbox::ui::osc_progress(100, "pull");
    Ok(())
}
