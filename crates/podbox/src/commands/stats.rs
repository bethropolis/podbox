//! `podbox stats` / `podbox top`: resource usage without a daemon
//! (spec 14/G5).
//!
//! Primary source is each container's cgroup v2 directory (plain
//! filesystem reads via [`podbox::stats`]); boxes without a readable
//! cgroup fall back to one `podman stats` sample each. CPU% is Δ
//! `usage_usec` over the sampling window this command itself waits
//! (250 ms one-shot; the tick interval in `--watch`). Nothing is sampled
//! or recorded while no command runs; `--record` only appends while this
//! command is alive.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use podbox::cli::OutputFormat;
use podbox::podman::ContainerStats;
use podbox::process;
use podbox::stats::{CgroupSample, Pressure, cpu_percent, read_sample};

/// Options for [`run_stats`], mirroring the CLI flags.
pub struct StatsOpts {
    /// One container, or every managed box when `None`.
    pub name: Option<String>,
    /// Legacy flag, kept for compatibility: stats is one-shot unless
    /// `--watch` is given.
    pub no_stream: bool,
    pub watch: bool,
    pub interval: Option<String>,
    pub record: Option<PathBuf>,
    pub output: OutputFormat,
}

/// One structured sample for one box.
#[derive(Debug)]
pub struct Sample {
    pub name: String,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub memory_limit_bytes: Option<u64>,
    pub memory_peak_bytes: Option<u64>,
    pub pids: Option<u64>,
    pub pids_max: Option<u64>,
    pub oom_kills: Option<u64>,
    pub restarts: Option<u64>,
    pub nr_throttled: Option<u64>,
    pub uptime_s: Option<u64>,
    pub io_read_bytes: Option<u64>,
    pub io_write_bytes: Option<u64>,
    pub cpu_pressure: Pressure,
    pub memory_pressure: Pressure,
    pub io_pressure: Pressure,
    /// `"cgroup"`, `"podman"` (fallback), or `"none"`.
    pub source: &'static str,
}

impl Sample {
    /// The additive structured form (spec 14/G5): stable keys, `null`
    /// where the host could not provide the value.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "cpu_percent": self.cpu_percent,
            "memory_bytes": self.memory_bytes,
            "memory_limit_bytes": self.memory_limit_bytes,
            "memory_peak_bytes": self.memory_peak_bytes,
            "pids": self.pids,
            "pids_max": self.pids_max,
            "oom_kills": self.oom_kills,
            "restarts": self.restarts,
            "nr_throttled": self.nr_throttled,
            "uptime_s": self.uptime_s,
            "io_read_bytes": self.io_read_bytes,
            "io_write_bytes": self.io_write_bytes,
            "cpu_pressure": pressure_json(&self.cpu_pressure),
            "memory_pressure": pressure_json(&self.memory_pressure),
            "io_pressure": pressure_json(&self.io_pressure),
            "source": self.source,
        })
    }
}

fn pressure_json(pressure: &Pressure) -> serde_json::Value {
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

/// Resolve which boxes to sample: the explicitly named one, else the
/// enclosing project's box, else every managed box.
fn resolve_names(name: Option<String>) -> Vec<String> {
    if let Some(name) = name {
        return vec![name];
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(project) = podbox::config::project::ProjectLocator::find(&cwd)
        && let Ok(config) = podbox::config::project::load_project_file(&project.path)
    {
        return vec![config.runtime_name().to_string()];
    }
    managed_names()
}

/// Runtime names of every managed box (profile files + project registry),
/// mirroring the rows `podbox list` shows.
fn managed_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for path in podbox::config::list_configs() {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = podbox::config::Config::load(&path)
            .map(|cfg| cfg.container.name)
            .unwrap_or(stem);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    for (runtime, _entry) in podbox::config::project::project_registry_entries() {
        if !names.contains(&runtime) {
            names.push(runtime);
        }
    }
    names
}

/// `systemctl show` extras for every named box in one call: restart
/// count and uptime (from `ActiveEnterTimestampMonotonic` against
/// `/proc/uptime`). Best-effort: any failure yields an empty map.
fn unit_extras(names: &[String]) -> HashMap<String, (Option<u64>, Option<u64>)> {
    let mut out: HashMap<String, (Option<u64>, Option<u64>)> = HashMap::new();
    if names.is_empty() {
        return out;
    }
    let mut args: Vec<String> = [
        "--user",
        "show",
        "--property=Id,NRestarts,ActiveEnterTimestampMonotonic",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    args.extend(names.iter().map(|name| format!("{name}.service")));
    let output =
        process::run_piped_timeout("systemctl", &process::args(&args), Duration::from_secs(5));
    let Ok(output) = output else {
        return out;
    };
    if !output.status.success() {
        return out;
    }
    let proc_uptime_s = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .next()?
                .split('.')
                .next()?
                .parse::<u64>()
                .ok()
        });
    let mut current: Option<String> = None;
    let mut restarts: Option<u64> = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(id) = line.strip_prefix("Id=") {
            if let Some(previous) = current.take()
                && let Some(name) = previous.strip_suffix(".service")
            {
                record_extra(&mut out, name, restarts, None, proc_uptime_s);
            }
            current = Some(id.trim().to_string());
            restarts = None;
        } else if let Some(value) = line.strip_prefix("NRestarts=") {
            restarts = value.trim().parse().ok();
        } else if let Some(value) = line.strip_prefix("ActiveEnterTimestampMonotonic=")
            && let Some(id) = &current
            && let Some(name) = id.strip_suffix(".service")
        {
            let mono_s = value.trim().parse::<u64>().ok().map(|us| us / 1_000_000);
            let uptime = match (proc_uptime_s, mono_s) {
                (Some(up), Some(mono)) if mono > 0 => up.checked_sub(mono),
                _ => None,
            };
            record_extra(&mut out, name, restarts, uptime, proc_uptime_s);
        }
    }
    if let Some(previous) = current
        && let Some(name) = previous.strip_suffix(".service")
    {
        record_extra(&mut out, name, restarts, None, proc_uptime_s);
    }
    out
}

