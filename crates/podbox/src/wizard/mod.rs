use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::config::{Config, ImageSource, ProjectLocator};
use crate::env::HostFacts;
use crate::profiles;

mod host_exec;
pub mod postures;
pub mod prompter;
mod prompts;
pub mod shell;
pub mod studio;
mod summary;

pub use postures::Posture;
pub use prompter::{DialoguerPrompter, Prompter, Question, ScriptedAnswer, ScriptedPrompter};
pub use shell::{ShellInfo, apply_shell_defaults, detect_host_shell};
pub use studio::{STUDIO_URL, decode_hash, decode_link, offer_studio, print_studio_url};

use prompts::ProfileChoice;

/// Result of the interactive wizard.
pub struct WizardResult {
    pub config: Config,
    pub name: String,
    pub confirmed: bool,
    /// The user accepted "Create now?" after the write confirmation.
    pub create_now: bool,
    /// Project mode: write `.podbox.toml` at this root instead of a
    /// global profile.
    pub project_root: Option<PathBuf>,
}

/// Knobs for [`run_wizard_with`] that are not per-question inputs.
#[derive(Debug, Clone, Default)]
pub struct WizardOptions {
    /// Print the config without writing anything (no draft is kept).
    pub ephemeral: bool,
    /// Where to persist the in-progress draft (`None` disables drafts;
    /// tests use this to stay hermetic).
    pub draft_path: Option<PathBuf>,
}

/// Default draft location: `$XDG_STATE_HOME/podbox/wizard-draft.toml`
/// (the `$HOME/.local/state` ladder when there is no state dir).
pub fn draft_path() -> PathBuf {
    let base = dirs::state_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .map(|home| home.join(".local").join("state"))
            .unwrap_or_else(|| PathBuf::from(".local/state"))
    });
    base.join("podbox").join("wizard-draft.toml")
}

/// Remove a saved draft (best-effort).
pub fn clear_draft(path: &Path) {
    drop(std::fs::remove_file(path)); // best effort: draft removal is best-effort by design (see fn doc)
}

/// Persist the partial config as the resumable draft (best-effort, mode
/// `0600`): called after each completed step so an interrupted run can
/// resume where it stopped instead of starting over.
fn save_draft(options: &WizardOptions, config: &Config) {
    let Some(path) = options.draft_path.as_deref() else {
        return;
    };
    let Ok(text) = crate::config::toml_string(config) else {
        return;
    };
    if let Some(parent) = path.parent() {
        drop(std::fs::create_dir_all(parent)); // best effort: draft persistence is best-effort by design (see save_draft doc)
    }
    #[cfg(unix)]
    if !path.exists() {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
        {
            drop(file.write_all(b"")); // best effort: draft persistence is best-effort by design (see save_draft doc)
        }
    }
    drop(crate::fsutil::write_atomic(path, text.as_bytes())); // best effort: draft persistence is best-effort by design (see save_draft doc)
}

/// Run the interactive init wizard on the real terminal.
///
/// Prompts default to whatever the selected profile already says, so
/// pressing Enter through the flow preserves it instead of resetting
/// every value to the engine default.
pub fn run_wizard(
    profiles_data: &[profiles::Profile],
    detected_shell: &shell::ShellInfo,
    ephemeral: bool,
) -> Result<WizardResult> {
    let mut prompter = DialoguerPrompter::new();
    let facts = HostFacts::gather();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let options = WizardOptions {
        ephemeral,
        draft_path: if ephemeral { None } else { Some(draft_path()) },
    };
    run_wizard_with(
        &mut prompter,
        profiles_data,
        detected_shell,
        &facts,
        &cwd,
        &options,
    )
}

/// [`run_wizard`] with the prompter, host facts, working directory, and
/// draft options injected — the seam tests drive.
pub fn run_wizard_with(
    prompter: &mut dyn Prompter,
    profiles_data: &[profiles::Profile],
    detected_shell: &shell::ShellInfo,
    facts: &HostFacts,
    cwd: &Path,
    options: &WizardOptions,
) -> Result<WizardResult> {
    println!("\nInteractive setup — press Enter to accept the default, Ctrl-C to cancel.");

    // Draft/resume: a previous interrupted run left a partial config.
    if let Some(draft) = options.draft_path.as_deref() {
        if draft.is_file() {
            let resume =
                prompter.confirm(&Question::new("Resume the unfinished wizard draft?"), true)?;
            if resume {
                let text = std::fs::read_to_string(draft)?;
                let config: Config = Config::parse(&text)?;
                let name = config.container.name.clone();
                return finish_wizard(
                    prompter,
                    config,
                    &name,
                    None,
                    detected_shell,
                    facts,
                    options,
                );
            }
        }
    }

    // Step 0 (project mode): inside a git repo, ask first where this
    // definition belongs.
    let project_root = prompt_project_vs_global(prompter, cwd)?;

    // Step 1: base — profile or custom image.
    let choice = prompts::prompt_profile(prompter, profiles_data)?;
    let from_profile = matches!(choice, ProfileChoice::Named(_));
    let (mut config, mut default_name) = match choice {
        ProfileChoice::Named(profile) => {
            let cfg: Config = toml::from_str(&profile.toml).map_err(|e| {
                anyhow::anyhow!("failed to parse profile '{}': {}", profile.name, e)
            })?;
            (cfg, profile.name.clone())
        }
        ProfileChoice::Custom => {
            let (cfg, name) = prompts::prompt_custom_image(prompter)?;
            (cfg, name)
        }
    };

    if let Some(root) = &project_root {
        crate::config::project::check_same_path_allowed(root)?;
        config.project.mount = crate::config::types::project::ProjectMount::SamePath;
        default_name = crate::config::project::derived_project_name(root);
    }

    // Step 2: name. Always asked; a renamed box gets a fresh home so two
    // boxes cannot share one, while keeping a profile's name keeps its
    // configured home.
    println!("\n── Container ──\n");
    let name = prompts::prompt_name(prompter, &default_name)?;
    let renamed = name != default_name;
    let default_home = if !from_profile || renamed {
        crate::config::expand_tilde(&format!("~/containers/{name}"))
    } else {
        config.container.home.clone()
    };
    config.container.home.clone_from(&default_home);
    config.container.name.clone_from(&name);
    config.image.name.clone_from(&name);

    // Step 3: posture — one choice pre-answering the integration surface.
    let posture = postures::prompt_posture(prompter)?;
    posture.apply(&mut config)?;
    save_draft(options, &config);

    // Step 4: shell (detected) and packages where the flow has not
    // offered them yet (custom images asked inside `prompt_custom_image`).
    let shell = prompts::prompt_shell(prompter, detected_shell, &config.container.shell)?;
    config.container.shell.clone_from(&shell.full_path);
    if !config
        .image
        .packages
        .install
        .iter()
        .any(|p| p == &shell.package_name)
    {
        config
            .image
            .packages
            .install
            .push(shell.package_name.clone());
    }
    if from_profile && matches!(config.image.source(), ImageSource::Build { .. }) {
        config.image.packages.install =
            prompts::prompt_packages(prompter, &config.image.packages.install)?;
    }
    save_draft(options, &config);

    // Custom posture starts with the container basics straight-line;
    // every other section is reached from the menu.
    if posture == Posture::Custom {
        prompts::prompt_container_section(prompter, &mut config)?;
        save_draft(options, &config);
    }

    finish_wizard(
        prompter,
        config,
        &name,
        project_root,
        detected_shell,
        facts,
        options,
    )
}

