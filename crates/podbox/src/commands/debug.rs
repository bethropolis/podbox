//! `podbox debug`: a redacted evidence dump for bug reports (spec 14/G3).
//!
//! `doctor` is checks + fixes; `debug` is evidence. It collects labeled
//! sections (versions, cgroup mode, subuid ranges, the resolved config
//! with its origin and `extends` chain, generated unit files, box/unit
//! state, `podman inspect`, the guest socket state, bounded journal
//! tails, the host-exposure summary, terminal-env names, and the last
//! captured error), redacts secrets and the home prefix, and prints them
//! as text, as a schema-1 JSON envelope, or as a `tar.gz` bundle
//! (`--bundle FILE`) written by a small hand-rolled ustar writer below
//! (there is no tar dependency).
//!
//! Redaction here mirrors the `last-error.log` redactor in `main.rs`
//! (that binary-crate helper is private to `main.rs`; the rules are
//! duplicated deliberately rather than shared — see the module docs of
//! `main.rs`). Clipboard contents are never collected.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};

use crate::cli::OutputFormat;
use crate::config::Config;
use crate::process;

/// Section names `--only`/`--skip` accept, in collection order.
pub(crate) const DEBUG_SECTIONS: &[&str] = &[
    "versions",
    "cgroup",
    "subuid",
    "config",
    "units",
    "state",
    "inspect",
    "socket",
    "journal",
    "exposure",
    "env",
    "last-error",
];

const SECTION_CAP: usize = 64 * 1024;
const FILE_CAP: usize = 32 * 1024;
const JOURNAL_CAP: usize = 16 * 1024;

/// Options for [`run_debug`], mirroring the CLI flags.
pub struct DebugOpts {
    pub name: Option<String>,
    pub bundle: Option<PathBuf>,
    pub only: Vec<String>,
    pub skip: Vec<String>,
    pub no_redact_paths: bool,
    pub output: OutputFormat,
    /// The global `--config` path, when the user supplied one.
    pub config_path: Option<PathBuf>,
    pub dry_run: bool,
}

struct Section {
    name: &'static str,
    text: String,
    json: serde_json::Value,
    redacted: bool,
}

struct Resolved {
    config: Option<Config>,
    path: Option<PathBuf>,
    origin: String,
    load_error: Option<String>,
    extends: Vec<String>,
    runtime_name: Option<String>,
}

impl Resolved {
    fn target_name(&self, fallback: &Option<String>) -> Option<String> {
        self.runtime_name.clone().or_else(|| fallback.clone())
    }
}

/// Collect and emit the debug evidence (or, for `NAME == "last"`, just
/// the captured `last-error.log`).
pub fn run_debug(opts: &DebugOpts) -> Result<()> {
    let wanted = section_filter(&opts.only, &opts.skip)?;
    if opts.name.as_deref() == Some("last") && opts.bundle.is_none() {
        return run_last(opts.output, opts.no_redact_paths);
    }

    let resolved = resolve_for_debug(opts.name.as_deref(), opts.config_path.as_deref());
    let name = resolved.target_name(&opts.name);
    let home = dirs::home_dir().map(|path| path.to_string_lossy().into_owned());

    let ctx = DebugCtx {
        name: name.as_deref(),
        resolved: &resolved,
    };
    let mut sections: Vec<Section> = Vec::new();
    let push =
        |sections: &mut Vec<Section>, name: &'static str, pair: (String, serde_json::Value)| {
            sections.push(redact_section(
                name,
                &pair.0,
                pair.1,
                home.as_deref(),
                opts.no_redact_paths,
            ));
        };
    if wanted.contains("versions") {
        push(&mut sections, "versions", versions_section(&ctx));
    }
    if wanted.contains("cgroup") {
        push(&mut sections, "cgroup", cgroup_section(&ctx));
    }
    if wanted.contains("subuid") {
        push(&mut sections, "subuid", subuid_section(&ctx));
    }
    if wanted.contains("config") {
        push(&mut sections, "config", config_section(&ctx));
    }
    if wanted.contains("units") {
        push(&mut sections, "units", units_section(&ctx));
    }
    if wanted.contains("state") {
        push(&mut sections, "state", state_section(&ctx));
    }
    if wanted.contains("inspect") {
        push(&mut sections, "inspect", inspect_section(&ctx));
    }
    if wanted.contains("socket") {
        push(&mut sections, "socket", socket_section(&ctx));
    }
    if wanted.contains("journal") {
        push(&mut sections, "journal", journal_section(&ctx));
    }
    if wanted.contains("exposure") {
        push(&mut sections, "exposure", exposure_section(&ctx));
    }
    if wanted.contains("env") {
        push(&mut sections, "env", env_section(&ctx));
    }
    if wanted.contains("last-error") {
        push(&mut sections, "last-error", last_error_section(&ctx));
    }
    // The inspect text is easiest to keep truthful after the structural
    // redaction pass: regenerate it from the redacted JSON value.
    for section in &mut sections {
        if section.name == "inspect" {
            if let Ok(pretty) = serde_json::to_string_pretty(&section.json) {
                section.text = cap_head(&pretty, SECTION_CAP);
            }
        }
    }

    let redacted: Vec<&str> = sections
        .iter()
        .filter(|section| section.redacted)
        .map(|section| section.name)
        .collect();
    let summary = summary_text(name.as_deref(), &sections, &redacted);

    if let Some(bundle_path) = &opts.bundle {
        if opts.dry_run {
            crate::ui::would(&format!("write debug bundle to {}", bundle_path.display()));
        } else {
            let mut files: Vec<(String, String)> = vec![("debug.txt".into(), summary.clone())];
            for section in &sections {
                files.push((format!("{}.txt", section.name), section.text.clone()));
            }
            // Per-file unit copies bypass the section redaction pass
            // above, so run the same text redactor over them here.
            for (path, content) in unit_files(name.as_deref()) {
                let redacted_content = if opts.no_redact_paths {
                    redact_secrets(&content)
                } else {
                    redact_text(&content, home.as_deref())
                };
                files.push((path, redacted_content));
            }
            write_tar_gz(bundle_path, &files)
                .with_context(|| format!("failed to write bundle '{}'", bundle_path.display()))?;
            if matches!(opts.output, OutputFormat::Text) {
                if !redacted.is_empty() {
                    eprintln!("redacted sections: {}", redacted.join(", "));
                }
                print!("{summary}");
                let file_count = files.len();
                println!("wrote {} ({} files)", bundle_path.display(), file_count);
                return Ok(());
            }
            return print_debug_json(
                name.as_deref(),
                &sections,
                &redacted,
                Some(bundle_path),
                true,
            );
        }
    }

    if matches!(opts.output, OutputFormat::Text) {
        print!("{summary}");
        for section in &sections {
            println!("== {} ==", section.name);
            println!("{}", section.text.trim_end());
            println!();
        }
        Ok(())
    } else {
        print_debug_json(name.as_deref(), &sections, &redacted, None, false)
    }
}

