//! The wizard's prompt family, split by phase: each submodule owns one
//! section of the wizard (container, desktop, network, workflow,
//! hardware, lifecycle, review) behind the same `prompts::…` surface
//! `wizard/mod.rs` already uses. Every prompt goes through
//! [`super::prompter::Prompter`], never `dialoguer` directly.

pub(super) mod container;
pub(super) mod desktop;
pub(super) mod hardware;
pub(super) mod lifecycle;
pub(super) mod network;
pub(super) mod review;
pub(super) mod workflow;

pub(super) use container::ProfileChoice;
pub(super) use container::{
    prompt_container_section, prompt_custom_image, prompt_name, prompt_packages, prompt_profile,
    prompt_shell,
};
pub(super) use desktop::prompt_desktop_section;
pub(super) use hardware::prompt_hardware_section;
pub(super) use lifecycle::prompt_lifecycle_section;
pub(super) use network::prompt_network_section;
pub(super) use review::{prompt_create_now, prompt_write_confirm};
pub(super) use workflow::prompt_workflow_section;

use anyhow::Result;

use super::prompter::{Prompter, Question};

/// `hostname`-style confirm with a caller-supplied default.
pub(super) fn confirm_default(
    prompter: &mut dyn Prompter,
    prompt: &str,
    default: bool,
) -> Result<bool> {
    prompter.confirm(&Question::new(prompt.to_string()), default)
}

/// Confirm variant carrying a consequence line for risky choices.
pub(super) fn confirm_risky(
    prompter: &mut dyn Prompter,
    prompt: &str,
    help: &str,
    default: bool,
) -> Result<bool> {
    prompter.confirm(
        &Question::with_help(prompt.to_string(), help.to_string()),
        default,
    )
}

/// Text input whose empty answer means "none".
pub(super) fn input_or_empty(
    prompter: &mut dyn Prompter,
    prompt: &str,
    default: &str,
) -> Result<Option<String>> {
    let value = prompter.input(&Question::new(prompt.to_string()), default)?;
    let value = value.trim().to_string();
    Ok((!value.is_empty()).then_some(value))
}

/// Split a list input on commas **or** whitespace ("git, ripgrep fd").
pub(super) fn split_list(input: &str) -> Vec<String> {
    input
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

/// Split on commas only (paths and `alias=path` pairs may contain spaces).
pub(super) fn split_csv(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

/// Print the parsed result of a list input ("3 packages: git, …").
pub(super) fn print_list(label: &str, items: &[String]) {
    if items.is_empty() {
        println!("  0 {label}");
    } else {
        println!("  {} {label}: {}", items.len(), items.join(", "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_csv_trims_and_drops_empty_values() {
        assert_eq!(
            split_csv(" 8080:80, ,3000:3000 "),
            vec!["8080:80", "3000:3000"]
        );
        assert!(split_csv("  ,  ").is_empty());
    }

    #[test]
    fn split_list_accepts_commas_spaces_and_mixed() {
        assert_eq!(split_list("git, ripgrep"), vec!["git", "ripgrep"]);
        assert_eq!(split_list("git ripgrep"), vec!["git", "ripgrep"]);
        assert_eq!(split_list("git,ripgrep fd"), vec!["git", "ripgrep", "fd"]);
        assert!(split_list("  , ").is_empty());
    }
}
