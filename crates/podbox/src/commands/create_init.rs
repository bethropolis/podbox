//! `podbox init`: interactively or non-interactively scaffold a new
//! container config (wizard, profile, or base-image forms).
//!
//! Extracted verbatim from `commands/create.rs`; re-exported from
//! `create` so `commands::create::run_init` keeps resolving.

use std::path::{Path, PathBuf};

use anyhow::Result;

use podbox::codegen::distros;
use podbox::config::project::{TrustStore, canonical_project_path, risk_surface_hash};
use podbox::config::{self, Config};

use super::create::{derive_container_name, detect_package_manager, read_profile_content};

/// Canonical TOML export lives with the config (shared with the wasm
/// Studio bindings), so what `podbox init` writes and what Studio
/// generates cannot drift apart.
fn toml_string(config: &Config) -> Result<String> {
    podbox::config::toml_string(config)
}

/// Apply a (possibly new) name to a profile config. A renamed box needs a
/// fresh home or two boxes from the same profile would share it.
fn apply_profile_name(cfg: &mut Config, container_name: &str) {
    let renamed = container_name != cfg.container.name;
    cfg.container.name.clone_from(&container_name.to_owned());
    cfg.image.name.clone_from(&container_name.to_owned());
    if renamed {
        cfg.container.home = config::default_home(container_name);
    }
}

/// Placeholder schema URL written as the `#:schema` header of a
/// project-local definition. The real schema document is served by the
/// website; until it exists this constant is the single place to update.
pub(crate) const SCHEMA_HEADER_URL: &str = "https://podbox.dev/schema/podbox.schema.json";

/// All `podbox init` options, including the non-interactive flag forms
/// (`--yes`, `--base`, `--posture`, `--answers`, `--from-link`).
pub struct InitOptions {
    pub dry_run: bool,
    pub image: Option<String>,
    pub name: Option<String>,
    pub interactive: bool,
    pub profile: Option<String>,
    pub print_url: bool,
    pub ephemeral: bool,
    pub local: bool,
    pub yes: bool,
    pub base: Option<String>,
    pub posture: Option<String>,
    pub answers: Option<PathBuf>,
    pub from_link: Option<String>,
    pub from_studio_hash: Option<String>,
}

/// Initialize a new container config (historical positional form;
/// prefer [`run_init_with_options`] for the flag forms).
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one init option threaded from the CLI payload"
)]
pub fn run_init(
    dry_run: bool,
    image: Option<&str>,
    name: Option<&str>,
    interactive: bool,
    profile: Option<&str>,
    print_url: bool,
    ephemeral: bool,
    local: bool,
) -> Result<()> {
    run_init_with_options(InitOptions {
        dry_run,
        image: image.map(str::to_string),
        name: name.map(str::to_string),
        interactive,
        profile: profile.map(str::to_string),
        print_url,
        ephemeral,
        local,
        yes: false,
        base: None,
        posture: None,
        answers: None,
        from_link: None,
        from_studio_hash: None,
    })
}