#[allow(clippy::too_many_arguments, reason = "one argument per payload part")]
fn print_debug_json(
    name: Option<&str>,
    sections: &[Section],
    redacted: &[&str],
    bundle: Option<&Path>,
    written: bool,
) -> Result<()> {
    let mut section_map = serde_json::Map::new();
    for section in sections {
        section_map.insert(section.name.to_string(), section.json.clone());
    }
    let mut payload = serde_json::json!({
        "name": name,
        "sections": section_map,
        "redacted": redacted,
    });
    if let Some(bundle) = bundle {
        payload["bundle"] = serde_json::json!(bundle.display().to_string());
        payload["written"] = serde_json::json!(written);
    }
    crate::contract::print_json(payload)
}

fn summary_text(name: Option<&str>, sections: &[Section], redacted: &[&str]) -> String {
    let mut out = format!(
        "podbox debug bundle\ntime: {}\npodbox: {} (build {})\ncontainer: {}\nsections: {}\n",
        crate::history::now_rfc3339(),
        crate::VERSION,
        crate::BUILD_VERSION,
        name.unwrap_or("(none selected)"),
        sections
            .iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
            .join(", "),
    );
    if redacted.is_empty() {
        out.push_str("redacted: (nothing needed redaction)\n");
    } else {
        let _written = writeln!(out, "redacted: {}", redacted.join(", ")); // best effort: writing to an in-memory String cannot fail
    }
    out.push_str(
        "note: env values, secret-looking values, clipboard contents (never collected), \
         and the home path have been redacted unless allowlisted.\n",
    );
    out
}

fn section_filter(only: &[String], skip: &[String]) -> Result<HashSet<String>> {
    let parse = |values: &[String]| -> Result<HashSet<String>> {
        let mut out = HashSet::new();
        for value in values {
            for token in value.split(',') {
                let token = token.trim().to_ascii_lowercase();
                if token.is_empty() {
                    continue;
                }
                if !DEBUG_SECTIONS.contains(&token.as_str()) {
                    anyhow::bail!(
                        "unknown debug section '{token}' (valid: {})",
                        DEBUG_SECTIONS.join(", ")
                    );
                }
                out.insert(token);
            }
        }
        Ok(out)
    };
    let only_set = parse(only)?;
    let skip_set = parse(skip)?;
    let mut wanted: HashSet<String> = DEBUG_SECTIONS.iter().map(|s| (*s).to_string()).collect();
    if !only_set.is_empty() {
        wanted = only_set;
    }
    for name in &skip_set {
        wanted.remove(name);
    }
    Ok(wanted)
}

/// `podbox debug last`: print the captured `last-error.log` (spec
/// 12/E3). Missing file is a clear message, not an error.
fn run_last(output: OutputFormat, no_redact_paths: bool) -> Result<()> {
    let home = dirs::home_dir().map(|path| path.to_string_lossy().into_owned());
    let (path, contents) = last_error_contents();
    let contents = contents.map(|text| {
        if no_redact_paths {
            redact_secrets(&text)
        } else {
            redact_text(&text, home.as_deref())
        }
    });
    match output {
        OutputFormat::Json => crate::contract::print_json(serde_json::json!({
            "last_error": contents,
            "path": path.display().to_string(),
        })),
        _ => {
            match contents {
                Some(text) => print!("{text}"),
                None => eprintln!(
                    "no last-error.log found at {} (it is written when a podbox command fails)",
                    path.display()
                ),
            }
            Ok(())
        }
    }
}

fn last_error_path() -> PathBuf {
    let base = dirs::state_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .map(|home| home.join(".local").join("state"))
            .unwrap_or_else(|| PathBuf::from(".local/state"))
    });
    base.join("podbox").join("last-error.log")
}

fn last_error_contents() -> (PathBuf, Option<String>) {
    let path = last_error_path();
    let contents = std::fs::read_to_string(&path)
        .ok()
        .map(|text| cap_head(&text, SECTION_CAP));
    (path, contents)
}

// ── section collection context ──────────────────────────────────────

struct DebugCtx<'a> {
    name: Option<&'a str>,
    resolved: &'a Resolved,
}

fn run_capture(bin: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let owned: Vec<std::ffi::OsString> = args
        .iter()
        .map(|arg| std::ffi::OsString::from(*arg))
        .collect();
    run_capture_owned(bin, &owned, timeout)
}

fn run_capture_owned(bin: &str, args: &[std::ffi::OsString], timeout: Duration) -> Option<String> {
    let output = process::run_piped_timeout(bin, args, timeout).ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn read_first_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = first_line(&text);
    (!line.is_empty()).then_some(line)
}

