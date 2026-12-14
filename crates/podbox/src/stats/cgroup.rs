//! Pure cgroup v2 parsers plus a thin directory reader (spec 14/G5).
//!
//! Every field is optional: a rootless host may not delegate the `cpu` or
//! `io` controllers, and a missing file must omit its field, never fail
//! the whole sample. The parsers take file *contents* so tests run
//! against synthetic fixtures (`tests/fixtures/cgroup/`) with no kernel
//! cgroupfs involved; [`read_sample`] is the only filesystem touch.

use std::path::Path;
use std::time::Duration;

/// One point-in-time read of a container's cgroup v2 directory.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CgroupSample {
    /// `memory.current`
    pub memory_current: Option<u64>,
    /// `memory.max`; `None` means unlimited (`max`) or unreadable.
    pub memory_max: Option<u64>,
    /// `memory.peak` (kernel ≥ 5.19; absent on older kernels).
    pub memory_peak: Option<u64>,
    /// `memory.events` → `oom_kill` count.
    pub oom_kill: Option<u64>,
    /// `cpu.stat` → `usage_usec` (cumulative CPU time).
    pub cpu_usage_usec: Option<u64>,
    /// `cpu.stat` → `nr_throttled`.
    pub nr_throttled: Option<u64>,
    /// `pids.current`
    pub pids_current: Option<u64>,
    /// `pids.max`; `None` means unlimited (`max`) or unreadable.
    pub pids_max: Option<u64>,
    /// `io.stat` → summed `rbytes` over all devices.
    pub io_read_bytes: Option<u64>,
    /// `io.stat` → summed `wbytes` over all devices.
    pub io_write_bytes: Option<u64>,
    /// `cpu.pressure`
    pub cpu_pressure: Pressure,
    /// `memory.pressure`
    pub memory_pressure: Pressure,
    /// `io.pressure`
    pub io_pressure: Pressure,
}

/// One `some`/`full` line of a PSI pressure file.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PressureLevel {
    pub avg10: Option<f64>,
    pub avg60: Option<f64>,
    pub avg300: Option<f64>,
    pub total_usec: Option<u64>,
}

/// A PSI pressure file (`some` + `full` lines).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pressure {
    pub some: PressureLevel,
    pub full: PressureLevel,
}

/// Parse a bare unsigned-integer file (`memory.current`, `pids.current`).
pub fn parse_scalar(content: &str) -> Option<u64> {
    content.trim().parse().ok()
}

/// Parse a limit file where the literal `max` means unlimited.
pub fn parse_limit(content: &str) -> Option<u64> {
    let trimmed = content.trim();
    if trimmed == "max" {
        None
    } else {
        trimmed.parse().ok()
    }
}

/// Look up `key` in a two-column stat file (`cpu.stat`, `memory.events`).
pub fn parse_keyed(content: &str, key: &str) -> Option<u64> {
    content.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let (name, value) = (fields.next()?, fields.next()?);
        if fields.next().is_some() || name != key {
            return None;
        }
        value.parse().ok()
    })
}

/// Parse `io.stat`: sum `rbytes`/`wbytes` across every device line.
pub fn parse_io(content: &str) -> (Option<u64>, Option<u64>) {
    let mut read: Option<u64> = None;
    let mut written: Option<u64> = None;
    for line in content.lines() {
        for field in line.split_whitespace().skip(1) {
            if let Some((key, value)) = field.split_once('=') {
                let Ok(value) = value.parse::<u64>() else {
                    continue;
                };
                let slot = match key {
                    "rbytes" => &mut read,
                    "wbytes" => &mut written,
                    _ => continue,
                };
                *slot = Some(slot.unwrap_or(0).saturating_add(value));
            }
        }
    }
    (read, written)
}

/// Parse one PSI pressure file.
pub fn parse_pressure(content: &str) -> Pressure {
    let mut pressure = Pressure::default();
    for line in content.lines() {
        let mut fields = line.split_whitespace();
        let Some(kind) = fields.next() else {
            continue;
        };
        let slot = match kind {
            "some" => &mut pressure.some,
            "full" => &mut pressure.full,
            _ => continue,
        };
        for field in fields {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            match key {
                "avg10" => slot.avg10 = value.parse().ok(),
                "avg60" => slot.avg60 = value.parse().ok(),
                "avg300" => slot.avg300 = value.parse().ok(),
                "total" => slot.total_usec = value.parse().ok(),
                _ => {}
            }
        }
    }
    pressure
}

/// CPU percent (of one core) between two samples: Δ`usage_usec` over the
/// wall-clock window between them, ×100. `None` when either sample lacks
/// `usage_usec`, the window is empty, or the counter went backwards
/// (cgroup recreated between reads ⇒ not a meaningful delta). Computed in
/// integer milli-percent so the cast to `f64` is exact.
pub fn cpu_percent(prev: &CgroupSample, cur: &CgroupSample, window: Duration) -> Option<f64> {
    let delta = cur.cpu_usage_usec?.checked_sub(prev.cpu_usage_usec?)?;
    let window_us = u64::try_from(window.as_micros()).ok()?;
    if window_us == 0 {
        return None;
    }
    // percent × 1000, integer math; saturating so an absurd counter can
    // never wrap into a plausible-looking percentage.
    let milli_percent = delta
        .checked_mul(100_000)
        .map(|scaled| scaled / window_us)?;
    let milli_percent = u32::try_from(milli_percent).ok()?;
    Some(f64::from(milli_percent) / 1000.0)
}