/// Initialize a new container config from [`InitOptions`].
pub fn run_init_with_options(opts: InitOptions) -> Result<()> {
    let InitOptions {
        dry_run,
        image: image_opt,
        name: name_opt,
        interactive,
        profile: profile_opt,
        print_url,
        ephemeral,
        local,
        yes,
        base: base_flag,
        posture: posture_flag,
        answers,
        from_link,
        from_studio_hash,
    } = opts;
    let name = name_opt.as_deref();
    let profile = profile_opt.as_deref();
    let shell_info = podbox::wizard::detect_host_shell();
    if !shell_info.detected && !interactive {
        eprintln!("Note: $SHELL not set or unrecognized, defaulting to bash.");
    }

    // Non-interactive flag forms never mix with the wizard: `-i` needs a
    // terminal and asks everything itself.
    if interactive
        && (yes
            || posture_flag.is_some()
            || answers.is_some()
            || from_link.is_some()
            || from_studio_hash.is_some())
    {
        anyhow::bail!(
            "--yes/--posture/--answers/--from-link cannot be combined with --interactive"
        );
    }
    let image = image_opt.as_deref();
    if let (Some(flag_base), Some(positional)) = (&base_flag, image)
        && flag_base.as_str() != positional
    {
        anyhow::bail!(
            "--base '{flag_base}' and the positional image '{positional}' disagree; pass only one"
        );
    }
    // `--base` is the flagged spelling of the positional image.
    let image = base_flag.as_deref().or(image);

    if from_link.is_some() || from_studio_hash.is_some() {
        return run_init_from_studio(
            dry_run,
            ephemeral,
            print_url,
            local,
            name,
            from_link.as_deref(),
            from_studio_hash.as_deref(),
            &shell_info,
        );
    }
    if let Some(answers_path) = &answers {
        return run_init_answers(
            dry_run,
            ephemeral,
            print_url,
            local,
            name,
            profile,
            image,
            answers_path,
            &shell_info,
        );
    }

    if local {
        if interactive {
            anyhow::bail!("--local cannot be combined with --interactive");
        }
        return run_init_local(
            dry_run,
            image,
            name,
            profile,
            print_url,
            ephemeral,
            posture_flag.as_deref(),
            &shell_info,
        );
    }

    if interactive {
        if !distros::is_tty() {
            anyhow::bail!("--interactive requires a TTY (stdin is not a terminal)");
        }
        let profiles = podbox::profiles::all();
        let facts = podbox::env::HostFacts::gather();
        let mut prompter = podbox::wizard::DialoguerPrompter::new();
        let cwd = std::env::current_dir()?;
        let wizard_options = podbox::wizard::WizardOptions {
            ephemeral,
            draft_path: if ephemeral {
                None
            } else {
                Some(podbox::wizard::draft_path())
            },
        };
        let result = podbox::wizard::run_wizard_with(
            &mut prompter,
            &profiles,
            &shell_info,
            &facts,
            &cwd,
            &wizard_options,
        )?;
        let toml = toml_string(&result.config)?;
        if ephemeral {
            result.config.validate()?;
            println!("Ephemeral config (not written):\n{toml}");
            podbox::wizard::offer_studio(&toml, print_url);
            return Ok(());
        }
        if !result.confirmed {
            println!("{toml}");
            if print_url {
                podbox::wizard::print_studio_url(&toml);
            }
            return Ok(());
        }
        // Project mode: write `.podbox.toml` at the chosen root (the
        // wizard's review already showed the full TOML, so an existing
        // definition may be overwritten) and trust the file just
        // authored. `podbox up` is the create path for projects.
        if let Some(root) = &result.project_root {
            write_project_config(&result.config, root, dry_run, false, print_url, true, true)?;
            if let Some(draft) = &wizard_options.draft_path {
                podbox::wizard::clear_draft(draft);
            }
            println!("Next: `podbox up`.");
            return Ok(());
        }

        let config_dir = config::profiles_dir();
        let config_path = config_dir.join(format!("{}.toml", result.name));
        if config::find_config_path(&result.name).is_some() && !dry_run {
            anyhow::bail!(
                "Config already exists at '{}'. Remove it first.",
                config_path.display()
            );
        }
        if dry_run {
            println!("Would write to: {}", config_path.display());
            println!("---\n{toml}");
            if print_url {
                podbox::wizard::print_studio_url(&toml);
            }
            return Ok(());
        }
        std::fs::create_dir_all(&config_dir)?;
        result.config.validate()?;
        podbox::fsutil::write_atomic(&config_path, toml.as_bytes())?;
        println!("Created: {}", config_path.display());
        println!(
            "Next: `podbox start -C {}`, then `podbox enter {}`.",
            result.name, result.name
        );
        if let Some(draft) = &wizard_options.draft_path {
            podbox::wizard::clear_draft(draft);
        }
        if result.create_now {
            // Same create path `podbox create <name>` runs (build,
            // enable, start). Dry-run returned above, so nothing
            // state-changing hides behind `--dry-run`.
            super::create::run_create(
                false,
                Some(&result.name),
                None,
                Some(&result.name),
                None,
                false,
                false,
                true,
            )?;
            return Ok(());
        }
        podbox::wizard::offer_studio(&toml, print_url);
        return Ok(());
    }

    if yes || posture_flag.is_some() {
        return run_init_flagged(
            dry_run,
            ephemeral,
            print_url,
            name,
            profile,
            image,
            posture_flag.as_deref(),
            &shell_info,
        );
    }

    if let Some(p) = profile {
        let profile_content = read_profile_content(p)?;
        // Resolve `extends` relative to a real file when the profile came
        // from disk; bundled profiles are self-contained.
        let profile_path = if p.contains('/') || p.contains('\\') {
            Some(PathBuf::from(p))
        } else {
            config::find_config_path(p)
        };
        let mut cfg = match profile_path {
            Some(path) => Config::parse_with_source(&path, &profile_content)?,
            None => Config::parse(&profile_content)?,
        };
        podbox::wizard::apply_shell_defaults(&mut cfg, &shell_info);
        let container_name = name.unwrap_or(&cfg.container.name).to_string();
        apply_profile_name(&mut cfg, &container_name);
        let toml_str = toml_string(&cfg)?;
        let config_dir = config::profiles_dir();
        let config_path = config_dir.join(format!("{container_name}.toml"));

        if ephemeral {
            println!("Ephemeral config (not written):\n{toml_str}");
            if print_url {
                podbox::wizard::print_studio_url(&toml_str);
            }
            return Ok(());
        }

        if config::find_config_path(&container_name).is_some() && !dry_run {
            anyhow::bail!(
                "Config already exists at '{}'. Remove it first or use a different name.",
                config_path.display()
            );
        }

        if dry_run {
            println!("Would create: {}", config_path.display());
            println!("---\n{toml_str}");
            if print_url {
                podbox::wizard::print_studio_url(&toml_str);
            }
            return Ok(());
        }

        std::fs::create_dir_all(&config_dir)?;
        podbox::fsutil::write_atomic(&config_path, toml_str.as_bytes())?;
        println!("Created config: {}", config_path.display());
        println!();
        println!(
            "Profile created! Run `podbox create {container_name}` or `podbox start` to spin it up."
        );
        if print_url {
            podbox::wizard::print_studio_url(&toml_str);
        }
        return Ok(());
    }

    if image.is_none() {
        let profiles = podbox::profiles::all();
        println!("Available profiles:");
        for p in &profiles {
            println!("  {:<8} {}  —  {}", p.name, p.label, p.description);
        }
        println!();
        println!("Usage:");
        println!("  podbox init <image>         Create a custom container (e.g. fedora:44)");
        println!("  podbox init --profile <name>  Create from a prebuilt profile");
        println!("  podbox init -i               Interactive wizard");
        anyhow::bail!("Specify a base image or use --profile.");
    }

    let base = image.unwrap();
    let container_name = derive_container_name(base, name);

    let mut cfg = Config::embedded();
    cfg.image.base = base.to_string();
    cfg.image.name.clone_from(&container_name);
    cfg.container.name.clone_from(&container_name);
    cfg.container.home = podbox::config::default_home(&container_name);
    cfg.image.packages.manager = Some(detect_package_manager(base));

    cfg.container.shell.clear();
    podbox::wizard::apply_shell_defaults(&mut cfg, &shell_info);
    cfg.validate()?;
    let toml_str = toml_string(&cfg)?;
    let config_dir = config::profiles_dir();
    let config_path = config_dir.join(format!("{container_name}.toml"));

    if ephemeral {
        println!("Ephemeral config (not written):\n{toml_str}");
        if print_url {
            podbox::wizard::print_studio_url(&toml_str);
        }
        return Ok(());
    }

    if config::find_config_path(&container_name).is_some() && !dry_run {
        let alt = format!("{container_name}-alt");
        anyhow::bail!(
            "Config already exists at '{}'.\n\
             Use --name to specify a different name (e.g. --name {}).",
            config_path.display(),
            alt
        );
    }

    if dry_run {
        println!("Would create: {}", config_path.display());
        println!("---\n{toml_str}");
        if print_url {
            podbox::wizard::print_studio_url(&toml_str);
        }
        return Ok(());
    }

    std::fs::create_dir_all(&config_dir)?;
    std::fs::write(&config_path, &toml_str)?;
    println!("Created config: {}", config_path.display());
    println!();
    println!(
        "Container created! Run `podbox create {container_name}` or `podbox start` to spin it up."
    );
    if print_url {
        podbox::wizard::print_studio_url(&toml_str);
    }

    Ok(())
}