fn record_extra(
    out: &mut HashMap<String, (Option<u64>, Option<u64>)>,
    name: &str,
    restarts: Option<u64>,
    uptime_s: Option<u64>,
    _proc_uptime_s: Option<u64>,
) {
    let entry = out.entry(name.to_string()).or_insert((None, None));
    if restarts.is_some() {
        entry.0 = restarts;
    }
    if uptime_s.is_some() {
        entry.1 = uptime_s;
    }
}

type PrevSamples = HashMap<String, CgroupSample>;

/// One sampling pass. Without `prev_at` (one-shot) this reads, waits
/// 250 ms, reads again, and differences the two; with it (watch ticks)
/// it differences against the previous tick's reads.
fn collect_samples(
    names: &[String],
    prev: Option<&PrevSamples>,
    prev_at: Option<Instant>,
) -> (Vec<Sample>, PrevSamples) {
    let extras = unit_extras(names);
    let mut dirs: HashMap<String, PathBuf> = HashMap::new();
    let mut first: PrevSamples = HashMap::new();
    for name in names {
        if let Some(dir) = podbox::podman::cgroup_path(name) {
            dirs.insert(name.clone(), dir.clone());
            first.insert(name.clone(), read_sample(&dir));
        }
    }
    let (current, cpu_map): (PrevSamples, HashMap<String, f64>) = match prev_at {
        Some(at) => {
            let window = at.elapsed();
            let mut cpu = HashMap::new();
            if let Some(prev) = prev {
                for (name, sample) in &first {
                    if let Some(previous) = prev.get(name)
                        && let Some(pct) = cpu_percent(previous, sample, window)
                    {
                        cpu.insert(name.clone(), pct);
                    }
                }
            }
            (first.clone(), cpu)
        }
        None => {
            let started = Instant::now();
            std::thread::sleep(Duration::from_millis(250));
            let mut second: PrevSamples = HashMap::new();
            for (name, dir) in &dirs {
                second.insert(name.clone(), read_sample(dir));
            }
            let window = started.elapsed();
            let mut cpu = HashMap::new();
            for (name, sample) in &second {
                if let Some(before) = first.get(name)
                    && let Some(pct) = cpu_percent(before, sample, window)
                {
                    cpu.insert(name.clone(), pct);
                }
            }
            (second, cpu)
        }
    };

    let mut samples = Vec::with_capacity(names.len());
    for name in names {
        let (restarts, uptime_s) = extras.get(name).copied().unwrap_or((None, None));
        let sample = match current.get(name).filter(|cg| has_any_data(cg)) {
            Some(cg) => {
                sample_from_cgroup(name, cg, cpu_map.get(name).copied(), restarts, uptime_s)
            }
            None => match podbox::podman::stats_sample(name) {
                Some(fallback) => sample_from_podman(name, &fallback, restarts, uptime_s),
                None => Sample {
                    name: name.clone(),
                    cpu_percent: None,
                    memory_bytes: None,
                    memory_limit_bytes: None,
                    memory_peak_bytes: None,
                    pids: None,
                    pids_max: None,
                    oom_kills: None,
                    restarts,
                    nr_throttled: None,
                    uptime_s,
                    io_read_bytes: None,
                    io_write_bytes: None,
                    cpu_pressure: Pressure::default(),
                    memory_pressure: Pressure::default(),
                    io_pressure: Pressure::default(),
                    source: "none",
                },
            },
        };
        samples.push(sample);
    }
    (samples, current)
}