fn versions_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let embedded = crate::guest::PODBOX_GUEST.is_some();
    let podman_version = run_capture("podman", &["--version"], Duration::from_secs(5))
        .map(|text| first_line(&text))
        .filter(|line| !line.is_empty());
    let systemd_version = run_capture("systemctl", &["--version"], Duration::from_secs(5))
        .map(|text| first_line(&text))
        .filter(|line| !line.is_empty());
    let kernel = read_first_line(Path::new("/proc/version"));
    let os_name = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|value| value.trim().trim_matches('"').to_string())
        });
    // Guest in the image: OCI labels first, then the running guest's
    // version file (the same probes `doctor` uses).
    let mut guest_label: Option<String> = None;
    let mut protocol_label: Option<String> = None;
    if let Some(config) = &ctx.resolved.config
        && let Ok(labels) = crate::labels::fetch(&config.local_image_tag())
    {
        guest_label = labels.get("podbox.guest_version").cloned();
        protocol_label = labels.get("podbox.protocol_version").cloned();
    }
    let mut guest_running: Option<String> = None;
    if let Some(name) = ctx.name
        && crate::podman::query_state(name).is_ok_and(|state| state.is_running())
    {
        guest_running = run_capture(
            "podman",
            &["exec", name, "cat", "/run/podbox/guest-version"],
            Duration::from_secs(5),
        )
        .map(|text| text.trim().to_string())
        .filter(|line| !line.is_empty());
    }
    let opt = |value: &Option<String>| -> String {
        value.clone().unwrap_or_else(|| "unavailable".to_string())
    };
    let text = format!(
        "podbox: {} (build {})\nembedded guest: {}\nguest in image (label): {}\nguest protocol (label): {}\nguest in running container: {}\npodman: {}\nsystemd: {}\nkernel: {}\nos: {}",
        crate::VERSION,
        crate::BUILD_VERSION,
        if embedded {
            format!("embedded (guest version {})", crate::VERSION)
        } else {
            "not embedded in this build".to_string()
        },
        opt(&guest_label),
        opt(&protocol_label),
        opt(&guest_running),
        opt(&podman_version),
        opt(&systemd_version),
        opt(&kernel),
        opt(&os_name),
    );
    let json = serde_json::json!({
        "podbox": crate::VERSION,
        "podbox_build": crate::BUILD_VERSION,
        "embedded_guest": embedded,
        "guest_in_image": guest_label,
        "guest_protocol_in_image": protocol_label,
        "guest_in_running_container": guest_running,
        "podman": podman_version,
        "systemd": systemd_version,
        "kernel": kernel,
        "os": os_name,
    });
    (text, json)
}

fn cgroup_section(_ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let self_cgroup: Vec<String> = std::fs::read_to_string("/proc/self/cgroup")
        .map(|text| text.lines().take(5).map(str::to_string).collect())
        .unwrap_or_default();
    let v2_root = Path::new("/sys/fs/cgroup");
    let has_controllers = v2_root.join("cgroup.controllers").exists();
    let has_memory = v2_root.join("memory.current").exists();
    let mode = if has_controllers {
        "v2"
    } else if v2_root.exists() {
        "v1/hybrid or restricted"
    } else {
        "unavailable"
    };
    let text = format!(
        "cgroup mode: {mode}\n/sys/fs/cgroup exists: {}\ncgroup.controllers present: {}\nmemory.current present: {}\n/proc/self/cgroup:\n{}",
        v2_root.exists(),
        has_controllers,
        has_memory,
        self_cgroup.join("\n"),
    );
    let json = serde_json::json!({
        "mode": mode,
        "self_cgroup": self_cgroup,
        "sys_fs_cgroup_exists": v2_root.exists(),
        "controllers_present": has_controllers,
        "memory_current_present": has_memory,
    });
    (text, json)
}

fn subuid_section(_ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default();
    let lines_for = |path: &str| -> Vec<String> {
        std::fs::read_to_string(path)
            .map(|text| {
                text.lines()
                    .filter(|line| {
                        !user.is_empty() && line.split(':').next().is_some_and(|name| name == user)
                    })
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let uid = lines_for("/etc/subuid");
    let gid = lines_for("/etc/subgid");
    let uid_text = if uid.is_empty() {
        "(none)".to_string()
    } else {
        uid.join("\n")
    };
    let gid_text = if gid.is_empty() {
        "(none)".to_string()
    } else {
        gid.join("\n")
    };
    let text = format!(
        "user: {}\n/etc/subuid:\n{}\n/etc/subgid:\n{}",
        if user.is_empty() { "(unknown)" } else { &user },
        uid_text,
        gid_text,
    );
    let json = serde_json::json!({"user": user, "subuid": uid, "subgid": gid});
    (text, json)
}

fn config_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let resolved = ctx.resolved;
    let toml_text = resolved
        .config
        .as_ref()
        .and_then(|config| toml::to_string_pretty(config).ok());
    let mut text = format!(
        "origin: {}\npath: {}\nproject_origin (stamped): {}\nproject_root (stamped): {}\nextends chain:\n{}",
        resolved.origin,
        resolved
            .path
            .as_deref()
            .map_or("(none)", |path| path.to_str().unwrap_or("(unprintable)")),
        resolved.config.as_ref().is_some_and(|c| c.project_origin),
        resolved
            .config
            .as_ref()
            .and_then(|c| c.project_root.as_deref())
            .map_or("(none)", |path| path.to_str().unwrap_or("(unprintable)")),
        if resolved.extends.is_empty() {
            "(none)".to_string()
        } else {
            resolved.extends.join("\n")
        },
    );
    if let Some(error) = &resolved.load_error {
        let _written = write!(text, "\nload error: {error}"); // best effort: writing to an in-memory String cannot fail
    }
    match &toml_text {
        Some(toml) => {
            let _written = write!(text, "\n\nresolved config:\n{toml}"); // best effort: writing to an in-memory String cannot fail
        }
        None => text.push_str("\n\nresolved config: unavailable"),
    }
    let json = serde_json::json!({
        "origin": resolved.origin,
        "path": resolved.path.as_deref().map(|p| p.display().to_string()),
        "project_origin": resolved.config.as_ref().map(|c| c.project_origin),
        "project_root": resolved.config.as_ref().and_then(|c| c.project_root.as_deref()).map(|p| p.display().to_string()),
        "extends": resolved.extends,
        "load_error": resolved.load_error,
        "toml": toml_text,
    });
    (text, json)
}

fn unit_names(name: &str) -> Vec<String> {
    [
        format!("{name}.service"),
        format!("{name}-host.service"),
        format!("{name}-compositor.service"),
        format!("{name}-dbus.service"),
        format!("{name}-x11.service"),
        format!("{name}.socket"),
    ]
    .to_vec()
}

fn unit_files(name: Option<&str>) -> Vec<(String, String)> {
    let Some(name) = name else {
        return Vec::new();
    };
    let mut files = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let dirs = [
        dirs::config_dir().map(|dir| dir.join("containers").join("systemd")),
        dirs::config_dir().map(|dir| dir.join("systemd").join("user")),
    ];
    for dir in dirs.into_iter().flatten() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if !file_name.starts_with(name) || !seen.insert(file_name.clone()) {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(entry.path()) {
                files.push((format!("units/{file_name}"), cap_head(&content, FILE_CAP)));
            }
        }
    }
    files.sort();
    files
}

fn units_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let Some(name) = ctx.name else {
        return (
            "no container selected".to_string(),
            serde_json::json!({"files": {}}),
        );
    };
    let files = unit_files(Some(name));
    let mut map = serde_json::Map::new();
    let mut text = String::new();
    for (path, content) in &files {
        let file_name = Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        map.insert(
            file_name.clone(),
            serde_json::Value::String(content.clone()),
        );
        let _written = writeln!(text, "--- {file_name} ---\n{content}"); // best effort: writing to an in-memory String cannot fail
    }
    if text.is_empty() {
        text = format!("no installed unit files found for '{name}'");
    }
    (text, serde_json::json!({"files": map}))
}

