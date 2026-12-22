#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Lint tables for the crates that cannot inherit `[workspace.lints]`
//! directly (spec 03/R10): `podbox-protocol` and `podbox-guest` are unsafe-free
//! and forbid unsafe, and Cargo rejects overriding a workspace lint per crate
//! when `workspace = true` is used. Their tables are therefore manual; this
//! test keeps them from drifting away from the root table.
//!
//! If a future Cargo allows per-crate overrides of inherited lints, delete
//! these manual tables and this test together.

use std::collections::BTreeMap;
use std::path::PathBuf;

use toml::Value;

fn load(manifest_path: &str) -> toml::Table {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../")
        .join(manifest_path);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.parse::<toml::Table>()
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn lint_table<'a>(doc: &'a toml::Table, path: &[&str]) -> &'a toml::Table {
    let mut current: &Value = doc
        .get(path[0])
        .unwrap_or_else(|| panic!("missing [{}] in manifest", path.join(".")));
    for key in &path[1..] {
        current = current
            .get(*key)
            .unwrap_or_else(|| panic!("missing [{table}.{key}]", table = path.join(".")));
    }
    current
        .as_table()
        .unwrap_or_else(|| panic!("[{}] is not a table", path.join(".")))
}

/// Normalise a lint table to `lint -> level`, accepting both shorthand
/// (`lint = "allow"`) and the full form (`lint = { level = "warn", priority = -1 }`).
fn levels(table: &toml::Table) -> BTreeMap<String, String> {
    table
        .iter()
        .map(|(lint, value)| {
            let level = match value {
                Value::String(level) => level.clone(),
                Value::Table(config) => config
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("{lint}: table without `level`"))
                    .to_string(),
                other => panic!("{lint}: unexpected lint value {other:?}"),
            };
            (lint.clone(), level)
        })
        .collect()
}

fn workspace_clippy(root: &toml::Table) -> BTreeMap<String, String> {
    levels(lint_table(root, &["workspace", "lints", "clippy"]))
}

fn workspace_rust(root: &toml::Table) -> BTreeMap<String, String> {
    levels(lint_table(root, &["workspace", "lints", "rust"]))
}

fn crate_clippy(doc: &toml::Table) -> BTreeMap<String, String> {
    levels(lint_table(doc, &["lints", "clippy"]))
}

fn crate_rust(doc: &toml::Table) -> BTreeMap<String, String> {
    levels(lint_table(doc, &["lints", "rust"]))
}

/// Root lints re-enabled by spec 03/R10 from the pedantic set. They must not
/// come back as an explicit `allow` in the workspace table: an allow would
/// silently turn them off again because `pedantic = "warn"` is only a base.
const RE_ENABLED: &[&str] = &[
    "needless_pass_by_value",
    "unnecessary_wraps",
    "manual_let_else",
];

#[test]
fn re_enabled_lints_stay_enabled_in_the_workspace_table() {
    let root = load("Cargo.toml");
    let clippy = workspace_clippy(&root);
    for lint in RE_ENABLED {
        assert!(
            !clippy.contains_key(*lint),
            "clippy::{lint} is re-enabled from pedantic; remove any `allow` for it"
        );
    }
    // The contract-relevant lints stay on rather than being relaxed silently.
    for lint in ["unwrap_used", "expect_used", "disallowed_methods"] {
        assert_eq!(
            clippy.get(lint).map(String::as_str),
            Some("warn"),
            "clippy::{lint} must stay warn in the workspace table"
        );
    }
}

#[test]
fn unsafe_code_levels_pin_the_unsafe_free_crates() {
    let root = load("Cargo.toml");
    assert_eq!(
        workspace_rust(&root).get("unsafe_code").map(String::as_str),
        Some("deny"),
        "workspace unsafe_code is deny"
    );
    for (manifest_path, name) in [
        ("crates/podbox-protocol/Cargo.toml", "podbox-protocol"),
        ("crates/podbox-guest/Cargo.toml", "podbox-guest"),
    ] {
        let doc = load(manifest_path);
        assert_eq!(
            crate_rust(&doc).get("unsafe_code").map(String::as_str),
            Some("forbid"),
            "{name} must keep unsafe_code = forbid"
        );
    }
}

/// Lints the root workspace enables for host code that has no meaning in the
/// pure protocol crate: it never prints to a terminal, spawns a process, or
/// has a production panic path (tests are exempt via clippy.toml).
const HOST_ONLY_FOR_PROTOCOL: &[&str] = &[
    "print_stdout",
    "print_stderr",
    "let_underscore_must_use",
    "unwrap_used",
    "expect_used",
    "disallowed_methods",
];

#[test]
fn protocol_lint_table_matches_workspace_minus_host_only_lints() {
    let root = load("Cargo.toml");
    let workspace = workspace_clippy(&root);
    let protocol = crate_clippy(&load("crates/podbox-protocol/Cargo.toml"));

    let expected: BTreeMap<String, String> = workspace
        .iter()
        .filter(|(lint, _)| !HOST_ONLY_FOR_PROTOCOL.contains(&lint.as_str()))
        .map(|(lint, level)| (lint.clone(), level.clone()))
        .collect();
    assert_eq!(
        protocol, expected,
        "podbox-protocol's manual clippy table drifted from [workspace.lints.clippy]; \
         copy the workspace table and drop only the documented host-only lints ({HOST_ONLY_FOR_PROTOCOL:?})"
    );
}

/// Guest's table is intentionally the pedantic base plus the few noise
/// allows it shares with the workspace — it does not inherit the host-only
/// warn lints. Every lint it names must match the workspace level, except
/// the documented divergence below.
const GUEST_DIVERGENCES: &[&str] = &["disallowed_methods"];

#[test]
fn guest_lint_table_matches_workspace_shared_levels() {
    let root = load("Cargo.toml");
    let workspace = workspace_clippy(&root);
    let guest = crate_clippy(&load("crates/podbox-guest/Cargo.toml"));

    assert!(
        guest.contains_key("all") && guest.contains_key("pedantic"),
        "podbox-guest keeps the pedantic base"
    );
    for (lint, level) in &guest {
        let root_level = workspace.get(lint).unwrap_or_else(|| {
            panic!("podbox-guest sets clippy::{lint} which the workspace table does not name")
        });
        if GUEST_DIVERGENCES.contains(&lint.as_str()) {
            assert_eq!(
                level, "allow",
                "the only documented guest divergence is allowing clippy::{lint} \
                 (guest shells out to useradd/sh/shell probes on purpose)"
            );
            assert_eq!(
                root_level, "warn",
                "the workspace still warns on clippy::{lint}"
            );
        } else {
            assert_eq!(
                level, root_level,
                "podbox-guest's clippy::{lint} level drifted from [workspace.lints.clippy]"
            );
        }
    }
}
