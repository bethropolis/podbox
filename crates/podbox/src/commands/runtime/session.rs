//! Interactive and background `podman exec` session orchestration.

use anyhow::Result;

use crate::codegen::distros;
use crate::process::PodmanExec;

use super::context::{RunContext, resolve_container_workdir};
use super::{git_bridge, watchdog};

mod args;

pub(in crate::commands) use args::args_to_string;
use args::{append_env_args, append_forwarded_env, append_terminal_env, apply_user_path};
pub(crate) use args::{invalidate_path_stamp, refresh_user_path};

/// Enter a shell inside the container.
pub(crate) fn run_shell_enter(ctx: RunContext<'_>, here: bool) -> Result<()> {
    let RunContext {
        env,
        config,
        name,
        xdg,
        env_overrides,
        dry_run,
    } = ctx;
    let workdir = resolve_container_workdir(config, env, xdg, here)?;

    let mut exec = PodmanExec::new(name);
    exec.tty(distros::is_tty())
        .user(env.username.as_str())
        .workdir(workdir.clone());
    append_terminal_env(&mut exec, config, env_overrides);
    append_forwarded_env(&mut exec, config, env_overrides);
    append_env_args(&mut exec, env_overrides)?;
    exec.arg(config.container.shell.as_str());

    if dry_run {
        git_bridge::prepare(ctx, &env.username, here.then_some(&workdir), &mut exec);
        println!("podman {}", args_to_string(&exec.to_argv()));
        return Ok(());
    }
    crate::commands::ensure_running(
        Some(config),
        name,
        crate::commands::DEFAULT_START_TIMEOUT_SECS,
    )?;
    // The daemon writes /run/podbox/path on startup, so the PATH is only
    // readable once the box is running.
    apply_user_path(config, name, &env.username, &mut exec);
    git_bridge::prepare(ctx, &env.username, here.then_some(&workdir), &mut exec);
    watchdog::spawn_stdin_watchdog();
    let err = crate::process::exec_replace("podman", &exec.to_argv());
    Err(err)
}

/// Execute an arbitrary command inside the container.
pub(crate) fn run_exec(
    ctx: RunContext<'_>,
    cmd_args: &[String],
    root: bool,
    here: bool,
) -> Result<()> {
    let RunContext {
        env,
        config,
        name,
        xdg,
        env_overrides,
        dry_run,
    } = ctx;
    // Resolved once and handed to the builder; the git bridge's `here`
    // path is this same value, never re-discovered by scanning the argv.
    let here_workdir = if here {
        Some(resolve_container_workdir(config, env, xdg, true)?)
    } else {
        None
    };

    let mut exec = PodmanExec::new(name);
    exec.tty(distros::is_tty());
    if !root {
        exec.user(env.username.as_str());
    }
    if let Some(workdir) = &here_workdir {
        exec.workdir(workdir.as_str());
    }
    append_terminal_env(&mut exec, config, env_overrides);
    append_forwarded_env(&mut exec, config, env_overrides);
    append_env_args(&mut exec, env_overrides)?;
    exec.args(cmd_args);

    if dry_run {
        git_bridge::prepare(
            ctx,
            if root { "root" } else { &env.username },
            here_workdir.as_deref(),
            &mut exec,
        );
        println!("podman {}", args_to_string(&exec.to_argv()));
        return Ok(());
    }
    crate::commands::ensure_running(
        Some(config),
        name,
        crate::commands::DEFAULT_START_TIMEOUT_SECS,
    )?;
    // The daemon writes /run/podbox/path on startup, so the PATH is only
    // readable once the box is running. Root sessions keep the image PATH.
    if !root {
        apply_user_path(config, name, &env.username, &mut exec);
    }
    git_bridge::prepare(
        ctx,
        if root { "root" } else { &env.username },
        here_workdir.as_deref(),
        &mut exec,
    );
    watchdog::spawn_stdin_watchdog();
    let err = crate::process::exec_replace("podman", &exec.to_argv());
    Err(err)
}

/// Run an app in the background inside the container.
pub(crate) fn run_run(ctx: RunContext<'_>, app: &str, app_args: &[String]) -> Result<()> {
    let RunContext {
        env,
        name,
        config,
        env_overrides,
        dry_run,
        ..
    } = ctx;
    let mut exec = PodmanExec::new(name);
    exec.detached(true).user(env.username.as_str());
    append_forwarded_env(&mut exec, config, env_overrides);
    append_env_args(&mut exec, env_overrides)?;
    exec.arg(app);
    exec.args(app_args);

    if dry_run {
        git_bridge::prepare(ctx, &env.username, None, &mut exec);
        println!("podman {}", args_to_string(&exec.to_argv()));
        return Ok(());
    }
    crate::commands::ensure_running(
        Some(config),
        name,
        crate::commands::DEFAULT_START_TIMEOUT_SECS,
    )?;
    // The daemon writes /run/podbox/path on startup, so the PATH is only
    // readable once the box is running.
    apply_user_path(config, name, &env.username, &mut exec);
    git_bridge::prepare(ctx, &env.username, None, &mut exec);
    crate::process::spawn_interactive_checked("podman", &exec.to_argv())
}
