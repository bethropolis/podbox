use crate::config::{Config, ImageSource};
use crate::profiles;

mod host_exec;
mod prompts;
pub mod shell;
pub mod studio;
mod summary;

pub use shell::{ShellInfo, apply_shell_defaults, detect_host_shell};
pub use studio::{STUDIO_URL, offer_studio, print_studio_url};

/// Result of the interactive wizard.
pub struct WizardResult {
    pub config: Config,
    pub name: String,
    pub confirmed: bool,
}

enum ProfileChoice<'a> {
    Custom,
    Named(&'a profiles::Profile, bool),
}

/// Run the interactive init wizard.
///
/// Prompts default to whatever the selected profile already says, so
/// pressing Enter through the flow preserves it instead of resetting every
/// value to the engine default. Choosing a named profile and declining
/// customization keeps the profile intact and asks only for the name.
pub fn run_wizard(
    profiles_data: &[profiles::Profile],
    detected_shell: &shell::ShellInfo,
    ephemeral: bool,
) -> anyhow::Result<WizardResult> {
    println!("\nInteractive setup — press Enter to accept the default, Ctrl-C to cancel.");

    let choice = prompts::prompt_profile(profiles_data);
    let from_profile = matches!(choice, ProfileChoice::Named(..));
    let (mut config, default_name, customize) = match choice {
        ProfileChoice::Named(profile, customize) => {
            let cfg: Config = toml::from_str(&profile.toml).map_err(|e| {
                anyhow::anyhow!("failed to parse profile '{}': {}", profile.name, e)
            })?;
            (cfg, profile.name.clone(), customize)
        }
        ProfileChoice::Custom => {
            let (cfg, name) = prompts::prompt_custom_image()?;
            (cfg, name, true)
        }
    };

    // Phase 1: Container basics. The name is always asked; everything else
    // is only reviewed when the user opted into customization.
    println!("\n── Container ──\n");
    let name = prompts::prompt_name(&default_name)?;
    let renamed = name != default_name;
    // A fresh custom config starts on the embedded placeholder; a renamed
    // profile gets a fresh home so two boxes cannot share one. Keeping a
    // profile's name keeps its configured home.
    let default_home = if !from_profile || renamed {
        crate::config::expand_tilde(&format!("~/containers/{name}"))
    } else {
        config.container.home.clone()
    };
    config.container.home.clone_from(&default_home);
    config.container.name.clone_from(&name);
    config.image.name.clone_from(&name);

    if !customize {
        // Profile fast path: keep it exactly as-is. Only fill in a shell when
        // the profile left one out entirely.
        if config.container.shell.trim().is_empty() {
            apply_shell_defaults(&mut config, detected_shell);
        }
    } else {
        let shell = prompts::prompt_shell(detected_shell, &config.container.shell);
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

        // A named profile is the one flow that has not offered package
        // editing yet; custom images asked inside `prompt_custom_image`.
        if from_profile && matches!(config.image.source(), ImageSource::Build { .. }) {
            config.image.packages.install =
                prompts::prompt_packages(&config.image.packages.install)?;
        }

        config.container.home = prompts::prompt_home(&default_home)?;
        config.container.memory = prompts::prompt_memory(config.container.memory.as_deref());
        config.container.cpus = prompts::prompt_cpus(config.container.cpus.as_deref());
        config.container.mounts.extra =
            prompts::prompt_extra_mounts(&config.container.mounts.extra);

        // Phase 2: Desktop integration.
        println!("\n── Desktop integration ──\n");
        config.integration.wayland = prompts::prompt_wayland(config.integration.wayland);
        config.integration.x11 = prompts::prompt_x11(config.integration.x11);
        if config.integration.x11 && !config.integration.wayland {
            config.integration.wayland = true;
            println!("  X11 needs Wayland; enabling Wayland.");
        }
        config.integration.audio = prompts::prompt_audio(config.integration.audio);
        config.integration.dbus = prompts::prompt_dbus(config.integration.dbus);
        config.integration.gpu = prompts::prompt_gpu(config.integration.gpu);
        config.integration.sync_themes =
            prompts::confirm_default("Sync themes from host?", config.integration.sync_themes);
        config.integration.sync_icons =
            prompts::confirm_default("Sync icons from host?", config.integration.sync_icons);
        config.integration.sync_fonts =
            prompts::confirm_default("Sync fonts from host?", config.integration.sync_fonts);

        let extras = prompts::prompt_integration_extras(
            config.integration.notify,
            config.integration.clipboard,
            config.integration.xdg_open.enabled,
            config.integration.ssh_agent,
            config.integration.git_identity,
            config.integration.gpg_agent,
        );
        config.integration.notify = extras.0;
        config.integration.clipboard = extras.1;
        config.integration.xdg_open.enabled = extras.2;
        config.integration.ssh_agent = extras.3;
        config.integration.git_identity = extras.4;
        config.integration.gpg_agent = extras.5;

        config.integration.xdg_dirs = prompts::prompt_xdg_dirs(&config.integration.xdg_dirs);
        config.integration.export = prompts::prompt_export(&config.integration.export)?;

        // Phase 3: Network.
        println!("\n── Network ──\n");
        config.network = prompts::prompt_network(&config.network, config.integration.x11)?;

        // Phase 4: Workflow.
        println!("\n── Workflow ──\n");
        config.container.env.forward = prompts::prompt_env_forward(&config.container.env.forward)?;
        config.storage.shared_caches = prompts::prompt_shared_caches(&config.storage.shared_caches);
        config.integration.host_exec = prompts::prompt_host_exec(&config.integration.host_exec)?;

        // Phase 5: Hardware.
        println!("\n── Hardware ──\n");
        config.integration.hardware = prompts::prompt_hardware(&config.integration.hardware);

        // Phase 6: Lifecycle.
        println!("\n── Lifecycle ──\n");
        let (quadlet, autostart) =
            prompts::prompt_lifecycle(config.lifecycle.quadlet, config.lifecycle.autostart);
        config.lifecycle.quadlet = quadlet;
        config.lifecycle.autostart = autostart;
        config.lifecycle.on_stop = prompts::prompt_on_stop(config.lifecycle.on_stop);
        config.lifecycle.auto_update = prompts::prompt_auto_update(&config);
        config.lifecycle.auto_checkpoint =
            prompts::prompt_auto_checkpoint(config.lifecycle.auto_checkpoint);
    }

    // Phase 7: Review.
    summary::print_summary(&config, &name);
    let toml_str = crate::config::toml_string(&config)
        .map_err(|e| anyhow::anyhow!("failed to serialize config: {e}"))?;
    // An ephemeral run has nothing to write, so asking to write it would be
    // misleading; the caller prints the TOML and offers the Studio instead.
    let confirmed = ephemeral || summary::preview_and_confirm(&toml_str);

    Ok(WizardResult {
        config,
        name,
        confirmed,
    })
}