/// Whether a cgroup read produced anything at all; an all-`None` sample
/// means the directory was unreadable, so the podman fallback applies.
fn has_any_data(cg: &CgroupSample) -> bool {
    cg.memory_current.is_some()
        || cg.cpu_usage_usec.is_some()
        || cg.pids_current.is_some()
        || cg.io_read_bytes.is_some()
        || cg.io_write_bytes.is_some()
        || cg.oom_kill.is_some()
}

fn sample_from_cgroup(
    name: &str,
    cg: &CgroupSample,
    cpu: Option<f64>,
    restarts: Option<u64>,
    uptime_s: Option<u64>,
) -> Sample {
    Sample {
        name: name.to_string(),
        cpu_percent: cpu,
        memory_bytes: cg.memory_current,
        memory_limit_bytes: cg.memory_max,
        memory_peak_bytes: cg.memory_peak,
        pids: cg.pids_current,
        pids_max: cg.pids_max,
        oom_kills: cg.oom_kill,
        restarts,
        nr_throttled: cg.nr_throttled,
        uptime_s,
        io_read_bytes: cg.io_read_bytes,
        io_write_bytes: cg.io_write_bytes,
        cpu_pressure: cg.cpu_pressure,
        memory_pressure: cg.memory_pressure,
        io_pressure: cg.io_pressure,
        source: "cgroup",
    }
}

fn sample_from_podman(
    name: &str,
    stats: &ContainerStats,
    restarts: Option<u64>,
    uptime_s: Option<u64>,
) -> Sample {
    Sample {
        name: name.to_string(),
        cpu_percent: Some(stats.cpu_percent),
        memory_bytes: Some(stats.memory_bytes),
        memory_limit_bytes: Some(stats.memory_limit_bytes),
        memory_peak_bytes: None,
        pids: Some(u64::from(stats.pids)),
        pids_max: None,
        oom_kills: None,
        restarts,
        nr_throttled: None,
        uptime_s,
        io_read_bytes: None,
        io_write_bytes: None,
        cpu_pressure: Pressure::default(),
        memory_pressure: Pressure::default(),
        io_pressure: Pressure::default(),
        source: "podman",
    }
}

/// One sampling pass over `names` (used by `podbox list --stats`):
/// structured samples for every box that answered, keyed by name.
pub fn samples_for_names(names: &[String]) -> HashMap<String, serde_json::Value> {
    let (samples, _) = collect_samples(names, None, None);
    samples
        .into_iter()
        .map(|sample| (sample.name.clone(), sample.to_json()))
        .collect()
}

fn parse_interval(value: Option<&str>) -> Result<Duration> {
    let Some(value) = value else {
        return Ok(Duration::from_secs(1));
    };
    let trimmed = value.trim();
    let duration = if let Some(ms) = trimmed.strip_suffix("ms") {
        let millis: u64 = ms
            .trim()
            .parse()
            .with_context(|| format!("invalid --interval '{value}' (expected e.g. '500ms')"))?;
        Duration::from_millis(millis)
    } else if trimmed.chars().all(|c| c.is_ascii_digit()) && !trimmed.is_empty() {
        let secs: u64 = trimmed
            .parse()
            .with_context(|| format!("invalid --interval '{value}'"))?;
        Duration::from_secs(secs)
    } else {
        let secs = podbox::config::validation::parse_duration_secs(trimmed)
            .with_context(|| format!("invalid --interval '{value}'"))?;
        Duration::from_secs(secs)
    };
    if duration.is_zero() {
        anyhow::bail!("--interval must be positive (expected e.g. '1s' or '500ms')");
    }
    // Keep a fat-fingered `1ms` from becoming a busy loop.
    Ok(duration.max(Duration::from_millis(50)))
}

fn fmt_bytes(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else {
        return "-".to_string();
    };
    // Display only: route through u32 (exact in f64) with saturation so
    // no lossy cast lint is needed for absurd counters.
    let approx = |value: u64| -> f64 { f64::from(u32::try_from(value).unwrap_or(u32::MAX)) };
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    if bytes >= GIB {
        format!("{:.1}GiB", approx(bytes) / approx(GIB))
    } else if bytes >= MIB {
        format!("{:.1}MiB", approx(bytes) / approx(MIB))
    } else if bytes >= KIB {
        format!("{:.1}KiB", approx(bytes) / approx(KIB))
    } else {
        format!("{bytes}B")
    }
}

