//! The wizard's prompting seam.
//!
//! Every wizard question goes through [`Prompter`] so the whole flow can be
//! driven by a [`ScriptedPrompter`] in tests. [`DialoguerPrompter`] preserves
//! the historical `dialoguer` behaviour (same themes and prompt text);
//! `NO_COLOR` selects dialoguer's plain theme instead of the colourful one
//! (the `console` crate already honours `NO_COLOR` for styled output, but
//! being explicit keeps prompt chrome colour-free too).

use std::collections::VecDeque;

use anyhow::{Result, bail};

/// One wizard question: the prompt line plus an optional consequence/help
/// line printed above it (used for isolation-reducing choices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub prompt: String,
    pub help: Option<String>,
}

impl Question {
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            help: None,
        }
    }

    pub fn with_help(prompt: impl Into<String>, help: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            help: Some(help.into()),
        }
    }
}

/// The four question shapes the wizard asks. Object-safe by design: the
/// wizard threads one `&mut dyn Prompter` through every phase.
pub trait Prompter {
    fn select(&mut self, q: &Question, items: &[&str], default: usize) -> Result<usize>;
    fn multiselect(
        &mut self,
        q: &Question,
        items: &[&str],
        defaults: &[bool],
    ) -> Result<Vec<usize>>;
    fn input(&mut self, q: &Question, default: &str) -> Result<String>;
    fn confirm(&mut self, q: &Question, default: bool) -> Result<bool>;
}

fn print_help(q: &Question) {
    if let Some(help) = &q.help {
        println!("  {help}");
    }
}

fn do_select<T: dialoguer::theme::Theme>(
    theme: &T,
    q: &Question,
    items: &[&str],
    default: usize,
) -> Result<usize> {
    print_help(q);
    Ok(dialoguer::Select::with_theme(theme)
        .with_prompt(q.prompt.clone())
        .items(items)
        .default(default)
        .interact()?)
}

fn do_multiselect<T: dialoguer::theme::Theme>(
    theme: &T,
    q: &Question,
    items: &[&str],
    defaults: &[bool],
) -> Result<Vec<usize>> {
    print_help(q);
    Ok(dialoguer::MultiSelect::with_theme(theme)
        .with_prompt(q.prompt.clone())
        .items(items)
        .defaults(defaults)
        .interact()?)
}

fn do_input<T: dialoguer::theme::Theme>(theme: &T, q: &Question, default: &str) -> Result<String> {
    print_help(q);
    Ok(dialoguer::Input::with_theme(theme)
        .with_prompt(q.prompt.clone())
        .default(default.to_string())
        .interact_text()?)
}

fn do_confirm<T: dialoguer::theme::Theme>(theme: &T, q: &Question, default: bool) -> Result<bool> {
    print_help(q);
    Ok(dialoguer::Confirm::with_theme(theme)
        .with_prompt(q.prompt.clone())
        .default(default)
        .interact()?)
}

/// The real terminal prompter (dialoguer). See the module docs for the
/// `NO_COLOR` behaviour.
pub struct DialoguerPrompter {
    no_color: bool,
}

impl DialoguerPrompter {
    pub fn new() -> Self {
        Self {
            no_color: std::env::var_os("NO_COLOR").is_some(),
        }
    }

    /// Force the plain theme (tests).
    pub fn with_no_color(no_color: bool) -> Self {
        Self { no_color }
    }
}

impl Default for DialoguerPrompter {
    fn default() -> Self {
        Self::new()
    }
}

impl Prompter for DialoguerPrompter {
    fn select(&mut self, q: &Question, items: &[&str], default: usize) -> Result<usize> {
        if self.no_color {
            do_select(&dialoguer::theme::SimpleTheme, q, items, default)
        } else {
            do_select(
                &dialoguer::theme::ColorfulTheme::default(),
                q,
                items,
                default,
            )
        }
    }

    fn multiselect(
        &mut self,
        q: &Question,
        items: &[&str],
        defaults: &[bool],
    ) -> Result<Vec<usize>> {
        if self.no_color {
            do_multiselect(&dialoguer::theme::SimpleTheme, q, items, defaults)
        } else {
            do_multiselect(
                &dialoguer::theme::ColorfulTheme::default(),
                q,
                items,
                defaults,
            )
        }
    }

    fn input(&mut self, q: &Question, default: &str) -> Result<String> {
        if self.no_color {
            do_input(&dialoguer::theme::SimpleTheme, q, default)
        } else {
            do_input(&dialoguer::theme::ColorfulTheme::default(), q, default)
        }
    }

    fn confirm(&mut self, q: &Question, default: bool) -> Result<bool> {
        if self.no_color {
            do_confirm(&dialoguer::theme::SimpleTheme, q, default)
        } else {
            do_confirm(&dialoguer::theme::ColorfulTheme::default(), q, default)
        }
    }
}