/// The base config the flagged/`--answers` forms start from: a named
/// profile when given, else the embedded default with `--base`/image
/// applied.
fn base_config(profile: Option<&str>, image: Option<&str>) -> Result<Config> {
    match profile {
        Some(p) => {
            let profile_content = read_profile_content(p)?;
            let profile_path = if p.contains('/') || p.contains('\\') {
                Some(PathBuf::from(p))
            } else {
                config::find_config_path(p)
            };
            match profile_path {
                Some(path) => Config::parse_with_source(&path, &profile_content),
                None => Config::parse(&profile_content),
            }
        }
        None => {
            let mut cfg = Config::embedded();
            if let Some(base) = image {
                cfg.image.base = base.to_string();
                cfg.image.packages.manager = Some(detect_package_manager(base));
            }
            Ok(cfg)
        }
    }
}

fn parse_posture_flag(posture_name: &str) -> Result<podbox::wizard::Posture> {
    podbox::wizard::Posture::parse(posture_name).ok_or_else(|| {
        anyhow::anyhow!(
            "unknown posture '{posture_name}' (expected isolated, desktop, dev, or custom)"
        )
    })
}

/// Write a global profile config, honouring ephemeral/dry-run/exists
/// exactly like the positional profile branch.
fn write_global_config(
    cfg: &Config,
    container_name: &str,
    dry_run: bool,
    ephemeral: bool,
    print_url: bool,
) -> Result<()> {
    let toml_str = toml_string(cfg)?;
    if ephemeral {
        println!("Ephemeral config (not written):\n{toml_str}");
        if print_url {
            podbox::wizard::print_studio_url(&toml_str);
        }
        return Ok(());
    }
    let config_dir = config::profiles_dir();
    let config_path = config_dir.join(format!("{container_name}.toml"));
    if config::find_config_path(container_name).is_some() && !dry_run {
        anyhow::bail!(
            "Config already exists at '{}'. Remove it first or use a different name.",
            config_path.display()
        );
    }
    if dry_run {
        println!("Would create: {}", config_path.display());
        println!("---\n{toml_str}");
        if print_url {
            podbox::wizard::print_studio_url(&toml_str);
        }
        return Ok(());
    }
    std::fs::create_dir_all(&config_dir)?;
    cfg.validate()?;
    podbox::fsutil::write_atomic(&config_path, toml_str.as_bytes())?;
    println!("Created config: {}", config_path.display());
    println!("Next: `podbox create {container_name}` or `podbox start` to spin it up.");
    if print_url {
        podbox::wizard::print_studio_url(&toml_str);
    }
    Ok(())
}