fn state_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let Some(name) = ctx.name else {
        return ("no container selected".to_string(), serde_json::json!({}));
    };
    let state = crate::podman::query_state(name)
        .map(|state| state.label().to_string())
        .unwrap_or_else(|_| "unavailable".to_string());
    let installed = crate::quadlet_install::is_installed(name);
    let units = unit_names(name);
    let mut args: Vec<std::ffi::OsString> = vec![
        "--user".into(),
        "show".into(),
        "--property=Id,ActiveState,SubState,NRestarts,MainPID".into(),
    ];
    args.extend(
        units
            .iter()
            .map(|unit| std::ffi::OsString::from(unit.as_str())),
    );
    let show = run_capture_owned("systemctl", &args, Duration::from_secs(5));
    let text = format!(
        "podman state: {}\nquadlet installed: {}\nsystemctl show ({}):\n{}",
        state.clone(),
        installed,
        units.join(" "),
        show.clone().unwrap_or_else(|| "unavailable".to_string()),
    );
    let json = serde_json::json!({
        "podman_state": state,
        "quadlet_installed": installed,
        "systemctl_show": show,
    });
    (text, json)
}

fn inspect_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let Some(name) = ctx.name else {
        return ("no container selected".to_string(), serde_json::Value::Null);
    };
    let captured = run_capture(
        "podman",
        &["inspect", "--type", "container", "--format", "json", name],
        Duration::from_secs(10),
    );
    let value: Option<serde_json::Value> = captured.as_deref().and_then(|text| {
        serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .map(|value| match value {
                serde_json::Value::Array(mut rows) if !rows.is_empty() => rows.remove(0),
                serde_json::Value::Array(_) => serde_json::Value::Null,
                other => other,
            })
    });
    match value {
        Some(value) if !value.is_null() => {
            let text = serde_json::to_string_pretty(&value)
                .map(|pretty| cap_head(&pretty, SECTION_CAP))
                .unwrap_or_else(|_| "unavailable".to_string());
            (text, value)
        }
        _ => (
            format!("podman inspect unavailable for '{name}'"),
            serde_json::Value::Null,
        ),
    }
}

fn socket_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let Some(name) = ctx.name else {
        return ("no container selected".to_string(), serde_json::json!({}));
    };
    let path = crate::protocol::sysutil::xdg_runtime_dir()
        .join("podbox")
        .join(format!("{name}.sock"));
    let metadata = std::fs::metadata(&path).ok();
    let (exists, mode) = match &metadata {
        Some(metadata) => {
            use std::os::unix::fs::PermissionsExt as _;
            (
                true,
                Some(format!("{:o}", metadata.permissions().mode() & 0o777)),
            )
        }
        None => (false, None),
    };
    // Connect probe only: connect and close immediately, send no frames.
    let probe = if !exists {
        "socket does not exist".to_string()
    } else {
        // AF_UNIX connect to a filesystem socket resolves immediately;
        // std has no connect_timeout for UnixStream and none is needed.
        match std::os::unix::net::UnixStream::connect(&path) {
            Ok(_) => "connected (closed immediately, no frames sent)".to_string(),
            Err(err) => format!("connect failed: {err}"),
        }
    };
    let text = format!(
        "path: {}\nexists: {}\nmode: {}\nprobe: {}",
        path.display(),
        exists,
        mode.clone().unwrap_or_else(|| "-".to_string()),
        probe,
    );
    let json = serde_json::json!({
        "path": path.display().to_string(),
        "exists": exists,
        "mode": mode,
        "probe": probe,
    });
    (text, json)
}

