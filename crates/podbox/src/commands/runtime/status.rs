//! `podbox status`: one container's state line, human or machine-readable.
//!
//! Extracted from `runtime.rs` with the rest of the status surface.

use podbox::config::Config;
use podbox::podman::query_state;

/// Quadlet installed for `name`? Used to explain an `unbuilt` container.
fn quadlet_installed(name: &str) -> bool {
    podbox::quadlet_install::is_installed(name)
}

/// PSI pressure as `podbox stats` renders it: `null` when neither line
/// carried a value, else `{some, full}` levels with `null` fields.
fn pressure_json(pressure: &podbox::stats::Pressure) -> serde_json::Value {
    let level = |level: &podbox::stats::PressureLevel| {
        serde_json::json!({
            "avg10": level.avg10,
            "avg60": level.avg60,
            "avg300": level.avg300,
            "total_usec": level.total_usec,
        })
    };
    let any = |level: &podbox::stats::PressureLevel| {
        level.avg10.is_some()
            || level.avg60.is_some()
            || level.avg300.is_some()
            || level.total_usec.is_some()
    };
    if !any(&pressure.some) && !any(&pressure.full) {
        return serde_json::Value::Null;
    }
    serde_json::json!({"some": level(&pressure.some), "full": level(&pressure.full)})
}

/// The `stats` object for `status --output json`: one best-effort
/// sample in the `podbox stats` shape. Primary source is the cgroup
/// directory (plain reads, source `"cgroup"`; `cpu_percent` is `null`
/// from a single read — it is a delta and status does not wait a
/// sampling window); falling back to one `podman stats` sample
/// (`"podman"`), then to all-nulls (`"none"`). Only called for a
/// running container, mirroring the legacy keys' gating.
fn structured_stats(name: &str) -> serde_json::Value {
    let empty_pressure = podbox::stats::Pressure::default();
    if let Some(dir) = podbox::podman::cgroup_path(name) {
        let s = podbox::stats::read_sample(&dir);
        return serde_json::json!({
            "name": name,
            "cpu_percent": serde_json::Value::Null,
            "memory_bytes": s.memory_current,
            "memory_limit_bytes": s.memory_max,
            "memory_peak_bytes": s.memory_peak,
            "pids": s.pids_current,
            "pids_max": s.pids_max,
            "oom_kills": s.oom_kill,
            "restarts": serde_json::Value::Null,
            "nr_throttled": s.nr_throttled,
            "uptime_s": serde_json::Value::Null,
            "io_read_bytes": s.io_read_bytes,
            "io_write_bytes": s.io_write_bytes,
            "cpu_pressure": pressure_json(&s.cpu_pressure),
            "memory_pressure": pressure_json(&s.memory_pressure),
            "io_pressure": pressure_json(&s.io_pressure),
            "source": "cgroup",
        });
    }
    if let Some(stats) = podbox::podman::stats_sample(name) {
        return serde_json::json!({
            "name": name,
            "cpu_percent": stats.cpu_percent,
            "memory_bytes": stats.memory_bytes,
            "memory_limit_bytes": stats.memory_limit_bytes,
            "memory_peak_bytes": serde_json::Value::Null,
            "pids": stats.pids,
            "pids_max": serde_json::Value::Null,
            "oom_kills": serde_json::Value::Null,
            "restarts": serde_json::Value::Null,
            "nr_throttled": serde_json::Value::Null,
            "uptime_s": serde_json::Value::Null,
            "io_read_bytes": serde_json::Value::Null,
            "io_write_bytes": serde_json::Value::Null,
            "cpu_pressure": pressure_json(&empty_pressure),
            "memory_pressure": pressure_json(&empty_pressure),
            "io_pressure": pressure_json(&empty_pressure),
            "source": "podman",
        });
    }
    serde_json::json!({
        "name": name,
        "cpu_percent": serde_json::Value::Null,
        "memory_bytes": serde_json::Value::Null,
        "memory_limit_bytes": serde_json::Value::Null,
        "memory_peak_bytes": serde_json::Value::Null,
        "pids": serde_json::Value::Null,
        "pids_max": serde_json::Value::Null,
        "oom_kills": serde_json::Value::Null,
        "restarts": serde_json::Value::Null,
        "nr_throttled": serde_json::Value::Null,
        "uptime_s": serde_json::Value::Null,
        "io_read_bytes": serde_json::Value::Null,
        "io_write_bytes": serde_json::Value::Null,
        "cpu_pressure": pressure_json(&empty_pressure),
        "memory_pressure": pressure_json(&empty_pressure),
        "io_pressure": pressure_json(&empty_pressure),
        "source": "none",
    })
}

/// Print the container's running state.
pub fn run_status(
    config: &Config,
    name: &str,
    dry_run: bool,
    output: podbox::cli::OutputFormat,
) -> anyhow::Result<()> {
    if matches!(output, podbox::cli::OutputFormat::Ndjson) {
        return Err(podbox::contract::bail_ndjson("status"));
    }
    if matches!(output, podbox::cli::OutputFormat::Json) {
        let state = query_state(name)?;
        // Canonical vocabulary shared with `podbox list --output json`:
        // running | stopped | failed | unbuilt. `installed` always answers
        // the documented question: do Quadlet files exist for this box?
        let status = state.label();
        let installed = quadlet_installed(name);
        let mut obj = serde_json::Map::new();
        obj.insert("name".into(), serde_json::json!(name));
        obj.insert("status".into(), serde_json::json!(status));
        obj.insert("installed".into(), serde_json::json!(installed));
        let base_image = match config.image.source() {
            podbox::config::ImageSource::Build { base } => base.clone(),
            podbox::config::ImageSource::Prebuilt { ref_str } => ref_str.clone(),
        };
        obj.insert("base_image".into(), serde_json::json!(base_image));
        // Additive: a registry-backed project box names its project here;
        // profile boxes omit the key entirely (payload shape unchanged).
        if let Some(entry) = podbox::config::project::project_registry_entry(name) {
            let orphaned = !std::path::Path::new(&entry.file).is_file()
                || !std::path::Path::new(&entry.root).is_dir();
            obj.insert(
                "project".into(),
                serde_json::json!({
                    "root": entry.root,
                    "file": entry.file,
                    "orphaned": orphaned,
                }),
            );
        }
        // Optional enrichment: present when readable, absent otherwise, so
        // a client needs one call instead of four.
        if let Some(started) = podbox::podman::started_at(name) {
            obj.insert("started_at".into(), serde_json::json!(started));
        }
        if status == "running" {
            if let Some(stats) = podbox::podman::stats_sample(name) {
                obj.insert("cpu_percent".into(), serde_json::json!(stats.cpu_percent));
                obj.insert("memory_bytes".into(), serde_json::json!(stats.memory_bytes));
                obj.insert(
                    "memory_limit_bytes".into(),
                    serde_json::json!(stats.memory_limit_bytes),
                );
                obj.insert("pids".into(), serde_json::json!(stats.pids));
            }
            // Additive structured form (spec 13/14): same keys as
            // `podbox stats` samples, `null` where unavailable. The
            // legacy flat keys above are unchanged. Best-effort: a
            // running container always gets the object, with
            // `source: "none"` when neither source could answer.
            obj.insert("stats".into(), structured_stats(name));
        }
        podbox::contract::print_json(serde_json::Value::Object(obj))?;
        return Ok(());
    }

    if dry_run {
        println!("podman inspect --format {{{{.State.Status}}}} {name}");
        return Ok(());
    }
    let state = query_state(name)?;
    println!("{name} [{}]", state.label());
    Ok(())
}