fn read_file(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

/// Read every known file under one cgroup directory. Missing files simply
/// leave their fields `None` (see module docs).
pub fn read_sample(dir: &Path) -> CgroupSample {
    let (io_read, io_write) = read_file(dir, "io.stat")
        .as_deref()
        .map_or((None, None), parse_io);
    CgroupSample {
        memory_current: read_file(dir, "memory.current")
            .as_deref()
            .and_then(parse_scalar),
        memory_max: read_file(dir, "memory.max")
            .as_deref()
            .and_then(parse_limit),
        memory_peak: read_file(dir, "memory.peak")
            .as_deref()
            .and_then(parse_scalar),
        oom_kill: read_file(dir, "memory.events")
            .as_deref()
            .and_then(|text| parse_keyed(text, "oom_kill")),
        cpu_usage_usec: read_file(dir, "cpu.stat")
            .as_deref()
            .and_then(|text| parse_keyed(text, "usage_usec")),
        nr_throttled: read_file(dir, "cpu.stat")
            .as_deref()
            .and_then(|text| parse_keyed(text, "nr_throttled")),
        pids_current: read_file(dir, "pids.current")
            .as_deref()
            .and_then(parse_scalar),
        pids_max: read_file(dir, "pids.max").as_deref().and_then(parse_limit),
        io_read_bytes: io_read,
        io_write_bytes: io_write,
        cpu_pressure: read_file(dir, "cpu.pressure")
            .as_deref()
            .map_or_else(Pressure::default, parse_pressure),
        memory_pressure: read_file(dir, "memory.pressure")
            .as_deref()
            .map_or_else(Pressure::default, parse_pressure),
        io_pressure: read_file(dir, "io.pressure")
            .as_deref()
            .map_or_else(Pressure::default, parse_pressure),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/cgroup")
            .join(name)
    }

    #[test]
    fn full_fixture_parses_every_field() {
        let sample = read_sample(&fixture("full"));
        assert_eq!(sample.memory_current, Some(104_857_600));
        assert_eq!(sample.memory_max, Some(2_147_483_648));
        assert_eq!(sample.memory_peak, Some(157_286_400));
        assert_eq!(sample.oom_kill, Some(2));
        assert_eq!(sample.cpu_usage_usec, Some(5_000_000_000));
        assert_eq!(sample.nr_throttled, Some(7));
        assert_eq!(sample.pids_current, Some(42));
        assert_eq!(sample.pids_max, Some(512));
        assert_eq!(sample.io_read_bytes, Some(4000));
        assert_eq!(sample.io_write_bytes, Some(6000));
        assert_eq!(sample.cpu_pressure.some.avg10, Some(1.23));
        assert_eq!(sample.cpu_pressure.some.total_usec, Some(123_456));
        assert_eq!(sample.cpu_pressure.full.avg300, Some(0.03));
        assert_eq!(sample.memory_pressure.full.total_usec, Some(0));
    }

    #[test]
    fn max_limits_parse_as_unlimited() {
        let sample = read_sample(&fixture("maxed"));
        assert_eq!(sample.memory_max, None);
        assert_eq!(sample.pids_max, None);
        // Untouched fields stay absent rather than failing the sample.
        assert_eq!(sample.memory_current, None);
        assert_eq!(sample.cpu_usage_usec, None);
    }

    #[test]
    fn missing_directory_yields_an_all_none_sample() {
        let sample = read_sample(&fixture("does-not-exist"));
        assert_eq!(sample, CgroupSample::default());
    }

    #[test]
    fn cpu_percent_is_delta_usage_over_the_window() {
        let prev = CgroupSample {
            cpu_usage_usec: Some(1_000_000),
            ..CgroupSample::default()
        };
        let cur = CgroupSample {
            cpu_usage_usec: Some(1_500_000),
            ..CgroupSample::default()
        };
        // 0.5 s of CPU in a 1 s window = 50 % of one core.
        assert_eq!(cpu_percent(&prev, &cur, Duration::from_secs(1)), Some(50.0));
        // 0.25 s in 0.25 s = 100 %.
        let cur = CgroupSample {
            cpu_usage_usec: Some(1_250_000),
            ..CgroupSample::default()
        };
        assert_eq!(
            cpu_percent(&prev, &cur, Duration::from_millis(250)),
            Some(100.0)
        );
    }

    #[test]
    fn cpu_percent_rejects_backwards_or_missing_counters() {
        let prev = CgroupSample {
            cpu_usage_usec: Some(2_000_000),
            ..CgroupSample::default()
        };
        let cur = CgroupSample {
            cpu_usage_usec: Some(1_000_000),
            ..CgroupSample::default()
        };
        assert_eq!(cpu_percent(&prev, &cur, Duration::from_secs(1)), None);
        assert_eq!(
            cpu_percent(&CgroupSample::default(), &cur, Duration::from_secs(1)),
            None
        );
        assert_eq!(cpu_percent(&prev, &cur, Duration::ZERO), None);
    }

    #[test]
    fn parsers_tolerate_junk_lines() {
        assert_eq!(parse_scalar(" 12\n"), Some(12));
        assert_eq!(parse_scalar("max"), None);
        assert_eq!(
            parse_keyed("a 1\nb x\nusage_usec 9\n", "usage_usec"),
            Some(9)
        );
        assert_eq!(parse_keyed("usage_usec\n", "usage_usec"), None);
        assert_eq!(
            parse_io("garbage\n8:0 rbytes=x wbytes=5\n"),
            (None, Some(5))
        );
    }
}