/// Record trust for a project file this very command just wrote: the
/// author is the user at the keyboard, so the first `podbox up` must not
/// stop to ask again.
fn record_trust_for(path: &Path, root: &Path, cfg: &Config) -> Result<()> {
    let canonical = canonical_project_path(path);
    let hash = risk_surface_hash(cfg, root)?;
    let mut store = TrustStore::load()?;
    store.record(&canonical.to_string_lossy(), &hash);
    store.save()?;
    println!(
        "Trusted {} (surface {})",
        path.display(),
        &hash[..12.min(hash.len())]
    );
    Ok(())
}

/// Write `.podbox.toml` under `root` (schema header, git-excluded local
/// override, optional trust record for the just-authored surface).
fn write_project_config(
    cfg: &Config,
    root: &Path,
    dry_run: bool,
    ephemeral: bool,
    print_url: bool,
    allow_overwrite: bool,
    record_trust: bool,
) -> Result<()> {
    let target = root.join(".podbox.toml");
    let mut text = format!("#:schema {SCHEMA_HEADER_URL}\n");
    text.push_str(&toml_string(cfg)?);

    if ephemeral {
        println!("Ephemeral config (not written):\n{text}");
        if print_url {
            podbox::wizard::print_studio_url(&text);
        }
        return Ok(());
    }
    if dry_run {
        podbox::ui::would(&format!("write project definition to {}", target.display()));
        println!("---\n{text}");
        return Ok(());
    }
    if target.is_file() && !allow_overwrite {
        anyhow::bail!(
            "A project definition already exists at '{}'. Remove it first or edit it in place.",
            target.display()
        );
    }
    podbox::fsutil::write_atomic(&target, text.as_bytes())?;
    append_local_override_to_git_exclude(root)?;
    if record_trust {
        record_trust_for(&target, root, cfg)?;
    }
    println!("Created project definition: {}", target.display());
    if print_url {
        podbox::wizard::print_studio_url(&text);
    }
    Ok(())
}

