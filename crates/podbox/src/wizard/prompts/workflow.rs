//! Workflow phase: forwarded env vars, shared package caches, and the
//! host-exec allowlist editor.

use std::collections::BTreeMap;

use anyhow::Result;

use crate::config::{
    BuiltinCaches, Config, HostExecApproval, HostExecConfig, HostExecCwd, HostExecEntry,
    SharedCachesConfig, builtin_cache_list,
};

use super::{confirm_risky, print_list, split_csv, split_list};
use crate::wizard::host_exec;
use crate::wizard::prompter::{Prompter, Question};

pub(crate) fn prompt_workflow_section(
    prompter: &mut dyn Prompter,
    config: &mut Config,
) -> Result<()> {
    println!("\n── Workflow ──\n");
    config.container.env.forward = prompt_env_forward(prompter, &config.container.env.forward)?;
    config.storage.shared_caches = prompt_shared_caches(prompter, &config.storage.shared_caches)?;
    config.integration.host_exec = prompt_host_exec(prompter, &config.integration.host_exec)?;
    Ok(())
}

pub(crate) fn prompt_env_forward(
    prompter: &mut dyn Prompter,
    current: &[String],
) -> Result<Vec<String>> {
    let raw = prompter.input(
        &Question::new(
            "Host environment variables to forward (comma/space-separated; empty for none)",
        ),
        &current.join(", "),
    )?;
    let vars = split_list(&raw);
    print_list("forwarded env var(s)", &vars);
    Ok(vars)
}

pub(crate) fn prompt_shared_caches(
    prompter: &mut dyn Prompter,
    current: &SharedCachesConfig,
) -> Result<SharedCachesConfig> {
    let names: Vec<&str> = builtin_cache_list().collect();
    let items: Vec<String> = names
        .iter()
        .map(|name| format!("{name:<10} — {}", cache_hint(name)))
        .collect();
    let defaults: Vec<bool> = names
        .iter()
        .map(|name| builtin_cache_enabled(&current.builtins, name))
        .collect();
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let selections = prompter.multiselect(
        &Question::new("Shared package caches (space to toggle, enter to confirm)"),
        &refs,
        &defaults,
    )?;

    let mut next = current.clone();
    for (index, name) in names.iter().enumerate() {
        set_builtin_cache(&mut next.builtins, name, selections.contains(&index));
    }
    Ok(next)
}

pub(crate) fn prompt_host_exec(
    prompter: &mut dyn Prompter,
    current: &HostExecConfig,
) -> Result<HostExecConfig> {
    let enabled = confirm_risky(
        prompter,
        "Allow the container to run selected commands on the host (host_exec)?",
        "! allowed commands run on the host as your user, outside the container sandbox",
        current.enabled,
    )?;
    if !enabled {
        return Ok(HostExecConfig::default());
    }

    let existing = current.allowlist.clone().unwrap_or_default();
    let defaults: Vec<bool> = host_exec::SUGGESTIONS
        .iter()
        .map(|suggestion| {
            existing
                .get(suggestion.alias)
                .is_some_and(|entry| entry.path() == suggestion.path)
        })
        .collect();
    let items: Vec<String> = host_exec::SUGGESTIONS
        .iter()
        .map(|suggestion| {
            format!(
                "{:<12} {:<24} — {}",
                suggestion.alias, suggestion.path, suggestion.hint
            )
        })
        .collect();
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let selections = prompter.multiselect(
        &Question::with_help(
            "Allowed host commands (space to toggle, enter to confirm)",
            "! each checked command becomes runnable from inside the container",
        ),
        &refs,
        &defaults,
    )?;

    let mut allowlist: BTreeMap<String, HostExecEntry> = BTreeMap::new();
    for index in selections {
        let suggestion = &host_exec::SUGGESTIONS[index];
        allowlist.insert(
            suggestion.alias.to_string(),
            HostExecEntry::Simple(suggestion.path.to_string()),
        );
    }

    let custom_current = existing
        .iter()
        .filter(|(alias, entry)| {
            !host_exec::SUGGESTIONS
                .iter()
                .any(|s| s.alias == alias.as_str() && entry.path() == s.path)
        })
        .map(|(alias, entry)| format!("{alias}={}", entry.path()))
        .collect::<Vec<_>>()
        .join(", ");
    let custom = prompter.input(
        &Question::new("Custom entries (alias=/absolute/path, comma-separated; empty for none)"),
        &custom_current,
    )?;
    for pair in split_csv(&custom) {
        let Some((alias, path)) = pair.split_once('=') else {
            eprintln!("  Ignoring '{pair}' (expected alias=path).");
            continue;
        };
        let alias = alias.trim();
        let path = path.trim();
        if alias.is_empty() || path.is_empty() {
            eprintln!("  Ignoring '{pair}' (expected alias=path).");
            continue;
        }
        allowlist.insert(alias.to_string(), HostExecEntry::Simple(path.to_string()));
    }

    if allowlist.is_empty() {
        eprintln!("  host_exec needs at least one command; leaving it disabled.");
        return Ok(HostExecConfig::default());
    }

    let cwd_items = [
        "map     — translate the guest working directory",
        "home    — start commands in the host home",
        "refuse  — refuse a working directory",
    ];
    let cwd_default = match current.cwd {
        HostExecCwd::Map => 0,
        HostExecCwd::Home => 1,
        HostExecCwd::Refuse => 2,
    };
    let cwd_selection = prompter.select(
        &Question::new("host_exec working directory policy"),
        &cwd_items,
        cwd_default,
    )?;
    let cwd = match cwd_selection {
        0 => HostExecCwd::Map,
        1 => HostExecCwd::Home,
        _ => HostExecCwd::Refuse,
    };

    Ok(HostExecConfig {
        enabled: true,
        allowlist: Some(allowlist),
        cwd,
        approval: HostExecApproval::Never,
    })
}