fn journal_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let mut map = serde_json::Map::new();
    let mut text = String::new();
    fn add(
        map: &mut serde_json::Map<String, serde_json::Value>,
        text: &mut String,
        label: &str,
        args: &[&str],
    ) {
        let captured = run_capture("journalctl", args, Duration::from_secs(10))
            .map(|body| cap_tail(&body, JOURNAL_CAP));
        if let Some(body) = &captured {
            let _written = writeln!(text, "--- {label} ---\n{body}"); // best effort: writing to an in-memory String cannot fail
        }
        map.insert(
            label.to_string(),
            captured.map_or(serde_json::Value::Null, serde_json::Value::String),
        );
    }
    if let Some(name) = ctx.name {
        for unit in unit_names(name) {
            // The .socket unit rarely logs; the service units carry it.
            if unit.ends_with(".socket") {
                continue;
            }
            add(
                &mut map,
                &mut text,
                &unit,
                &["--user", "-u", &unit, "-n", "50", "--no-pager"],
            );
        }
    } else {
        text.push_str("no container selected\n");
    }
    add(
        &mut map,
        &mut text,
        "events (podbox-host)",
        &[
            "--user",
            "-t",
            crate::commands::events::HOST_EVENT_IDENTIFIER,
            "-n",
            "50",
            "--no-pager",
        ],
    );
    if text.trim().is_empty() {
        text = "no journal entries available".to_string();
    }
    (text, serde_json::Value::Object(map))
}

fn exposure_section(ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let Some(config) = &ctx.resolved.config else {
        return (
            "exposure unavailable (no config loaded)".to_string(),
            serde_json::json!({}),
        );
    };
    let on = |enabled: bool| if enabled { "enabled" } else { "off" };
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("wayland: {}", on(config.integration.wayland)));
    lines.push(format!("x11: {}", on(config.integration.x11)));
    lines.push(format!("audio: {}", on(config.integration.audio)));
    lines.push(format!("gpu: {:?}", config.integration.gpu));
    lines.push(format!(
        "dbus: {}",
        if config.integration.dbus {
            let talk = config.dbus_effective_talk();
            if talk.is_empty() {
                "proxied".to_string()
            } else {
                format!("proxied; talk: {}", talk.join(", "))
            }
        } else {
            "off".to_string()
        }
    ));
    lines.push(format!(
        "clipboard: {}",
        match config.integration.clipboard {
            crate::config::ClipboardAccess::Off => "off",
            crate::config::ClipboardAccess::WriteOnly => "write-only",
            crate::config::ClipboardAccess::Full => "full",
        }
    ));
    lines.push(format!("notify: {}", on(config.integration.notify)));
    lines.push(format!(
        "xdg_open: {}",
        on(config.integration.xdg_open.enabled)
    ));
    lines.push(format!("ssh_agent: {}", on(config.integration.ssh_agent)));
    lines.push(format!("gpg_agent: {}", on(config.integration.gpg_agent)));
    let host_exec = &config.integration.host_exec;
    lines.push(format!("host_exec: {}", on(host_exec.enabled)));
    if let Some(allowlist) = &host_exec.allowlist {
        let mut entries: Vec<_> = allowlist.iter().collect();
        entries.sort_by_key(|(alias, _)| *alias);
        for (alias, entry) in entries {
            let guard = match entry.args_policy() {
                Some(policy) => format!(
                    "args: allow=[{}] deny=[{}]",
                    policy.allow.join(", "),
                    policy.deny.join(", ")
                ),
                None if entry.filter_enabled() => "filter: on".into(),
                None => "filter: off".into(),
            };
            lines.push(format!(
                "  host_exec[{alias}]: {} (shim: {}, {guard})",
                entry.path(),
                if entry.shim_enabled() { "yes" } else { "no" },
            ));
        }
    }
    let hardware = &config.integration.hardware;
    let enabled_hw: Vec<&str> = [
        hardware.joystick.then_some("joystick"),
        hardware.webcam.then_some("webcam"),
        hardware.yubikey.then_some("yubikey"),
        hardware.serial.then_some("serial"),
        hardware.kvm.then_some("kvm"),
        hardware.usb.then_some("usb"),
    ]
    .into_iter()
    .flatten()
    .collect();
    lines.push(format!(
        "hardware presets: {}",
        if enabled_hw.is_empty() {
            "none".to_string()
        } else {
            enabled_hw.join(", ")
        }
    ));
    lines.push(format!(
        "secrets declared: {}",
        config.security.secrets.len()
    ));
    lines.push(format!(
        "network: {} (ports: {})",
        config.network.mode,
        if config.network.ports.is_empty() {
            "none".to_string()
        } else {
            config.network.ports.join(", ")
        }
    ));
    lines.push(format!("home: {}", config.container.home.display()));
    lines.push(format!(
        "extra mounts: {}",
        if config.container.mounts.extra.is_empty() {
            "none".to_string()
        } else {
            config.container.mounts.extra.join(", ")
        }
    ));
    let text = lines.join("\n");
    let host_exec_json = match &config.integration.host_exec.allowlist {
        Some(list) => serde_json::json!({
            "enabled": host_exec.enabled,
            "aliases": list.keys().cloned().collect::<Vec<_>>(),
        }),
        None => serde_json::json!({"enabled": host_exec.enabled, "aliases": []}),
    };
    let json = serde_json::json!({
        "wayland": config.integration.wayland,
        "x11": config.integration.x11,
        "audio": config.integration.audio,
        "notify": config.integration.notify,
        "ssh_agent": config.integration.ssh_agent,
        "gpg_agent": config.integration.gpg_agent,
        "xdg_open": config.integration.xdg_open.enabled,
        "host_exec": host_exec_json,
        "hardware": enabled_hw,
        "secrets_declared": config.security.secrets.len(),
        "network_mode": config.network.mode.to_string(),
        "ports": config.network.ports,
        "extra_mounts": config.container.mounts.extra,
    });
    (text, json)
}