/// `podbox init --yes [--base …] [--name …] [--posture …]`: the
/// non-interactive twin of the wizard. Defaults come from the profile /
/// embedded base; `--yes` alone accepts them unchanged.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one init option threaded from the CLI payload"
)]
fn run_init_flagged(
    dry_run: bool,
    ephemeral: bool,
    print_url: bool,
    name: Option<&str>,
    profile: Option<&str>,
    image: Option<&str>,
    posture_flag: Option<&str>,
    shell_info: &podbox::wizard::ShellInfo,
) -> Result<()> {
    let mut cfg = base_config(profile, image)?;
    let container_name = match name {
        Some(n) => n.to_string(),
        None if profile.is_some() => cfg.container.name.clone(),
        None => derive_container_name(image.unwrap_or("fedora:44"), None),
    };
    apply_profile_name(&mut cfg, &container_name);
    if let Some(posture_name) = posture_flag {
        parse_posture_flag(posture_name)?.apply(&mut cfg)?;
    }
    podbox::wizard::apply_shell_defaults(&mut cfg, shell_info);
    cfg.validate()?;
    write_global_config(&cfg, &container_name, dry_run, ephemeral, print_url)
}

/// `podbox init --answers <FILE>`: merge the answers TOML fragment over
/// the `--profile`/embedded base and write the result without prompting.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one init option threaded from the CLI payload"
)]
fn run_init_answers(
    dry_run: bool,
    ephemeral: bool,
    print_url: bool,
    local: bool,
    name: Option<&str>,
    profile: Option<&str>,
    image: Option<&str>,
    answers_path: &Path,
    shell_info: &podbox::wizard::ShellInfo,
) -> Result<()> {
    let text = std::fs::read_to_string(answers_path).map_err(|e| {
        anyhow::anyhow!(
            "failed to read answers file '{}': {e}",
            answers_path.display()
        )
    })?;
    let overlay: toml::Value = toml::from_str(&text).map_err(|e| {
        anyhow::anyhow!(
            "failed to parse answers file '{}': {e}",
            answers_path.display()
        )
    })?;
    let base_cfg = base_config(profile, image)?;
    let mut base: toml::Value = toml::from_str(&toml_string(&base_cfg)?)?;
    config::merge::merge_toml_values(&mut base, overlay);
    let mut cfg = Config::parse(&toml::to_string(&base)?)?;
    let container_name = name
        .map(str::to_string)
        .unwrap_or_else(|| cfg.container.name.clone());
    apply_profile_name(&mut cfg, &container_name);
    podbox::wizard::apply_shell_defaults(&mut cfg, shell_info);
    cfg.validate()?;
    if local {
        let cwd = std::env::current_dir()?;
        cfg.project.mount = podbox::config::types::project::ProjectMount::SamePath;
        write_project_config(&cfg, &cwd, dry_run, ephemeral, print_url, false, true)
    } else {
        write_global_config(&cfg, &container_name, dry_run, ephemeral, print_url)
    }
}

