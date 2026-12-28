#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Project-local trust gate, registry and local overrides (spec 08
//! D2/D3/D6), exercised through the real binary in a `Sandbox`.
//!
//! The stub podman exits 0 for everything; the assertions that matter
//! here are the gate's refusals (exit 2, `project_untrusted`), the dry-run
//! exemption, trust recording (mode `0600`), surface-change re-refusal,
//! and the registry-driven `list`/named lookup.

mod sandbox;

use std::path::PathBuf;

use sandbox::{Sandbox, text};

fn write_project(sb: &Sandbox, tail: &str) -> (PathBuf, PathBuf) {
    let dir = sb.root.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let home = sb.root.join("boxed-home");
    let content = format!(
        "[image]\nbase = \"fedora:44\"\nname = \"projbox\"\n\n\
         [container]\nname = \"projbox\"\nhome = \"{}\"\nmemory = \"2G\"\n{tail}",
        home.display()
    );
    let file = dir.join(".podbox.toml");
    std::fs::write(&file, content).unwrap();
    (dir, file)
}

fn trust_file(sb: &Sandbox) -> PathBuf {
    sb.root.join("state/podbox/trust.json")
}

#[test]
fn untrusted_project_build_and_enter_are_refused() {
    let sb = Sandbox::new("untrusted");
    let (dir, _) = write_project(&sb, "");

    let out = sb.run_in(&dir, &["build", "--output", "ndjson"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("project_untrusted"),
        "expected the typed code: {}",
        text(&out)
    );
    assert!(
        sb.mutating_podman_calls().is_empty(),
        "refusal must happen before any mutating podman call: {:?}",
        sb.podman_calls()
    );

    let out = sb.run_in(&dir, &["enter"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("not trusted"), "{}", text(&out));
}

#[test]
fn dry_run_is_allowed_untrusted_and_writes_nothing() {
    let sb = Sandbox::new("dry-untrusted");
    let (dir, _) = write_project(&sb, "");

    let out = sb.run_in(&dir, &["--dry-run", "enable"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Volume="),
        "dry enable should print the generated unit: {}",
        text(&out)
    );
    assert!(!trust_file(&sb).exists(), "a dry run must not record trust");
}

#[test]
fn trust_then_proceeds_and_surface_change_rerefuses() {
    let sb = Sandbox::new("trust-flow");
    let (dir, file) = write_project(&sb, "");

    let out = sb.run_in(&dir, &["trust"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(trust_file(&sb).is_file(), "trust store was not written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(trust_file(&sb))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "trust store must be private");
    }

    // After trust the gate passes (the build itself may proceed with the
    // stub podman or stop at a missing guest binary — either way it is
    // no longer the trust refusal).
    let out = sb.run_in(&dir, &["build", "--output", "ndjson"]);
    assert!(
        !text(&out).contains("project_untrusted"),
        "trusted project must pass the gate: {}",
        text(&out)
    );

    // Adding a host mount changes the risk surface: refused again.
    let mut edited = std::fs::read_to_string(&file).unwrap();
    edited.push_str("\n[container.mounts]\nextra = [\"/tmp:/tmp:ro\"]\n");
    std::fs::write(&file, edited).unwrap();
    let out = sb.run_in(&dir, &["build", "--output", "ndjson"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("project_untrusted"), "{}", text(&out));
}

#[test]
fn env_trust_all_proceeds_without_recording() {
    let sb = Sandbox::new("trust-env");
    let (dir, _) = write_project(&sb, "");

    let out = sb.run_env_in(
        &dir,
        &["build", "--output", "ndjson"],
        &[("PODBOX_TRUST", "all")],
    );
    assert!(
        !text(&out).contains("project_untrusted"),
        "PODBOX_TRUST=all must pass the gate: {}",
        text(&out)
    );
    assert!(
        !trust_file(&sb).exists(),
        "env trust is session-only and must record nothing"
    );

    let out = sb.run_env_in(
        &dir,
        &["build", "--output", "ndjson"],
        &[("PODBOX_TRUST", "none")],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}

#[test]
fn registry_lists_project_boxes_and_marks_orphaned() {
    let sb = Sandbox::new("registry");
    let (dir, file) = write_project(&sb, "");
    // Seed the registry the way `record_project` writes it, but inside the
    // sandbox state dir (the in-process API would resolve the real one).
    let registry_file = sb.root.join("state/podbox/projects/projbox.json");
    std::fs::create_dir_all(registry_file.parent().unwrap()).unwrap();
    std::fs::write(
        &registry_file,
        serde_json::json!({
            "root": std::fs::canonicalize(&dir).unwrap(),
            "file": std::fs::canonicalize(&file).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let entry = |out: &std::process::Output| -> serde_json::Value {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let doc: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("list --output json must be JSON ({e}): {stdout}"));
        doc["containers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "projbox")
            .cloned()
            .unwrap_or_else(|| panic!("projbox missing from list: {stdout}"))
    };

    let out = sb.run(&["list", "--output", "json"]);
    assert!(out.status.success(), "{}", text(&out));
    let found = entry(&out);
    assert_eq!(found["project"]["orphaned"], false, "{found}");
    assert!(
        found["project"]["root"]
            .as_str()
            .unwrap()
            .ends_with("project"),
        "{found}"
    );

    // Named lookup from elsewhere resolves through the registry, and the
    // same-path project mount shows up in the generated unit.
    let out = sb.run(&["-C", "projbox", "--dry-run", "enable"]);
    assert!(out.status.success(), "{}", text(&out));
    let canonical_dir = std::fs::canonicalize(&dir).unwrap();
    assert!(
        text(&out).contains(&format!(
            "Volume={}:{}",
            canonical_dir.display(),
            canonical_dir.display()
        )),
        "same-path project mount missing from the unit: {}",
        text(&out)
    );

    // Move the project away: the row stays, marked orphaned.
    let moved = sb.root.join("moved-away");
    std::fs::rename(&dir, &moved).unwrap();
    let out = sb.run(&["list", "--output", "json"]);
    let found = entry(&out);
    assert_eq!(found["project"]["orphaned"], true, "{found}");
}

#[test]
fn local_override_wins_over_project_file() {
    let sb = Sandbox::new("local-override");
    let (dir, _) = write_project(&sb, "");
    std::fs::write(
        dir.join(".podbox.local.toml"),
        "[container]\nmemory = \"6G\"\n",
    )
    .unwrap();

    let out = sb.run_in(&dir, &["config", "get", "container.memory"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("6G"),
        "local override must win: {}",
        text(&out)
    );
}

#[test]
fn doctor_fix_requires_project_trust() {
    let sb = Sandbox::new("doctor-trust");
    let (dir, _) = write_project(&sb, "");

    let out = sb.run_in(&dir, &["doctor", "--fix", "--yes"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("not trusted"),
        "expected the trust refusal: {}",
        text(&out)
    );
    assert!(
        sb.mutating_podman_calls().is_empty(),
        "an untrusted project must not reach host-mutating fixes: {:?}",
        sb.podman_calls()
    );
}

#[test]
fn doctor_fix_repairs_bare_memory_before_requiring_project_trust() {
    let sb = Sandbox::new("doctor-bare-memory");
    let (dir, file) = write_project(&sb, "");
    let content = std::fs::read_to_string(&file)
        .unwrap()
        .replace("memory = \"2G\"", "memory = \"2\"");
    std::fs::write(&file, content).unwrap();
    // Seed the project registry so the named lookup can find the broken
    // `.podbox.toml` before it parses.
    let registry_file = sb.root.join("state/podbox/projects/projbox.json");
    std::fs::create_dir_all(registry_file.parent().unwrap()).unwrap();
    std::fs::write(
        &registry_file,
        serde_json::json!({
            "root": std::fs::canonicalize(&dir).unwrap(),
            "file": std::fs::canonicalize(&file).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let out = sb.run_in(&dir, &["doctor", "projbox", "--fix", "--yes"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("not trusted"),
        "trust must be required after the raw config repair: {}",
        text(&out)
    );
    let repaired = std::fs::read_to_string(&file).unwrap();
    assert!(
        repaired.contains("memory = \"2G\""),
        "bare memory should be repaired first: {repaired}"
    );
    assert!(
        sb.mutating_podman_calls().is_empty(),
        "the trust refusal must happen before host-mutating fixes: {:?}",
        sb.podman_calls()
    );
}