fn fmt_opt(value: Option<u64>) -> String {
    value.map_or_else(|| "-".to_string(), |v| v.to_string())
}

fn render_table(samples: &[Sample]) -> String {
    let mut out = format!(
        "{:<20} {:>8} {:>10} {:>10} {:>6} {:>6} {:>9}\n",
        "CONTAINER", "CPU%", "MEM", "LIMIT", "PIDS", "OOM", "RESTARTS"
    );
    out.push_str(&"─".repeat(72));
    out.push('\n');
    for sample in samples {
        let cpu = sample
            .cpu_percent
            .map_or_else(|| "-".to_string(), |pct| format!("{pct:.1}"));
        let _written = writeln!(
            // best effort: writing to an in-memory String cannot fail
            out,
            "{:<20} {:>8} {:>10} {:>10} {:>6} {:>6} {:>9}",
            sample.name,
            cpu,
            fmt_bytes(sample.memory_bytes),
            fmt_bytes(sample.memory_limit_bytes),
            fmt_opt(sample.pids),
            fmt_opt(sample.oom_kills),
            fmt_opt(sample.restarts),
        );
    }
    out
}

/// The legacy `podman stats` JSON (array or line objects), kept verbatim
/// under the `"stats"` key for podman-cast clients (spec 14/G5
/// constraint). One-shot `--output json` only.
fn legacy_podman_stats(names: &[String], no_stream: bool) -> Result<serde_json::Value> {
    if names.is_empty() {
        return Ok(serde_json::Value::Array(Vec::new()));
    }
    let mut args = process::args(&["stats", "--format", "json"]);
    if no_stream {
        args.push("--no-stream".into());
    }
    for name in names {
        args.push(name.clone().into());
    }
    let raw = process::run_checked("podman", &args)?;
    let stats = match serde_json::from_slice::<serde_json::Value>(&raw.stdout) {
        Ok(value) => value,
        Err(_) => serde_json::Value::Array(
            String::from_utf8_lossy(&raw.stdout)
                .lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect(),
        ),
    };
    Ok(stats)
}

/// Whether `name` is a managed box (config file, project registry, or
/// installed Quadlet) — used to keep the historical error for an
/// explicitly named box podbox does not know.
fn box_known(name: &str) -> bool {
    if podbox::config::find_config_path(name).is_some()
        || podbox::config::find_by_runtime_or_stem(name).is_some()
        || podbox::config::project::project_registry_entry(name).is_some()
        || podbox::quadlet_install::is_installed(name)
    {
        return true;
    }
    // The enclosing project's box is known by construction.
    if let Ok(cwd) = std::env::current_dir()
        && let Some(project) = podbox::config::project::ProjectLocator::find(&cwd)
        && let Ok(config) = podbox::config::project::load_project_file(&project.path)
    {
        return config.runtime_name() == name;
    }
    false
}