/// `podbox init --from-link <URL>` / `--from-studio-hash <HASH>`: decode
/// the Studio share payload and write it as a named profile.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one init option threaded from the CLI payload"
)]
fn run_init_from_studio(
    dry_run: bool,
    ephemeral: bool,
    print_url: bool,
    local: bool,
    name: Option<&str>,
    from_link: Option<&str>,
    from_studio_hash: Option<&str>,
    shell_info: &podbox::wizard::ShellInfo,
) -> Result<()> {
    let text = match (from_link, from_studio_hash) {
        (Some(link), _) => podbox::wizard::studio::decode_link(link)?,
        (None, Some(hash)) => podbox::wizard::studio::decode_hash(hash)?,
        (None, None) => anyhow::bail!("--from-link or --from-studio-hash requires a value"),
    };
    let mut cfg = Config::parse(&text)?;
    let container_name = name
        .map(str::to_string)
        .unwrap_or_else(|| cfg.container.name.clone());
    apply_profile_name(&mut cfg, &container_name);
    podbox::wizard::apply_shell_defaults(&mut cfg, shell_info);
    cfg.validate()?;
    if local {
        let cwd = std::env::current_dir()?;
        cfg.project.mount = podbox::config::types::project::ProjectMount::SamePath;
        write_project_config(&cfg, &cwd, dry_run, ephemeral, print_url, false, true)
    } else {
        write_global_config(&cfg, &container_name, dry_run, ephemeral, print_url)
    }
}

/// `podbox init --local`: scaffold `.podbox.toml` in the current
/// directory — a project-local definition with an explicit derived name
/// and an explicit same-path mount — and git-exclude the per-machine
/// `.podbox.local.toml` override (`.git/info/exclude`, never `.gitignore`).
#[expect(
    clippy::too_many_arguments,
    reason = "init --local options are threaded individually from the CLI payload"
)]
fn run_init_local(
    dry_run: bool,
    image: Option<&str>,
    name: Option<&str>,
    profile: Option<&str>,
    print_url: bool,
    ephemeral: bool,
    posture_flag: Option<&str>,
    shell_info: &podbox::wizard::ShellInfo,
) -> Result<()> {
    use std::fmt::Write as _;
    let cwd = std::env::current_dir()?;
    let target = cwd.join(".podbox.toml");
    if target.is_file() && !dry_run && !ephemeral {
        anyhow::bail!(
            "A project definition already exists at '{}'. Remove it first or edit it in place.",
            target.display()
        );
    }
    let container_name = name
        .map(str::to_string)
        .unwrap_or_else(|| podbox::config::project::derived_project_name(&cwd));
    config::validate_container_name("container", &container_name)?;

    let mut cfg = match profile {
        Some(p) => {
            let profile_content = read_profile_content(p)?;
            let profile_path = if p.contains('/') || p.contains('\\') {
                Some(PathBuf::from(p))
            } else {
                config::find_config_path(p)
            };
            match profile_path {
                Some(path) => Config::parse_with_source(&path, &profile_content)?,
                None => Config::parse(&profile_content)?,
            }
        }
        None => Config::embedded(),
    };
    apply_profile_name(&mut cfg, &container_name);
    if let Some(base) = image {
        cfg.image.base = base.to_string();
    }
    if let Some(posture_name) = posture_flag {
        parse_posture_flag(posture_name)?.apply(&mut cfg)?;
    }
    // Shell defaults mirror the profile/image branches above.
    podbox::wizard::apply_shell_defaults(&mut cfg, shell_info);
    // Explicit name + explicit mount: the file is self-describing, and the
    // derived-name rule in resolution only fires when a name is absent.
    cfg.project.mount = podbox::config::types::project::ProjectMount::SamePath;
    cfg.validate()?;

    let mut text = format!("#:schema {SCHEMA_HEADER_URL}\n");
    if let Some((marker, language, suggestion)) = repo_base_hint(&cwd) {
        let _written = writeln!(
            // best effort: writing to an in-memory String cannot fail
            text,
            "# podbox hint: found {marker} ({language} project) — consider `podbox init --local --profile {suggestion}` instead (hints only; delete this line freely)"
        );
    }
    text.push_str(&toml_string(&cfg)?);

    if ephemeral {
        println!("Ephemeral config (not written):\n{text}");
        if print_url {
            podbox::wizard::print_studio_url(&text);
        }
        return Ok(());
    }
    if dry_run {
        podbox::ui::would(&format!("write project definition to {}", target.display()));
        println!("---\n{text}");
        return Ok(());
    }

    podbox::fsutil::write_atomic(&target, text.as_bytes())?;
    append_local_override_to_git_exclude(&cwd)?;
    // The author just wrote this file at the keyboard: record trust for
    // its surface now so the first `podbox up` does not stop to ask.
    record_trust_for(&target, &cwd, &cfg)?;
    println!("Created project definition: {}", target.display());
    println!("Next: `podbox up`.");
    if print_url {
        podbox::wizard::print_studio_url(&text);
    }
    Ok(())
}