pub(crate) fn builtin_cache_enabled(caches: &BuiltinCaches, name: &str) -> bool {
    match name {
        "cargo" => caches.cargo,
        "npm" => caches.npm,
        "pnpm" => caches.pnpm,
        "pip" => caches.pip,
        "uv" => caches.uv,
        "yarn" => caches.yarn,
        "bun" => caches.bun,
        "composer" => caches.composer,
        "maven" => caches.maven,
        "gradle" => caches.gradle,
        "ccache" => caches.ccache,
        "go" => caches.go,
        "rustup" => caches.rustup,
        "mbx" => caches.mbx,
        _ => false,
    }
}

pub(crate) fn set_builtin_cache(caches: &mut BuiltinCaches, name: &str, enabled: bool) {
    match name {
        "cargo" => caches.cargo = enabled,
        "npm" => caches.npm = enabled,
        "pnpm" => caches.pnpm = enabled,
        "pip" => caches.pip = enabled,
        "uv" => caches.uv = enabled,
        "yarn" => caches.yarn = enabled,
        "bun" => caches.bun = enabled,
        "composer" => caches.composer = enabled,
        "maven" => caches.maven = enabled,
        "gradle" => caches.gradle = enabled,
        "ccache" => caches.ccache = enabled,
        "go" => caches.go = enabled,
        "rustup" => caches.rustup = enabled,
        "mbx" => caches.mbx = enabled,
        _ => {}
    }
}

pub(crate) fn cache_hint(name: &str) -> &'static str {
    match name {
        "cargo" => "Rust registries",
        "npm" => "Node packages",
        "pnpm" => "pnpm store",
        "pip" => "Python packages",
        "uv" => "uv cache",
        "yarn" => "Yarn caches",
        "bun" => "Bun cache",
        "composer" => "PHP packages",
        "maven" => "Java packages",
        "gradle" => "Gradle caches",
        "ccache" => "C/C++ builds",
        "go" => "Go modules",
        "rustup" => "Rust toolchains",
        "mbx" => "mbx cache",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_cache_toggle_is_injective() {
        let mut caches = BuiltinCaches::default();
        for name in builtin_cache_list() {
            set_builtin_cache(&mut caches, name, true);
            assert!(builtin_cache_enabled(&caches, name), "{name}");
            set_builtin_cache(&mut caches, name, false);
            assert!(!builtin_cache_enabled(&caches, name), "{name}");
        }
    }

    #[test]
    fn host_exec_suggestions_are_unique_and_absolute() {
        let mut aliases = std::collections::BTreeSet::new();
        for suggestion in host_exec::SUGGESTIONS {
            assert!(aliases.insert(suggestion.alias), "{}", suggestion.alias);
            assert!(suggestion.path.starts_with('/'), "{}", suggestion.path);
        }
    }
}
