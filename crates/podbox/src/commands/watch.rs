use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;

use crate::cli::OutputFormat;

/// Stream container status changes until stopped.
///
/// Prints the current state once, then one line per change. Foreground
/// only: the client owns this process and stops it (Ctrl-C exits cleanly
/// with no cleanup needed). Nothing runs in the background, so the
/// no-daemon promise holds.
///
/// `ndjson` prints one compact object per line (`schema`, `event`,
/// `name`, `status`); `text` prints human transitions. Pretty `json` is
/// rejected: a multi-line document per event would break line parsers.
pub fn run_watch(
    name: Option<&str>,
    config_path: Option<&Path>,
    interval_secs: u64,
    output: OutputFormat,
    dry_run: bool,
) -> Result<()> {
    if matches!(output, OutputFormat::Json) {
        anyhow::bail!("`podbox watch` streams ndjson or text, not pretty json");
    }
    let interval = Duration::from_secs(interval_secs.max(1));
    let targets = resolve_targets(name, config_path)?;
    if dry_run {
        if matches!(output, OutputFormat::Ndjson) {
            crate::contract::emit_event(serde_json::json!({
                "event": "plan",
                "containers": targets.len(),
                "interval_secs": interval.as_secs(),
            }));
        } else {
            println!(
                "would poll {} container(s) every {}s",
                targets.len(),
                interval.as_secs()
            );
        }
        return Ok(());
    }

    // One batched `podman ps` per cycle for all targets, instead of a
    // per-box inspect (plus systemd fallbacks) on every poll.
    let poll = |targets: &[String]| {
        let names: Vec<&str> = targets.iter().map(String::as_str).collect();
        crate::podman::states_for(&names)
    };

    let mut last: BTreeMap<String, String> = BTreeMap::new();
    let initial = poll(&targets);
    for target in &targets {
        let status = label_of(&initial, target);
        emit(target, None, &status, output);
        last.insert(target.clone(), status);
    }

    loop {
        std::thread::sleep(interval);
        let current = poll(&targets);
        for target in &targets {
            let status = label_of(&current, target);
            if last.get(target).is_none_or(|prev| prev != &status) {
                emit(target, last.get(target), &status, output);
                last.insert(target.clone(), status);
            }
        }
    }
}

/// Display label for `target` in one batched poll, `unknown` when the
/// batch somehow carries no entry for it (the same degradation
/// `state_label` applied to a failed per-box query).
fn label_of(
    states: &std::collections::HashMap<String, crate::podman::ContainerState>,
    target: &str,
) -> String {
    states
        .get(target)
        .copied()
        .unwrap_or(crate::podman::ContainerState::Unknown)
        .label()
        .to_string()
}

/// Resolve watch targets to runtime names (`container.name`).
///
/// A `--config` path wins; otherwise a name resolves through the config
/// lookup (unknown names fail fast instead of streaming `unbuilt` forever);
/// with no filter every config on disk is watched by runtime name.
fn resolve_targets(only: Option<&str>, config_path: Option<&Path>) -> Result<Vec<String>> {
    if let Some(path) = config_path {
        let cfg = crate::config::Config::load(path)?;
        return Ok(vec![cfg.container.name]);
    }
    match only {
        Some(name) => {
            let path = crate::config::find_by_runtime_or_stem(name)
                .ok_or_else(|| crate::error::PodboxError::ContainerMissing(name.to_string()))?;
            let cfg = crate::config::Config::load(&path)?;
            Ok(vec![cfg.container.name])
        }
        None => Ok(crate::config::list_configs()
            .iter()
            .map(|p| {
                let stem = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                crate::config::Config::load(p)
                    .map(|cfg| cfg.container.name)
                    .unwrap_or(stem)
            })
            .collect()),
    }
}

fn emit(name: &str, previous: Option<&String>, status: &str, output: OutputFormat) {
    match output {
        OutputFormat::Ndjson => {
            crate::contract::emit_event(serde_json::json!({
                "event": "status",
                "name": name,
                "status": status,
            }));
        }
        _ => match previous {
            Some(prev) => println!("{name}: {prev} -> {status}"),
            None => println!("{name}: {status}"),
        },
    }
}
