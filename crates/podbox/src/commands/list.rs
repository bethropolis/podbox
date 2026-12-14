//! `podbox list`: managed-container table with status, autostart and
//! active-context columns (JSON and human forms).
//!
//! Extracted verbatim from `commands/definition.rs`; re-exported from
//! `definition` so `commands::definition::run_list` keeps resolving.

use std::fmt::Write as _;

use anyhow::Result;
use owo_colors::{OwoColorize, Stream};

use podbox::cli::OutputFormat;
use podbox::config;
use podbox::podman::ContainerState;

/// List all podbox-managed containers with status, autostart, and active context.
///
/// Display names are runtime names (`container.name`), matching `status`,
/// units, and exports. The file stem is only the lookup key for `-C` and
/// may differ; unloadable configs fall back to their stem so they stay
/// visible instead of vanishing.
pub fn run_list(output: OutputFormat, with_stats: bool) -> Result<()> {
    if matches!(output, OutputFormat::Ndjson) {
        return Err(podbox::contract::bail_ndjson("list"));
    }
    let configs = config::list_configs();
    // Scanning definitions for display only: a parse warning (an extra
    // history key, a revived D-Bus intent) is not what `list` outputs.
    // `podbox doctor` / `config validate` are the advisory surfaces.
    config::set_parse_warnings_quiet(true);
    let active_inner = config::read_active_context().and_then(|stem| {
        config::find_config_path(&stem)
            .and_then(|path| config::Config::load(&path).ok())
            .map(|cfg| cfg.container.name)
    });

    // Load every definition once, then batch the state lookup: one
    // `podman ps` for all boxes instead of one inspect (plus systemd
    // fallbacks) per config.
    let mut rows: Vec<(String, Option<config::Config>, Option<ProjectListInfo>)> = configs
        .iter()
        .map(|cp| {
            let stem = cp
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let loaded = config::Config::load(cp).ok();
            let name = loaded
                .as_ref()
                .map(|cfg| cfg.container.name.clone())
                .unwrap_or(stem);
            (name, loaded, None)
        })
        .collect();

    // Project boxes live outside the config dir; the registry recorded at
    // create/up time is how they join the listing. A recorded file or
    // root that no longer exists is an orphaned row, kept visible so the
    // user can clean it up instead of losing track of the box.
    for (runtime, entry) in config::project::project_registry_entries() {
        if rows.iter().any(|(name, _, _)| *name == runtime) {
            continue;
        }
        let file = std::path::PathBuf::from(&entry.file);
        let root = std::path::PathBuf::from(&entry.root);
        let orphaned = !file.is_file() || !root.is_dir();
        let loaded = if orphaned {
            None
        } else {
            config::project::load_project_file(&file).ok()
        };
        let name = loaded
            .as_ref()
            .map(|cfg| cfg.container.name.clone())
            .unwrap_or(runtime);
        if rows.iter().any(|(existing, _, _)| *existing == name) {
            continue;
        }
        rows.push((
            name,
            loaded,
            Some(ProjectListInfo {
                root: entry.root,
                file: entry.file,
                orphaned,
            }),
        ));
    }

    let names: Vec<&str> = rows.iter().map(|(name, _, _)| name.as_str()).collect();
    let states = podbox::podman::states_for(&names);

    // `--stats` (spec 14/G5): one sampling pass over the running boxes,
    // best-effort — a box that cannot be sampled simply has no object.
    let stats_by_name: std::collections::HashMap<String, serde_json::Value> = if with_stats {
        let running: Vec<String> = rows
            .iter()
            .map(|(name, _, _)| name.clone())
            .filter(|name| states.get(name).is_some_and(|state| state.is_running()))
            .collect();
        crate::commands::stats::samples_for_names(&running)
    } else {
        std::collections::HashMap::new()
    };

    if matches!(output, OutputFormat::Json) {
        let entries: Vec<serde_json::Value> = rows
            .iter()
            .map(|(name, loaded, project)| {
                let state_label = states
                    .get(name)
                    .copied()
                    .unwrap_or(ContainerState::Unknown)
                    .label();
                let autostart = loaded.as_ref().is_some_and(|cfg| cfg.lifecycle.autostart);
                let mut entry = serde_json::json!({
                    "name": name,
                    "status": state_label,
                    "autostart": autostart,
                    "active": active_inner.as_deref() == Some(name.as_str()),
                });
                // Additive: only project rows carry the object, so every
                // pre-existing payload shape is unchanged.
                if let Some(project) = project {
                    entry["project"] = serde_json::json!({
                        "root": project.root,
                        "file": project.file,
                        "orphaned": project.orphaned,
                    });
                }
                // Additive: only with `--stats`, only for running boxes
                // that answered a sample.
                if let Some(stats) = stats_by_name.get(name) {
                    entry["stats"] = stats.clone();
                }
                entry
            })
            .collect();
        podbox::contract::print_json(serde_json::json!({"containers": entries}))?;
        return Ok(());
    }

    if rows.is_empty() {
        println!("No containers found. Create your first container with `podbox init -i`.");
        return Ok(());
    }

    println!(
        "{:<20} {:<17} {:<10} {}{}",
        "CONTAINER".if_supports_color(Stream::Stdout, |s| s.bold()),
        "STATUS".if_supports_color(Stream::Stdout, |s| s.bold()),
        "AUTOSTART".if_supports_color(Stream::Stdout, |s| s.bold()),
        "ACTIVE CONTEXT".if_supports_color(Stream::Stdout, |s| s.bold()),
        if with_stats {
            " STATS".to_string()
        } else {
            String::new()
        },
    );
    println!("{}", "─".repeat(64));

    for (name, loaded, project) in rows {
        // Colored cells are padded around their *plain* text (see
        // [`pad_around`]) so ANSI escapes never skew the column widths.
        let state = states
            .get(&name)
            .copied()
            .unwrap_or(ContainerState::Unknown);
        let (dot, label) = status_parts(state);
        let (auto_plain, auto_cell) = autostart_parts(loaded.as_ref());
        let (active_plain, active_cell) = active_parts(&name, &active_inner);
        // An orphaned project row names its condition instead of a
        // container state that no longer means anything.
        let label = if project.as_ref().is_some_and(|p| p.orphaned) {
            "orphaned"
        } else {
            label
        };

        let mut row = format!(
            "{name:<20} {dot} {label:<15} {}",
            pad_around(&auto_plain, &auto_cell, 10),
        );
        if !active_plain.is_empty() {
            row.push(' ');
            row.push_str(&active_cell);
        }
        if project.is_some() {
            row.push_str(" (project)");
        }
        if with_stats {
            let cell = stats_by_name
                .get(name.as_str())
                .map_or_else(|| "-".to_string(), stats_cell);
            let _written = write!(row, "  {cell}"); // best effort: writing to an in-memory String cannot fail
        }
        println!("{}", row.trim_end());
    }

    Ok(())
}