/// One canned answer for [`ScriptedPrompter`], in question order. An empty
/// `Input` string means "press Enter": the question's default is returned,
/// exactly as on a real terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptedAnswer {
    Select(usize),
    Multi(Vec<usize>),
    Input(String),
    Confirm(bool),
}

/// Test prompter: pops canned answers in order and fails loudly on
/// exhaustion or shape mismatch, naming the offending prompt.
pub struct ScriptedPrompter {
    answers: VecDeque<ScriptedAnswer>,
}

impl ScriptedPrompter {
    pub fn new(answers: Vec<ScriptedAnswer>) -> Self {
        Self {
            answers: answers.into(),
        }
    }

    /// Answers not yet consumed; `0` means the script matched the flow.
    pub fn remaining(&self) -> usize {
        self.answers.len()
    }

    /// Error unless every scripted answer was consumed.
    pub fn finish(&self) -> Result<()> {
        if self.answers.is_empty() {
            Ok(())
        } else {
            bail!(
                "scripted prompter: {} answer(s) left over: {:?}",
                self.answers.len(),
                self.answers
            )
        }
    }

    fn next(&mut self, q: &Question, shape: &str) -> Result<ScriptedAnswer> {
        self.answers.pop_front().ok_or_else(|| {
            anyhow::anyhow!(
                "scripted prompter exhausted at {shape} prompt '{}'",
                q.prompt
            )
        })
    }
}

impl Prompter for ScriptedPrompter {
    fn select(&mut self, q: &Question, items: &[&str], _default: usize) -> Result<usize> {
        match self.next(q, "select")? {
            ScriptedAnswer::Select(index) => {
                if index >= items.len() {
                    bail!(
                        "scripted select index {index} out of range ({} items) for prompt '{}'",
                        items.len(),
                        q.prompt
                    );
                }
                Ok(index)
            }
            other => bail!(
                "scripted answer mismatch for select prompt '{}': expected Select, got {other:?}",
                q.prompt
            ),
        }
    }

    fn multiselect(
        &mut self,
        q: &Question,
        items: &[&str],
        _defaults: &[bool],
    ) -> Result<Vec<usize>> {
        match self.next(q, "multiselect")? {
            ScriptedAnswer::Multi(indices) => {
                if let Some(bad) = indices.iter().find(|i| **i >= items.len()) {
                    bail!(
                        "scripted multiselect index {bad} out of range ({} items) for prompt '{}'",
                        items.len(),
                        q.prompt
                    );
                }
                Ok(indices)
            }
            other => bail!(
                "scripted answer mismatch for multiselect prompt '{}': expected Multi, got {other:?}",
                q.prompt
            ),
        }
    }

    fn input(&mut self, q: &Question, default: &str) -> Result<String> {
        match self.next(q, "input")? {
            ScriptedAnswer::Input(value) => Ok(if value.is_empty() {
                default.to_string()
            } else {
                value
            }),
            other => bail!(
                "scripted answer mismatch for input prompt '{}': expected Input, got {other:?}",
                q.prompt
            ),
        }
    }

    fn confirm(&mut self, q: &Question, _default: bool) -> Result<bool> {
        match self.next(q, "confirm")? {
            ScriptedAnswer::Confirm(value) => Ok(value),
            other => bail!(
                "scripted answer mismatch for confirm prompt '{}': expected Confirm, got {other:?}",
                q.prompt
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask_input(p: &mut ScriptedPrompter) -> Result<String> {
        p.input(&Question::new("Name?"), "default-name")
    }

    #[test]
    fn scripted_input_empty_means_default() {
        let mut p = ScriptedPrompter::new(vec![ScriptedAnswer::Input(String::new())]);
        assert_eq!(ask_input(&mut p).unwrap(), "default-name");
        p.finish().unwrap();
    }

    #[test]
    fn scripted_mismatch_and_exhaustion_are_errors() {
        let mut p = ScriptedPrompter::new(vec![ScriptedAnswer::Confirm(true)]);
        let err = ask_input(&mut p).unwrap_err();
        assert!(err.to_string().contains("mismatch"), "{err}");

        let mut p = ScriptedPrompter::new(vec![]);
        let err = ask_input(&mut p).unwrap_err();
        assert!(err.to_string().contains("exhausted"), "{err}");
    }

    #[test]
    fn scripted_select_validates_the_index() {
        let mut p = ScriptedPrompter::new(vec![ScriptedAnswer::Select(9)]);
        let err = p
            .select(&Question::new("Pick"), &["a", "b"], 0)
            .unwrap_err();
        assert!(err.to_string().contains("out of range"), "{err}");
    }
}