fn env_section(_ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    // Terminal-identity keys by name; values only for the allowlist
    // (TERM, XDG_*, PODBOX_CONTAINER). Everything else is name-only, so
    // no secret value can ride along.
    const CANDIDATES: &[&str] = &[
        "TERM",
        "COLORTERM",
        "TERM_PROGRAM",
        "COLORFGBG",
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "DESKTOP_SESSION",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "SSH_TTY",
        "TMUX",
        "STY",
        "INSIDE_EMACS",
        "VTE_VERSION",
        "KITTY_WINDOW_ID",
        "ALACRITTY_WINDOW_ID",
        "GHOSTTY_RESOURCES_DIR",
        "WEZTERM_PANE",
        "SSH_CONNECTION",
    ];
    let mut present: Vec<String> = Vec::new();
    let mut values = serde_json::Map::new();
    let value_allowed = |key: &str| -> bool {
        key == "TERM" || key == "COLORTERM" || key == "PODBOX_CONTAINER" || key.starts_with("XDG_")
    };
    let mut consider = |key: &str| {
        if present.iter().any(|seen| seen == key) {
            return;
        }
        if let Ok(value) = std::env::var(key) {
            present.push(key.to_string());
            if value_allowed(key) {
                values.insert(key.to_string(), serde_json::Value::String(value));
            }
        }
    };
    for key in CANDIDATES {
        consider(key);
    }
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy().into_owned();
        if key.starts_with("PODBOX_") || key.starts_with("XDG_") {
            consider(&key);
        }
    }
    present.sort();
    let mut lines: Vec<String> = Vec::new();
    for key in &present {
        match values.get(key).and_then(serde_json::Value::as_str) {
            Some(value) => lines.push(format!("{key}={value}")),
            None => lines.push(format!("{key} (present)")),
        }
    }
    let text = if lines.is_empty() {
        "no terminal-identity variables present".to_string()
    } else {
        lines.join("\n")
    };
    let json = serde_json::json!({"present": present, "values": values});
    (text, json)
}

fn last_error_section(_ctx: &DebugCtx<'_>) -> (String, serde_json::Value) {
    let (path, contents) = last_error_contents();
    match contents {
        Some(text) => {
            let json = serde_json::json!({
                "path": path.display().to_string(),
                "contents": text,
            });
            (text, json)
        }
        None => (
            format!("no last-error.log at {}", path.display()),
            serde_json::json!({"path": path.display().to_string(), "contents": null}),
        ),
    }
}

// ── config resolution for debug ─────────────────────────────────────

fn resolve_for_debug(name: Option<&str>, config_hint: Option<&Path>) -> Resolved {
    let (path, origin) = if let Some(hint) = config_hint {
        (
            Some(hint.to_path_buf()),
            format!("explicit --config {}", hint.display()),
        )
    } else if let Some(name) = name {
        match debug_config_path(name) {
            Some(path) => {
                let origin = classify_origin(&path);
                (Some(path), origin)
            }
            None => (None, format!("not found for '{name}'")),
        }
    } else if let Ok(cwd) = std::env::current_dir()
        && let Some(project) = crate::config::project::ProjectLocator::find(&cwd)
    {
        (
            Some(project.path.clone()),
            format!(
                "project {} (root {})",
                project.path.display(),
                project.root.display()
            ),
        )
    } else {
        (None, "no container selected".to_string())
    };
    let Some(path) = path else {
        return Resolved {
            config: None,
            path: None,
            origin,
            load_error: None,
            extends: Vec::new(),
            runtime_name: name.map(str::to_string),
        };
    };
    let is_project = path.file_name().is_some_and(|name| name == ".podbox.toml");
    let loaded = if is_project {
        crate::config::project::load_project_file(&path)
    } else {
        Config::load(&path)
    };
    let extends = extends_chain(&path);
    match loaded {
        Ok(config) => {
            let runtime_name = config.runtime_name().to_string();
            Resolved {
                config: Some(config),
                path: Some(path),
                origin,
                load_error: None,
                extends,
                runtime_name: Some(runtime_name),
            }
        }
        Err(err) => Resolved {
            config: None,
            path: Some(path),
            origin,
            load_error: Some(format!("{err:#}")),
            extends,
            runtime_name: name.map(str::to_string),
        },
    }
}

fn classify_origin(path: &Path) -> String {
    if let Some(config_dir) = dirs::config_dir()
        && path.starts_with(&config_dir)
    {
        return format!("profile {}", path.display());
    }
    if path.file_name().is_some_and(|name| name == ".podbox.toml") {
        let root = path.parent().map_or_else(
            || "(root)".to_string(),
            |parent| parent.display().to_string(),
        );
        return format!("project {} (root {root})", path.display());
    }
    format!("file {}", path.display())
}

fn debug_config_path(name: &str) -> Option<PathBuf> {
    crate::config::find_config_path(name)
        .or_else(|| crate::config::find_by_runtime_or_stem(name))
        .or_else(|| {
            crate::config::project::project_registry_entry(name)
                .map(|entry| PathBuf::from(entry.file))
                .filter(|path| path.is_file())
        })
}

/// Follow `extends` tokens from `path` (builtin:/system:/profile:/path/bare),
/// recording each hop. Mirrors the walker in `config::project`'s risk
/// surface without depending on its internals.
fn extends_chain(path: &Path) -> Vec<String> {
    fn walk(
        path: &Path,
        content: &str,
        chain: &mut Vec<String>,
        visited: &mut HashSet<String>,
        depth: u32,
    ) {
        if depth > 16 {
            return;
        }
        let Ok(value) = toml::from_str::<toml::Value>(content) else {
            return;
        };
        let Some(target) = value
            .get("extends")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|target| !target.is_empty())
        else {
            return;
        };
        let dir = path.parent().unwrap_or(Path::new("."));
        let (label, next) = resolve_extends_target(target, dir);
        chain.push(label.clone());
        if !visited.insert(label) {
            return;
        }
        if let Some((next_path, next_content)) = next {
            walk(&next_path, &next_content, chain, visited, depth + 1);
        }
    }
    let mut chain = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    if let Ok(content) = std::fs::read_to_string(path) {
        let key = path.display().to_string();
        visited.insert(key);
        walk(path, &content, &mut chain, &mut visited, 0);
    }
    chain
}

