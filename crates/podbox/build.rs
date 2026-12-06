use std::path::{Path, PathBuf};
use std::process::Command;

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
        std::fs::write(&dest, "pub static PODBOX_GUEST: Option<&[u8]> = None;")
            .expect("failed to write podbox_guest.rs");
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
        std::fs::write(&dest, "pub static PODBOX_GUEST: Option<&[u8]> = None;")
            .expect("failed to write podbox_guest.rs");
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
fn guest_static_preference() -> Option<bool> {
    match std::env::var("PODBOX_GUEST_STATIC").ok().as_deref() {
        Some("1" | "true" | "yes") => Some(true),
        Some("0" | "false" | "no") => Some(false),
        _ => None,
    }
}

fn embed_guest_from_workspace(dest: &Path) {
    println!("cargo:rerun-if-changed=../podbox-guest/src/");
    println!("cargo:rerun-if-changed=../podbox-guest/Cargo.toml");
    println!("cargo:rerun-if-env-changed=PODBOX_GUEST_STATIC");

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
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let musl_target = match arch.as_str() {
        "aarch64" => "aarch64-unknown-linux-musl",
        _ => "x86_64-unknown-linux-musl",
    };
    let musl_available = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(musl_target));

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
            .join(musl_target)
            .join("release")
            .join("podbox-guest");
        let status = Command::new(&cargo)
            .args([
                "build",
                "--release",
                "--target",
                musl_target,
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

    let size = guest_bytes.len();
    let code = format!(
        r#"
pub static PODBOX_GUEST: Option<&[u8]> = Some({{
    const RAW: &[u8; {size}] = include_bytes!(concat!(env!("OUT_DIR"), "/podbox-guest"));
    RAW
}});
"#,
    );
    std::fs::write(dest, code).expect("failed to write podbox_guest.rs");
}
