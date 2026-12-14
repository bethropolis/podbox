//! Build scripts panic on setup failure by design (cargo surfaces the
//! failure message); the workspace unwrap/expect/command lints would
//! only obscure that, so they are allowed here.
#![allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Arches requestable with a bare `PODBOX_GUEST_<ARCH>` file override (no
/// `PODBOX_GUEST_ARCHES` entry needed). Any other arch must be listed in
/// `PODBOX_GUEST_ARCHES` to be embedded.
const OVERRIDABLE_ARCHES: [&str; 2] = ["x86_64", "aarch64"];

fn main() {
    let build = std::env::var("PODBOX_VERSION")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(git_describe)
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION not set"));
    println!("cargo:rustc-env=PODBOX_BUILD={build}");

    // The version tracks git state, which cargo never watches on its own —
    // and the guest-only directives below override the default file watching.
    // Without these, the version string freezes at whatever commit first
    // built this target dir. Paths are package-relative (crates/podbox/).
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/heads");
    println!("cargo:rerun-if-changed=../../.git/packed-refs");

    // The guest daemon is a Linux binary: embedding it into a wasm build is
    // meaningless (and `cargo build -p podbox-guest` would target wasm).
    // Emit the same `None` stub the crates.io path uses.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("podbox_guest.rs");
        write_none_guest(&dest);
        println!("cargo:rustc-env=PODBOX_GUEST_KIND=none");
        return;
    }

    embed_guest();
}

fn git_describe() -> Option<String> {
    let output = Command::new("git")
        .args(["describe", "--tags", "--always", "--dirty=-dirty"])
        .output()
        .ok()?;
    if output.status.success() {
        String::from_utf8(output.stdout)
            .ok()
            .map(|s| s.trim().to_string())
    } else {
        None
    }
}

/// Emit the empty guest stub: the wasm32 and crates.io paths. The table is
/// empty alongside `PODBOX_GUEST = None`, so every lookup misses exactly as
/// before multi-arch embedding existed.
fn write_none_guest(dest: &Path) {
    let code = r#"
/// Embedded `podbox-guest` binary for the host architecture, or `None`
/// in wasm and crates.io builds (custom image builds unsupported there).
pub static PODBOX_GUEST: Option<&[u8]> = None;

/// Every embedded guest binary, keyed by Rust target arch. Empty in wasm
/// and crates.io builds, where [`PODBOX_GUEST`] is also `None`.
pub static PODBOX_GUEST_TABLE: &[(&str, &[u8])] = &[];
"#;
    std::fs::write(dest, code).expect("failed to write podbox_guest.rs");
}

fn embed_guest() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let dest = out_dir.join("podbox_guest.rs");

    // The guest source only exists when building from the workspace (dev,
    // goreleaser, source checkout). The crates.io package ships `podbox-cli`
    // alone, so the workspace sibling is absent and custom image builds are
    // unsupported — the crate can only manage prebuilt images.
    let workspace_manifest = Path::new("../podbox-guest/Cargo.toml");
    if workspace_manifest.exists() {
        embed_guest_from_workspace(&dest);
    } else {
        write_none_guest(&dest);
        println!("cargo:rustc-env=PODBOX_GUEST_KIND=none");
        println!(
            "cargo:warning=no podbox-guest workspace found; custom image builds unsupported (prebuilt images only)"
        );
    }
}

/// `PODBOX_GUEST_STATIC` selects the embedded guest flavour:
///
/// - `1` (or `true`) requires a static musl guest and fails when the target
///   is missing instead of silently falling back;
/// - `0` (or `false`) forces the host target (dynamic on glibc);
/// - unset keeps the release behaviour: prefer musl when it is installed.
///
/// This preference governs the host-arch entry only. Extra arches requested
/// via `PODBOX_GUEST_ARCHES` are always musl builds (or direct file
/// overrides), since their purpose is guests for foreign-arch containers.
fn guest_static_preference() -> Option<bool> {
    match std::env::var("PODBOX_GUEST_STATIC").ok().as_deref() {
        Some("1" | "true" | "yes") => Some(true),
        Some("0" | "false" | "no") => Some(false),
        _ => None,
    }
}

/// Host arch as cargo reports it (`x86_64`, `aarch64`, ...).
fn host_arch() -> String {
    std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default()
}

/// Musl target triple for a Rust target arch.
fn musl_target_for(arch: &str) -> String {
    format!("{arch}-unknown-linux-musl")
}