/// The section menu plus review: shared by the fresh flow and draft
/// resume.
fn finish_wizard(
    prompter: &mut dyn Prompter,
    mut config: Config,
    name: &str,
    project_root: Option<PathBuf>,
    detected_shell: &shell::ShellInfo,
    facts: &HostFacts,
    options: &WizardOptions,
) -> Result<WizardResult> {
    if config.container.shell.trim().is_empty() {
        apply_shell_defaults(&mut config, detected_shell);
    }
    section_menu(prompter, &mut config, facts, options)?;

    summary::print_reach_summary(&config);
    summary::print_summary(&config, name);
    let toml_str = crate::config::toml_string(&config)
        .map_err(|e| anyhow::anyhow!("failed to serialize config: {e}"))?;
    // An ephemeral run has nothing to write, so asking to write it would
    // be misleading; the caller prints the TOML and offers the Studio.
    let confirmed = options.ephemeral || prompts::prompt_write_confirm(prompter, &toml_str)?;
    let create_now = confirmed && !options.ephemeral && prompts::prompt_create_now(prompter)?;

    Ok(WizardResult {
        config,
        name: name.to_string(),
        confirmed,
        create_now,
        project_root,
    })
}

const SECTION_NAMES: [&str; 6] = [
    "Container",
    "Desktop",
    "Network",
    "Workflow",
    "Hardware",
    "Lifecycle",
];

/// The escape hatch after posture: pick a section to edit (each is an
/// independent prompt loop over the live config), or Finish.
fn section_menu(
    prompter: &mut dyn Prompter,
    config: &mut Config,
    facts: &HostFacts,
    options: &WizardOptions,
) -> Result<()> {
    let mut done = [false; SECTION_NAMES.len()];
    loop {
        let mut items: Vec<String> = SECTION_NAMES
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let mark = if done[index] { "[✔]" } else { "[ ]" };
                format!("{mark} {name}")
            })
            .collect();
        items.push("Finish".to_string());
        let refs: Vec<&str> = items.iter().map(String::as_str).collect();
        let selection = prompter.select(
            &Question::new("Select a section to edit, or Finish"),
            &refs,
            SECTION_NAMES.len(),
        )?;
        if selection == SECTION_NAMES.len() {
            break;
        }
        match selection {
            0 => prompts::prompt_container_section(prompter, config)?,
            1 => prompts::prompt_desktop_section(prompter, config, facts)?,
            2 => prompts::prompt_network_section(prompter, config)?,
            3 => prompts::prompt_workflow_section(prompter, config)?,
            4 => prompts::prompt_hardware_section(prompter, config)?,
            _ => prompts::prompt_lifecycle_section(prompter, config)?,
        }
        done[selection] = true;
        save_draft(options, config);
    }
    Ok(())
}

/// First question inside a git repository: project definition here, or a
/// global profile? An existing `.podbox.toml` makes the wizard edit it in
/// place without asking.
fn prompt_project_vs_global(prompter: &mut dyn Prompter, cwd: &Path) -> Result<Option<PathBuf>> {
    let Some(root) = project_candidate_root(cwd) else {
        return Ok(None);
    };
    if root.join(".podbox.toml").is_file() {
        return Ok(Some(root));
    }
    let selection = prompter.select(
        &Question::new("Create a project environment here (.podbox.toml) or a global profile?"),
        &["Project environment here (.podbox.toml)", "Global profile"],
        0,
    )?;
    Ok((selection == 0).then_some(root))
}

/// The directory a project definition would land in: the locator root
/// when one is found, else the nearest ancestor carrying `.git`.
fn project_candidate_root(cwd: &Path) -> Option<PathBuf> {
    if let Some(found) = ProjectLocator::find(cwd) {
        return Some(found.root);
    }
    cwd.ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}