/// Compact `list --stats` cell from one structured sample: `12% · 1.2GiB`.
fn stats_cell(stats: &serde_json::Value) -> String {
    let cpu = stats
        .get("cpu_percent")
        .and_then(serde_json::Value::as_f64)
        .map_or_else(|| "?%".to_string(), |pct| format!("{pct:.0}%"));
    let mem = stats
        .get("memory_bytes")
        .and_then(serde_json::Value::as_u64)
        .map_or_else(
            || "?".to_string(),
            |bytes| {
                let approx = |value: u64| f64::from(u32::try_from(value).unwrap_or(u32::MAX));
                const MIB: u64 = 1024 * 1024;
                const GIB: u64 = 1024 * MIB;
                if bytes >= GIB {
                    format!("{:.1}GiB", approx(bytes) / approx(GIB))
                } else if bytes >= MIB {
                    format!("{:.1}MiB", approx(bytes) / approx(MIB))
                } else {
                    format!("{bytes}B")
                }
            },
        );
    format!("{cpu} · {mem}")
}

/// Project provenance for one list row (additive JSON + human marker).
#[derive(Clone)]
struct ProjectListInfo {
    root: String,
    file: String,
    orphaned: bool,
}

/// Pad a cell whose rendered form contains ANSI escapes: `plain` supplies the
/// visible text for width math, `rendered` is what actually prints.
fn pad_around(plain: &str, rendered: &str, width: usize) -> String {
    let mut s = String::from(rendered);
    let visible = plain.chars().count();
    if visible < width {
        s.extend(std::iter::repeat_n(' ', width - visible));
    }
    s
}

/// Status cell split into a pre-colored dot and a plain label so the label
/// can be width-padded safely.
fn status_parts(state: ContainerState) -> (String, &'static str) {
    let label = state.label();
    let dot = match label {
        "running" => "●",
        "failed" => "⚠",
        "unbuilt" => "○",
        "unknown" => "?",
        _ => "○",
    };
    let colored = match label {
        "running" => dot
            .if_supports_color(Stream::Stdout, |s| s.green())
            .to_string(),
        "failed" => dot
            .if_supports_color(Stream::Stdout, |s| s.red())
            .to_string(),
        "unbuilt" => dot
            .if_supports_color(Stream::Stdout, |s| s.yellow())
            .to_string(),
        "unknown" => dot
            .if_supports_color(Stream::Stdout, |s| s.red())
            .to_string(),
        _ => dot
            .if_supports_color(Stream::Stdout, |s| s.bright_black())
            .to_string(),
    };
    (colored, label)
}

/// Autostart cell as (plain text, rendered form).
fn autostart_parts(loaded: Option<&config::Config>) -> (String, String) {
    match loaded {
        Some(cfg) if cfg.lifecycle.autostart => (
            "yes".into(),
            "yes"
                .if_supports_color(Stream::Stdout, |s| s.green())
                .to_string(),
        ),
        Some(_) => ("no".into(), "no".into()),
        None => (
            "err".into(),
            "err"
                .if_supports_color(Stream::Stdout, |s| s.red())
                .to_string(),
        ),
    }
}

/// Active-context marker as (plain text, rendered form).
fn active_parts(name: &str, active_ctx: &Option<String>) -> (String, String) {
    if active_ctx.as_deref() == Some(name) {
        (
            "★ active".into(),
            "★ active"
                .if_supports_color(Stream::Stdout, |s| s.yellow())
                .to_string(),
        )
    } else {
        (String::new(), String::new())
    }
}