fn resolve_extends_target(target: &str, dir: &Path) -> (String, Option<(PathBuf, String)>) {
    if let Some(name) = target.strip_prefix("builtin:") {
        let name = name.trim().to_lowercase();
        return match crate::profiles::find_builtin(&name) {
            Some(profile) => (
                format!("extends = \"builtin:{name}\""),
                Some((
                    dir.join(format!("builtin:{name}.toml")),
                    profile.toml.clone(),
                )),
            ),
            None => (format!("extends = \"builtin:{name}\" (unresolved)"), None),
        };
    }
    if let Some(name) = target.strip_prefix("system:") {
        let name = name.trim().to_lowercase();
        return match crate::profiles::find_system(&name) {
            Some(profile) => (
                format!("extends = \"system:{name}\""),
                Some((
                    dir.join(format!("system:{name}.toml")),
                    profile.toml.clone(),
                )),
            ),
            None => (format!("extends = \"system:{name}\" (unresolved)"), None),
        };
    }
    if let Some(name) = target.strip_prefix("profile:") {
        let name = name.trim();
        return match crate::profiles::find(name) {
            Some(profile) => (
                format!("extends = \"profile:{name}\""),
                Some((
                    dir.join(format!("profile:{name}.toml")),
                    profile.toml.clone(),
                )),
            ),
            None => (format!("extends = \"profile:{name}\" (unresolved)"), None),
        };
    }
    let is_path_like = target.starts_with("./")
        || target.starts_with("../")
        || target.starts_with('/')
        || Path::new(target)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        || target.contains('/');
    let candidate = if is_path_like {
        if Path::new(target).is_absolute() {
            PathBuf::from(target)
        } else {
            dir.join(target)
        }
    } else {
        match crate::config::find_config_path(target) {
            Some(path) => path,
            None => return (format!("extends = \"{target}\" (unresolved)"), None),
        }
    };
    match std::fs::read_to_string(&candidate) {
        Ok(content) => (
            format!("extends = \"{}\" ({})", target, candidate.display()),
            Some((candidate, content)),
        ),
        Err(_) => (format!("extends = \"{target}\" (unreadable)"), None),
    }
}

// ── redaction ───────────────────────────────────────────────────────

/// Whether a key names a secret (mirrors the `last-error.log` redactor
/// in `main.rs`): `secret`, `token`, `password`, `api[_-]?key`.
pub(crate) fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "secret", "token", "password", "passwd", "api_key", "api-key", "apikey",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

/// Env keys whose values survive redaction in env dumps / inspect `Env`.
fn env_value_allowed(key: &str) -> bool {
    key == "TERM"
        || key == "COLORTERM"
        || key == "PODBOX_CONTAINER"
        || key.starts_with("XDG_")
        || key.starts_with("PODBOX_")
}

fn redact_section(
    name: &'static str,
    text: &str,
    mut json: serde_json::Value,
    home: Option<&str>,
    no_redact_paths: bool,
) -> Section {
    let redacted_text = if no_redact_paths {
        redact_secrets(text)
    } else {
        redact_text(text, home)
    };
    let text_changed = redacted_text.as_str() != text;
    let json_changed = redact_json_value(&mut json, home.filter(|_| !no_redact_paths));
    Section {
        name,
        text: redacted_text,
        json,
        redacted: text_changed || json_changed,
    }
}

/// Line-wise secret redaction plus the home-prefix collapse. A line
/// naming a secret-ish key with an `=` (or a JSON `"key":` pair) loses
/// the value; `$HOME` becomes `~`. Over-redaction is safe here (the
/// same rule as `last-error.log`).
pub(crate) fn redact_text(text: &str, home: Option<&str>) -> String {
    let joined = text
        .lines()
        .map(redact_secrets_in_line)
        .collect::<Vec<_>>()
        .join("\n");
    match home.filter(|home| !home.is_empty()) {
        Some(home) => joined.replace(home, "~"),
        None => joined,
    }
}

pub(crate) fn redact_secrets(text: &str) -> String {
    text.lines()
        .map(redact_secrets_in_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn redact_secrets_in_line(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let Some(pos) = [
        "secret", "token", "password", "passwd", "api_key", "api-key", "apikey",
    ]
    .iter()
    .filter_map(|key| lower.find(key))
    .min() else {
        return line.to_string();
    };
    // `KEY=value`, `KEY = value`, or `"key": "value"` forms.
    let rest = &line[pos..];
    if let Some(eq) = rest.find('=') {
        return format!("{}=<redacted>", &line[..pos + eq]);
    }
    if let Some(colon) = rest.find(':') {
        let prefix = &line[..pos + colon];
        let trimmed = prefix.trim_end_matches(['"', '\'', ' ']);
        return format!("{trimmed}<redacted>");
    }
    line.to_string()
}

/// Structural redaction for JSON payloads: secret-named keys lose their
/// values, `Env` lists keep only allowlisted values, and string values
/// get the home-prefix collapse. Returns whether anything changed.
fn redact_json_value(value: &mut serde_json::Value, home: Option<&str>) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            let mut changed = false;
            for (key, entry) in map.iter_mut() {
                if key == "Env" {
                    let redacted = redact_env_list(entry);
                    changed |= redacted;
                    continue;
                }
                if is_secret_key(key) {
                    if *entry != serde_json::Value::String("<redacted>".to_string()) {
                        *entry = serde_json::Value::String("<redacted>".to_string());
                        changed = true;
                    }
                    continue;
                }
                changed |= redact_json_value(entry, home);
            }
            changed
        }
        serde_json::Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= redact_json_value(item, home);
            }
            changed
        }
        serde_json::Value::String(text) => match home.filter(|home| !home.is_empty()) {
            Some(home) if text.contains(home) => {
                *text = text.replace(home, "~");
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn redact_env_list(value: &mut serde_json::Value) -> bool {
    let serde_json::Value::Array(entries) = value else {
        return false;
    };
    let mut changed = false;
    for entry in entries.iter_mut() {
        let serde_json::Value::String(text) = entry else {
            continue;
        };
        if let Some((key, _)) = text.split_once('=') {
            if !env_value_allowed(key) {
                let redacted = format!("{key}=<redacted>");
                if *text != redacted {
                    *text = redacted;
                    changed = true;
                }
            }
        }
    }
    changed
}

// ── size capping ────────────────────────────────────────────────────

fn cap_head(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    const MARKER: &str = "\n<truncated>\n";
    let mut end = max.saturating_sub(MARKER.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{MARKER}", &text[..end])
}

fn cap_tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    const MARKER: &str = "<truncated>\n";
    let mut start = text.len() - max.saturating_sub(MARKER.len());
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    format!("{MARKER}{}", &text[start..])
}

// ── minimal ustar tar writer + gzip (no tar crate available) ───────

/// Write `files` (name, text content) as a ustar archive, gzip'd.
/// Names are kept ≤100 bytes (no prefix/name split) — bundle names are
/// short section/unit filenames. Ends with the standard two zero blocks.
fn write_tar_gz(path: &Path, files: &[(String, String)]) -> Result<()> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write as _;

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create '{}'", parent.display()))?;
    }
    let file = std::fs::File::create(path)
        .with_context(|| format!("failed to create bundle '{}'", path.display()))?;
    let mut encoder = GzEncoder::new(std::io::BufWriter::new(file), Compression::default());
    let mtime = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    for (name, content) in files {
        let bytes = content.as_bytes();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        encoder
            .write_all(&tar_header(name, size, mtime))
            .context("failed to write tar header")?;
        encoder
            .write_all(bytes)
            .context("failed to write tar entry")?;
        let padding = (512 - (bytes.len() % 512)) % 512;
        if padding > 0 {
            encoder
                .write_all(&vec![0u8; padding])
                .context("failed to write tar padding")?;
        }
    }
    encoder
        .write_all(&[0u8; 1024])
        .context("failed to write tar terminator")?;
    encoder.finish().context("failed to finish bundle")?;
    Ok(())
}