/// Targets `rustup` reports as installed; empty when rustup is unavailable
/// or fails (callers treat that as "nothing installed", as before).
fn installed_rustup_targets() -> Vec<String> {
    Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Env var holding a direct guest-binary file override for `arch`:
/// `PODBOX_GUEST_X86_64`, `PODBOX_GUEST_AARCH64`, ...
fn override_env_name(arch: &str) -> String {
    format!("PODBOX_GUEST_{}", arch.to_ascii_uppercase())
}

/// Arch names usable in file names and generated identifiers: lowercase
/// alphanumerics and underscores, non-empty (`x86_64`, `aarch64`, ...).
fn valid_arch_name(arch: &str) -> bool {
    !arch.is_empty()
        && arch
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Identifier-safe constant name for an arch's generated static.
fn const_name_for_arch(arch: &str) -> String {
    let upper: String = arch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("GUEST_{upper}")
}

/// Non-host arches to embed beyond the host entry.
///
/// Requests come from `PODBOX_GUEST_ARCHES="x86_64,aarch64"` and from any
/// set `PODBOX_GUEST_<ARCH>` override for the known [`OVERRIDABLE_ARCHES`]
/// (an override alone is enough to request its arch). The host arch is
/// never returned: its entry is built by the legacy path. Unset env keeps
/// today's host-arch-only behaviour.
fn requested_extra_arches(host: &str) -> Vec<String> {
    let mut arches: Vec<String> = Vec::new();
    if let Ok(raw) = std::env::var("PODBOX_GUEST_ARCHES") {
        for part in raw.split(',') {
            let arch = part.trim().to_ascii_lowercase();
            if arch.is_empty() {
                continue;
            }
            if !valid_arch_name(&arch) {
                println!(
                    "cargo:warning=ignoring PODBOX_GUEST_ARCHES entry '{arch}': not a valid arch name"
                );
                continue;
            }
            if arch != host && !arches.contains(&arch) {
                arches.push(arch);
            }
        }
    }
    for arch in OVERRIDABLE_ARCHES {
        if arch == host || arches.iter().any(|a| a == arch) {
            continue;
        }
        let overridden = std::env::var(override_env_name(arch)).is_ok_and(|v| !v.trim().is_empty());
        if overridden {
            arches.push(arch.to_string());
        }
    }
    arches
}

/// Guest bytes for a non-host arch, or `None` (with a warning) when the
/// arch cannot be satisfied. Never fails the host build: a missing musl
/// target, a failed nested build or an unreadable override all degrade to
/// "arch not embedded" and the caller simply omits its table entry.
///
/// Resolution order: `PODBOX_GUEST_<ARCH>` file override first (relative
/// paths resolve from this package's directory, as for any build-script
/// file access), otherwise a nested musl `podbox-guest` build when the
/// target is installed via rustup.
fn extra_guest_bytes(arch: &str, guest_target: &Path, installed: &[String]) -> Option<Vec<u8>> {
    if let Ok(path) = std::env::var(override_env_name(arch)) {
        let path = path.trim();
        if !path.is_empty() {
            println!("cargo:rerun-if-changed={path}");
            return match std::fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    println!(
                        "cargo:warning={} points at '{path}' which could not be read ({e}); skipping {arch} guest",
                        override_env_name(arch)
                    );
                    None
                }
            };
        }
    }

    let target = musl_target_for(arch);
    if !installed.iter().any(|t| t == &target) {
        println!(
            "cargo:warning=PODBOX_GUEST_ARCHES includes {arch} but {target} is not installed; skipping {arch} guest (run `rustup target add {target}` to embed it)"
        );
        return None;
    }

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let built = guest_target
        .join(&target)
        .join("release")
        .join("podbox-guest");
    let status = Command::new(&cargo)
        .args([
            "build",
            "--release",
            "--target",
            &target,
            "-p",
            "podbox-guest",
            "--target-dir",
        ])
        .arg(guest_target)
        .status();
    match status {
        Ok(s) if s.success() => match std::fs::read(&built) {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                println!(
                    "cargo:warning=skipping {arch} guest: built binary '{}' could not be read ({e})",
                    built.display()
                );
                None
            }
        },
        Ok(s) => {
            println!(
                "cargo:warning=skipping {arch} guest: podbox-guest build for {target} failed ({s})"
            );
            None
        }
        Err(e) => {
            println!(
                "cargo:warning=skipping {arch} guest: could not launch cargo build for {target} ({e})"
            );
            None
        }
    }
}