/// Show resource usage for one box (or all of them): one-shot table,
/// `--watch` refresh, json/ndjson streaming. See `docs/cli.md`.
pub fn run_stats(opts: StatsOpts) -> Result<()> {
    // An explicitly named box podbox does not know is the historical
    // `container_missing` error (exit 3), not an empty table row: stats
    // used to reach its definition through shared resolution, and a
    // name with no definition behind it failed there.
    if let Some(name) = &opts.name
        && !box_known(name)
    {
        return Err(podbox::error::PodboxError::ContainerMissing(name.clone()).into());
    }
    let names = resolve_names(opts.name.clone());
    let interval = if opts.watch {
        parse_interval(opts.interval.as_deref())?
    } else {
        Duration::from_secs(1)
    };
    let mut record: Option<std::fs::File> = None;
    if let Some(path) = &opts.record {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create record dir '{}'", parent.display()))?;
        }
        record = Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .with_context(|| format!("failed to open record file '{}'", path.display()))?,
        );
    }

    // Legacy raw podman JSON, one-shot json mode only (see fn docs).
    let legacy = if matches!(opts.output, OutputFormat::Json) && !opts.watch {
        Some(legacy_podman_stats(&names, opts.no_stream)?)
    } else {
        None
    };

    let emit = |samples: &[Sample], record: &mut Option<std::fs::File>| -> Result<()> {
        if let Some(file) = record.as_mut() {
            for sample in samples {
                writeln!(file, "{}", serde_json::to_string(&sample.to_json())?)?;
            }
            file.flush()?;
        }
        match opts.output {
            OutputFormat::Text => {
                print!("{}", render_table(samples));
                std::io::stdout().flush()?;
            }
            OutputFormat::Ndjson => {
                for sample in samples {
                    podbox::contract::emit_event(sample.to_json());
                }
            }
            OutputFormat::Json if opts.watch => {
                // A watching json consumer gets the ndjson stream form:
                // one enveloped sample per line per tick.
                for sample in samples {
                    podbox::contract::emit_event(sample.to_json());
                }
            }
            OutputFormat::Json => {
                let mut payload = serde_json::json!({
                    "samples": samples.iter().map(Sample::to_json).collect::<Vec<_>>(),
                });
                if let Some(legacy) = &legacy {
                    payload["stats"] = legacy.clone();
                }
                podbox::contract::print_json(payload)?;
            }
        }
        Ok(())
    };

    if names.is_empty() {
        if matches!(opts.output, OutputFormat::Json) && !opts.watch {
            return emit(&[], &mut record);
        }
        if matches!(opts.output, OutputFormat::Text) {
            println!("No containers found.");
        }
        return Ok(());
    }

    if !opts.watch {
        let (samples, _) = collect_samples(&names, None, None);
        return emit(&samples, &mut record);
    }

    // Watch mode: loop until killed (Ctrl-C / SIGTERM). Text redraws in
    // place with a cheap ANSI clear; there is no TUI crate by design.
    let mut prev: Option<PrevSamples> = None;
    let mut prev_at: Option<Instant> = None;
    loop {
        let tick_started = Instant::now();
        let (samples, current) = collect_samples(&names, prev.as_ref(), prev_at);
        if matches!(opts.output, OutputFormat::Text) {
            print!("\x1b[H\x1b[2J");
        }
        emit(&samples, &mut record)?;
        prev = Some(current);
        prev_at = Some(tick_started);
        let elapsed = tick_started.elapsed();
        std::thread::sleep(interval.saturating_sub(elapsed));
    }
}

/// `podbox top NAME`: passthrough to `podman top`, with a pointer at
/// `podbox stats --watch` when podman cannot answer.
pub fn run_top(name: &str) -> Result<()> {
    let args = process::args(&["top", name]);
    match process::spawn_interactive_checked("podman", &args) {
        Ok(()) => Ok(()),
        Err(err) => {
            eprintln!(
                "`podman top {name}` failed ({err:#}); try `podbox stats --watch` for resource usage instead."
            );
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_parses_bare_seconds_suffixes_and_millis() {
        assert_eq!(parse_interval(None).unwrap(), Duration::from_secs(1));
        assert_eq!(parse_interval(Some("2")).unwrap(), Duration::from_secs(2));
        assert_eq!(parse_interval(Some("2s")).unwrap(), Duration::from_secs(2));
        assert_eq!(
            parse_interval(Some("500ms")).unwrap(),
            Duration::from_millis(500)
        );
        assert_eq!(parse_interval(Some("1m")).unwrap(), Duration::from_secs(60));
        assert!(parse_interval(Some("bogus")).is_err());
        assert!(parse_interval(Some("0s")).is_err());
        assert!(parse_interval(Some("0ms")).is_err());
    }

    #[test]
    fn sample_json_carries_the_structured_keys() {
        let sample = Sample {
            name: "dev".into(),
            cpu_percent: Some(12.5),
            memory_bytes: Some(1024),
            memory_limit_bytes: None,
            memory_peak_bytes: Some(2048),
            pids: Some(3),
            pids_max: None,
            oom_kills: Some(1),
            restarts: Some(2),
            nr_throttled: Some(4),
            uptime_s: Some(3600),
            io_read_bytes: Some(10),
            io_write_bytes: Some(20),
            cpu_pressure: Pressure::default(),
            memory_pressure: Pressure::default(),
            io_pressure: Pressure::default(),
            source: "cgroup",
        };
        let json = sample.to_json();
        assert_eq!(json["name"], "dev");
        assert_eq!(json["cpu_percent"], 12.5);
        assert_eq!(json["memory_bytes"], 1024);
        assert!(json["memory_limit_bytes"].is_null(), "unlimited reads null");
        assert_eq!(json["oom_kills"], 1);
        assert_eq!(json["restarts"], 2);
        assert_eq!(json["nr_throttled"], 4);
        assert_eq!(json["uptime_s"], 3600);
        assert_eq!(json["source"], "cgroup");
    }
}
