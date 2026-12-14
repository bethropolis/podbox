//! Event rendering for publish: ndjson stream and json document.
//!
//! Pure module: build enveloped JSON payloads.

use serde_json::{Value, json};

use crate::contract;
use crate::publish::plan::PlanImage;

/// One image event in the ndjson stream (or element of the json array).
///
/// The fields clients (the podbox-action) read are `key`, `ref`, `tags`,
/// `pushed`, `skipped`, `digest`, `first_push` and `error`; the rest are
/// additive. Exactly one event is emitted per planned image — a
/// multi-platform push reports the manifest-list digest as `digest` and
/// lists the platforms in `platforms`, never one event per platform, so
/// consumers counting rows per image see one row per image.
#[derive(Debug, Clone)]
pub struct ImageEvent {
    pub key: String,
    pub ref_str: String,
    pub tags: Vec<String>,
    pub pushed: bool,
    pub skipped: bool,
    /// Registry digest of what the tags now resolve to (the pushed
    /// image, or the manifest list for multi-platform pushes); on a
    /// skipped image, the digest the remote already had. Absent where
    /// no registry digest is known (built-not-pushed, errors, dry-run).
    pub digest: Option<String>,
    pub build_key: Option<String>,
    pub retagged: Option<Vec<String>>,
    /// `Some(true)` only on a successful push where no image existed at
    /// the probe tag beforehand (GHCR packages start private, so clients
    /// surface visibility setup); absent otherwise.
    pub first_push: Option<bool>,
    /// Planned platforms, present only for multi-platform images.
    pub platforms: Option<Vec<String>>,
    pub error: Option<String>,
    pub error_code: Option<String>,
}

/// `step` event: human progress text for one image.
pub fn step_event(index: usize, total: usize, text: &str) -> Value {
    contract::envelope(json!({
        "event": "step",
        "index": index,
        "total": total,
        "text": text,
    }))
}

/// `image` event.
pub fn image_event(event: &ImageEvent) -> Value {
    let mut payload = serde_json::Map::new();
    payload.insert("event".into(), json!("image"));
    payload.insert("key".into(), json!(&event.key));
    payload.insert("ref".into(), json!(&event.ref_str));
    payload.insert("tags".into(), json!(&event.tags));
    payload.insert("pushed".into(), json!(event.pushed));
    payload.insert("skipped".into(), json!(event.skipped));
    if let Some(d) = &event.digest {
        payload.insert("digest".into(), json!(d));
    }
    if let Some(b) = &event.build_key {
        payload.insert("build_key".into(), json!(b));
    }
    if let Some(r) = &event.retagged {
        payload.insert("retagged".into(), json!(r));
    }
    if let Some(f) = event.first_push {
        payload.insert("first_push".into(), json!(f));
    }
    if let Some(p) = &event.platforms {
        payload.insert("platforms".into(), json!(p));
    }
    if let Some(e) = &event.error {
        payload.insert("error".into(), json!(e));
    }
    if let Some(c) = &event.error_code {
        payload.insert("error_code".into(), json!(c));
    }
    contract::envelope(Value::Object(payload))
}

/// `done` event: terminates the ndjson stream.
pub fn done_event(ok: bool, images: usize, pushed: usize, skipped: usize, failed: usize) -> Value {
    contract::envelope(json!({
        "event": "done",
        "ok": ok,
        "images": images,
        "pushed": pushed,
        "skipped": skipped,
        "failed": failed,
    }))
}

/// `done` document for `--output json` (single document at the end).
pub fn done_document(
    ok: bool,
    images: Vec<Value>,
    pushed: usize,
    skipped: usize,
    failed: usize,
) -> Value {
    contract::envelope(json!({
        "ok": ok,
        "images": images,
        "pushed": pushed,
        "skipped": skipped,
        "failed": failed,
    }))
}

/// Plan entry for `--list --output json`.
pub fn plan_entry(image: &PlanImage) -> Value {
    json!({
        "key": image.key,
        "config": image.config,
        "ref": image.ref_str,
        "tags": image.tags,
        "platforms": image.platforms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> ImageEvent {
        ImageEvent {
            key: "env".into(),
            ref_str: "ghcr.io/o/env".into(),
            tags: vec!["latest".into()],
            pushed: true,
            skipped: false,
            digest: Some("sha256:abc".into()),
            build_key: None,
            retagged: None,
            first_push: Some(true),
            platforms: None,
            error: None,
            error_code: None,
        }
    }

    #[test]
    fn image_event_carries_the_action_contract_fields() {
        // The podbox-action reads key/ref/digest/tags/pushed/skipped/
        // first_push/error; none may be renamed or dropped.
        let v = image_event(&event());
        assert_eq!(v["schema"], json!(1));
        assert_eq!(v["event"], "image");
        assert_eq!(v["key"], "env");
        assert_eq!(v["ref"], "ghcr.io/o/env");
        assert_eq!(v["digest"], "sha256:abc");
        assert_eq!(v["tags"], json!(["latest"]));
        assert_eq!(v["pushed"], json!(true));
        assert_eq!(v["skipped"], json!(false));
        assert_eq!(v["first_push"], json!(true));
        assert!(v.get("error").is_none());
        // Single-platform events stay byte-identical to the pre-wave
        // shape: no `platforms` key.
        assert!(v.get("platforms").is_none());
    }

    #[test]
    fn skipped_event_reports_the_existing_remote_digest() {
        let mut e = event();
        e.pushed = false;
        e.skipped = true;
        e.first_push = None;
        let v = image_event(&e);
        assert_eq!(v["digest"], "sha256:abc");
        assert_eq!(v["skipped"], json!(true));
        // Absent (not false) matches the contract fixture: clients
        // default a missing `first_push` to false.
        assert!(v.get("first_push").is_none());
    }

    #[test]
    fn multi_platform_event_adds_platforms_and_keeps_one_row_per_image() {
        let mut e = event();
        e.platforms = Some(vec!["linux/amd64".into(), "linux/arm64".into()]);
        let v = image_event(&e);
        assert_eq!(v["platforms"], json!(["linux/amd64", "linux/arm64"]));
        assert_eq!(v["digest"], "sha256:abc");
    }

    #[test]
    fn error_event_omits_digest_and_first_push() {
        let mut e = event();
        e.pushed = false;
        e.digest = None;
        e.first_push = None;
        e.error = Some("boom".into());
        e.error_code = Some("build_failed".into());
        let v = image_event(&e);
        assert!(v.get("digest").is_none());
        assert!(v.get("first_push").is_none());
        assert_eq!(v["error"], "boom");
        assert_eq!(v["error_code"], "build_failed");
    }

    #[test]
    fn plan_entry_shape_matches_the_list_contract() {
        let image = PlanImage {
            key: "env".into(),
            config: "envs/env.toml".into(),
            ref_str: "ghcr.io/o/env".into(),
            tags: vec!["latest".into(), "sha-abc1234".into()],
            platforms: vec!["linux/amd64".into(), "linux/arm64".into()],
            lone_podbox_toml: false,
        };
        let v = plan_entry(&image);
        assert_eq!(v["key"], "env");
        assert_eq!(v["config"], "envs/env.toml");
        assert_eq!(v["ref"], "ghcr.io/o/env");
        assert_eq!(v["tags"], json!(["latest", "sha-abc1234"]));
        assert_eq!(v["platforms"], json!(["linux/amd64", "linux/arm64"]));
    }
}