fn embed_guest_from_workspace(dest: &Path) {
    println!("cargo:rerun-if-changed=../podbox-guest/src/");
    println!("cargo:rerun-if-changed=../podbox-guest/Cargo.toml");
    println!("cargo:rerun-if-env-changed=PODBOX_GUEST_STATIC");
    println!("cargo:rerun-if-env-changed=PODBOX_GUEST_ARCHES");
    for arch in OVERRIDABLE_ARCHES {
        println!("cargo:rerun-if-env-changed={}", override_env_name(arch));
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_root = manifest_dir
        .parent()
        .expect("CARGO_MANIFEST_DIR has no parent")
        .parent()
        .expect("crates/podbox should have a grandparent workspace root");
    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                workspace_root.join(path)
            }
        })
        .unwrap_or_else(|| workspace_root.join("target"));
    let guest_target = target_root.join("guest-build");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // Prefer a fully static musl build so the embedded guest works in any
    // container regardless of libc. Fall back to the host default target if
    // the musl target isn't installed.
    let arch = host_arch();
    let installed = installed_rustup_targets();
    let musl_target = musl_target_for(if arch == "aarch64" {
        "aarch64"
    } else {
        "x86_64"
    });
    let musl_available = installed.iter().any(|t| t == &musl_target);

    let use_musl = match guest_static_preference() {
        Some(true) if !musl_available => panic!(
            "PODBOX_GUEST_STATIC=1 but {musl_target} is not installed; \
             run `rustup target add {musl_target}`"
        ),
        Some(forced) => forced,
        None => musl_available,
    };

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let (guest_path, target_label) = if use_musl {
        let path = guest_target
            .join(&musl_target)
            .join("release")
            .join("podbox-guest");
        let status = Command::new(&cargo)
            .args([
                "build",
                "--release",
                "--target",
                &musl_target,
                "-p",
                "podbox-guest",
                "--target-dir",
            ])
            .arg(&guest_target)
            .status()
            .expect("Failed to launch cargo build for podbox-guest");
        assert!(status.success(), "podbox-guest musl build failed");
        (path, "musl / static")
    } else {
        let path = guest_target.join("release").join("podbox-guest");
        let status = Command::new(&cargo)
            .args(["build", "--release", "-p", "podbox-guest", "--target-dir"])
            .arg(&guest_target)
            .status()
            .expect("Failed to launch cargo build for podbox-guest");
        assert!(status.success(), "podbox-guest build failed");
        (path, "dynamic")
    };

    println!("cargo:warning=podbox-guest binary built ({target_label})");
    println!(
        "cargo:rustc-env=PODBOX_GUEST_KIND={}",
        if target_label == "musl / static" {
            "static"
        } else {
            "dynamic"
        }
    );

    let guest_bytes = std::fs::read(&guest_path).expect("failed to read podbox-guest binary");

    std::fs::write(out_dir.join("podbox-guest"), &guest_bytes)
        .expect("failed to copy podbox-guest to OUT_DIR");

    // Host entry first (unchanged file name and `PODBOX_GUEST` wiring),
    // then one entry per requested extra arch. Extra bytes are stored
    // uncompressed: `flate2` is a `cli`-feature dep, while this module is
    // compiled unconditionally (including wasm32), so decompressing at
    // lookup would need cfg-gating the whole accessor. One extra guest
    // costs roughly its binary size (~1.3 MB) in the host binary.
    let host_const = const_name_for_arch(&arch);
    let size = guest_bytes.len();
    let mut table_entries = vec![format!("    ({arch:?}, {host_const}),")];

    for extra_arch in requested_extra_arches(&arch) {
        if let Some(bytes) = extra_guest_bytes(&extra_arch, &guest_target, &installed) {
            let file_name = format!("podbox-guest-{extra_arch}");
            std::fs::write(out_dir.join(&file_name), &bytes)
                .expect("failed to copy extra-arch podbox-guest to OUT_DIR");
            println!(
                "cargo:warning=podbox-guest embedded for {extra_arch} ({} bytes)",
                bytes.len()
            );
            table_entries.push(format!(
                r#"    ({extra_arch:?}, include_bytes!(concat!(env!("OUT_DIR"), "/{file_name}"))),"#
            ));
        }
    }

    let table = table_entries.join("\n");
    let code = format!(
        r#"
/// Embedded `podbox-guest` binary for the host architecture.
static {host_const}: &[u8; {size}] = include_bytes!(concat!(env!("OUT_DIR"), "/podbox-guest"));

/// Embedded `podbox-guest` binary for the host architecture, or `None`
/// in wasm and crates.io builds. `crate::guest::guest_for_arch` resolves
/// the other embedded arches.
pub static PODBOX_GUEST: Option<&[u8]> = Some({host_const});

/// Every embedded guest binary, keyed by Rust target arch (`x86_64`,
/// `aarch64`, ...). The host arch is always present when [`PODBOX_GUEST`]
/// is `Some`; extra arches come from `PODBOX_GUEST_ARCHES` /
/// `PODBOX_GUEST_<ARCH>` at build time. Empty in wasm and crates.io builds.
pub static PODBOX_GUEST_TABLE: &[(&str, &[u8])] = &[
{table}
];
"#,
    );
    std::fs::write(dest, code).expect("failed to write podbox_guest.rs");
}