fn tar_header(name: &str, size: u64, mtime: u64) -> [u8; 512] {
    let mut header = [0u8; 512];
    let name_bytes = name.as_bytes();
    let copied = name_bytes.len().min(100);
    header[..copied].copy_from_slice(&name_bytes[..copied]);
    let put_octal = |header: &mut [u8; 512], offset: usize, width: usize, value: u64| {
        // `width` includes the trailing NUL; GNU tar reads a space too.
        let text = format!("{value:0width$o}", width = width.saturating_sub(1));
        let bytes = text.as_bytes();
        let start = offset + width.saturating_sub(1).saturating_sub(bytes.len());
        header[start..start + bytes.len()].copy_from_slice(bytes);
    };
    put_octal(&mut header, 100, 8, 0o644);
    put_octal(&mut header, 108, 8, 0);
    put_octal(&mut header, 116, 8, 0);
    put_octal(&mut header, 124, 12, size);
    put_octal(&mut header, 136, 12, mtime);
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    put_octal(&mut header, 329, 8, 0);
    put_octal(&mut header, 337, 8, 0);
    // Checksum: the field itself counts as spaces while summing.
    for byte in &mut header[148..156] {
        *byte = b' ';
    }
    let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    let text = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(text.as_bytes());
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_hides_secret_values_and_home() {
        let text = "API_KEY=hunter2\npassword = s3cret\ntoken: abc\nhome is /home/tester/box";
        let out = redact_text(text, Some("/home/tester"));
        assert!(!out.contains("hunter2"), "{out}");
        assert!(!out.contains("s3cret"), "{out}");
        assert!(!out.contains("abc"), "{out}");
        assert!(out.contains("API_KEY=<redacted>"), "{out}");
        assert!(out.contains("home is ~/box"), "{out}");
    }

    #[test]
    fn json_redaction_drops_env_values_except_allowlist() {
        let mut value = serde_json::json!({
            "Env": ["TERM=xterm-256color", "MY_SECRET=1", "PATH=/usr/bin", "/home/tester/bin"],
            "config": {"api_token": "xyz", "home": "/home/tester/x"},
        });
        let changed = redact_json_value(&mut value, Some("/home/tester"));
        assert!(changed);
        let env = value["Env"].as_array().unwrap();
        assert_eq!(env[0], "TERM=xterm-256color");
        assert_eq!(env[1], "MY_SECRET=<redacted>");
        assert_eq!(value["config"]["api_token"], "<redacted>");
        assert_eq!(value["config"]["home"], "~/x");
    }

    #[test]
    fn section_filter_honours_only_and_skip() {
        let wanted = section_filter(&["versions,config".to_string()], &["config".to_string()])
            .expect("valid filter");
        assert!(wanted.contains("versions"));
        assert!(!wanted.contains("config"));
        assert!(!wanted.contains("units"));
        assert!(section_filter(&["nope".to_string()], &[]).is_err());
        let all = section_filter(&[], &[]).expect("default is all");
        assert_eq!(all.len(), DEBUG_SECTIONS.len());
    }

    #[test]
    fn tar_header_checksum_and_layout_are_valid() {
        let header = tar_header("debug.txt", 11, 1_700_000_000);
        assert_eq!(&header[0..9], b"debug.txt");
        assert_eq!(&header[257..263], b"ustar\0");
        assert_eq!(header[156], b'0');
        // Recompute the checksum with the field treated as spaces.
        let mut recomputed: u32 = 0;
        for (index, byte) in header.iter().enumerate() {
            let value = if (148..156).contains(&index) {
                u32::from(b' ')
            } else {
                u32::from(*byte)
            };
            recomputed += value;
        }
        let stored = std::str::from_utf8(&header[148..154]).unwrap();
        let stored: u32 = u32::from_str_radix(stored.trim(), 8).unwrap();
        assert_eq!(stored, recomputed);
    }

    #[test]
    fn caps_stay_on_char_boundaries() {
        let text = "é".repeat(100);
        assert!(cap_head(&text, 50).len() <= 50);
        assert!(cap_tail(&text, 50).len() <= 50 + 13);
        assert!(cap_tail(&text, 50).starts_with("<truncated>"));
    }
}