/// A repo-language hint for `init --local`, from marker files in `dir`:
/// `(marker, language, suggested profile)`. Hints only — the generated
/// base never changes because of them.
fn repo_base_hint(dir: &std::path::Path) -> Option<(&'static str, &'static str, &'static str)> {
    const HINTS: &[(&str, &str, &str)] = &[
        ("Cargo.toml", "Rust", "dev"),
        ("package.json", "Node.js", "fedora"),
        ("pyproject.toml", "Python", "fedora"),
    ];
    HINTS
        .iter()
        .find(|(marker, _, _)| dir.join(marker).is_file())
        .copied()
}

/// The `.git` directory governing `start` (worktree/submodule `.git`
/// files resolved through their `gitdir:` pointer), if any.
fn find_git_dir(start: &std::path::Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        let dot_git = ancestor.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file()
            && let Ok(content) = std::fs::read_to_string(&dot_git)
            && let Some(target) = content.trim().strip_prefix("gitdir:")
        {
            let target = target.trim();
            let path = std::path::Path::new(target);
            return Some(if path.is_absolute() {
                path.to_path_buf()
            } else {
                ancestor.join(path)
            });
        }
    }
    None
}

/// Append `.podbox.local.toml` to `<git-dir>/info/exclude` (created when
/// needed) unless already listed. Without a git repository this is a
/// printed note, not an error — the override file stays a plain sibling.
fn append_local_override_to_git_exclude(cwd: &std::path::Path) -> Result<()> {
    let Some(git_dir) = find_git_dir(cwd) else {
        println!(
            "Note: no git repository found; create .podbox.local.toml by hand and keep it out of version control."
        );
        return Ok(());
    };
    let info_dir = git_dir.join("info");
    std::fs::create_dir_all(&info_dir)?;
    let exclude = info_dir.join("exclude");
    let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
    if text.lines().any(|line| line.trim() == ".podbox.local.toml") {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(".podbox.local.toml\n");
    podbox::fsutil::write_atomic(&exclude, text.as_bytes())?;
    println!("Added .podbox.local.toml to {}", exclude.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_a_profile_also_moves_its_home() {
        let mut cfg = Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"fedora\"\n\
             [container]\nname = \"fedora\"\nhome = \"~/containers/fedora\"\n",
        )
        .unwrap();
        apply_profile_name(&mut cfg, "work");
        assert_eq!(cfg.container.name, "work");
        assert_eq!(cfg.image.name, "work");
        assert_eq!(cfg.container.home, config::default_home("work"));
        assert_ne!(cfg.container.home, config::default_home("fedora"));
    }

    #[test]
    fn keeping_the_profile_name_keeps_its_home() {
        let mut cfg = Config::parse(
            "[image]\nbase = \"fedora:41\"\nname = \"fedora\"\n\
             [container]\nname = \"fedora\"\nhome = \"~/custom/fedora\"\n",
        )
        .unwrap();
        apply_profile_name(&mut cfg, "fedora");
        assert_eq!(cfg.container.home, config::expand_tilde("~/custom/fedora"));
    }
}
