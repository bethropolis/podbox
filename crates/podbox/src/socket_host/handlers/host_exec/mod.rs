use std::os::unix::net::UnixStream;

use crate::config::{HostExecArgsPolicy, IntegrationConfig};
use crate::protocol::{HostMessage, write_frame};

mod approval;
mod legacy;
mod v2;

use super::Outcome;

#[cfg(test)]
pub(in crate::socket_host) use legacy::stream_child_output;
pub(in crate::socket_host) use legacy::{LegacyHostExec, handle_host_exec};
pub(crate) use v2::set_tty_helper_exe;
pub(in crate::socket_host) use v2::{HostExecV2Request, handle_host_exec_v2};

/// Resolve a host-exec request into a canonical executable path, shared
/// by the plain and fd-passing paths. `Err` is the guest-facing message,
/// with the same wording on both paths.
#[expect(
    clippy::manual_let_else,
    reason = "canonicalize failure logs and returns the guest-facing resolution message; a let-else would re-wrap the io error twice"
)]
pub(super) fn resolve_host_exec_request(
    config: &IntegrationConfig,
    cmd: &str,
    args: &[String],
) -> Result<std::path::PathBuf, String> {
    if !config.host_exec.enabled {
        return Err("host-exec is disabled".to_string());
    }

    let entry = match config.host_exec.resolve(cmd) {
        Some(e) => e,
        None => {
            let allowed = config
                .host_exec
                .allowlist
                .as_ref()
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            return Err(format!(
                "Permission denied: '{cmd}' is not in the host-exec allowlist\nAllowed commands: {allowed}"
            ));
        }
    };

    // Declarative `args` policy replaces the legacy substring blocklist;
    // `filter = true` still opts into that blocklist when no policy is set.
    // When neither is set, execution still uses execve, not a shell.
    if let Some(policy) = entry.args_policy() {
        if let Err(msg) = validate_args_policy(args, policy) {
            return Err(format!("Security violation: {msg}"));
        }
    } else if entry.filter_enabled() {
        if let Err(msg) = validate_host_exec_args(args) {
            return Err(format!("Security violation: {msg}"));
        }
    } else {
        tracing::debug!(
            "host-exec: security argument filter bypassed for '{cmd}' (filter = false)"
        );
    }
    let resolved = entry.path();

    // Canonicalize the resolved path to mitigate TOCTOU symlink swaps.
    // If the path resolves outside expected system directories (e.g.
    // /nix/store, /usr/bin, etc.), we still allow it — the important thing
    // is that it points to a real regular file right now.
    let canonical_path = match std::fs::canonicalize(resolved) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("host-exec: failed to canonicalize '{}': {e}", resolved);
            return Err(format!(
                "Failed to resolve executable path '{resolved}': {e}"
            ));
        }
    };
    if !canonical_path.is_file() {
        return Err(format!(
            "'{}' is not a regular file",
            canonical_path.display()
        ));
    }
    tracing::info!(
        "host-exec: resolved '{}' -> {}",
        resolved,
        canonical_path.display()
    );
    Ok(canonical_path)
}

/// Reply to a rejected host-exec request: the reason on stderr, then done
/// with a failure status. Every rejection funnels through here so the
/// guest always sees a complete stderr/done pair and the audit log records
/// the denial as a refusal.
pub(super) fn host_exec_failed(stream: &mut UnixStream, msg: &str) -> anyhow::Result<Outcome> {
    write_frame(
        stream,
        &HostMessage::HostExecStderr {
            data: msg.to_string(),
        },
    )?;
    write_frame(
        stream,
        &HostMessage::HostExecDone {
            exit_code: 1,
            signal: None,
        },
    )?;
    Ok(Outcome::Refused)
}

/// Filter guest-requested child env down to the shared presentation
/// allowlist. A key like `LD_PRELOAD` or `PATH` must not let container
/// content steer a host child differently from the same host command.
pub(super) fn allowlisted_exec_env(env: &[(String, String)]) -> Vec<(String, String)> {
    env.iter()
        .filter(|(k, _)| crate::protocol::is_host_exec_env(k))
        .cloned()
        .collect()
}

/// Exit status split into a shell-convention code and the killing signal,
/// if any: a normal exit reports its code with no signal, a signal death
/// reports `128 + signal` alongside the signal number.
pub(in crate::socket_host) fn exit_code_and_signal(
    status: &std::process::ExitStatus,
) -> (i32, Option<i32>) {
    use std::os::unix::process::ExitStatusExt as _;
    match (status.code(), status.signal()) {
        (Some(code), _) => (code, None),
        (None, signal) => (signal.map(|s| 128 + s).unwrap_or(1), signal),
    }
}

/// Validate arguments for host-exec, rejecting shell metacharacters and
/// dangerous flag patterns that could alter the behaviour of a whitelisted
/// binary (e.g. `git --exec-path=…`).
///
/// # Security model and limitations
///
/// Arguments are validated with a substring blocklist. Commands run via
/// `execve` directly — **not** through `/bin/sh` — so metacharacters like
/// `;`, `|`, `$(` cannot cause shell injection on ordinary ELF binaries.
/// The blocklist exists to reduce misuse, not to make arbitrary allowlist
/// entries safe.
///
/// Known bypass classes that this filter **cannot** prevent:
///
/// * Versatile binaries: any program with code-execution or file-access
///   flags defeats substring filtering regardless of metacharacters —
///   e.g. `git -C /root …`, `git clone --upload-pack=…`, `find -exec …`,
///   `tar --to-command=…`, `python -c …`, `ssh -oProxyCommand=…`.
/// * Flag synonyms: only a small set of dangerous prefixes is known; an
///   allowlisted binary may expose others (`--pager`, `-c`, `--eval`, …).
///
/// Therefore:
///
/// * Allowlist only restricted binaries or dedicated wrapper scripts.
/// * Prefer wrappers that pin the arguments (e.g. a script exposing exactly
///   `systemctl --user status <unit>`), rather than raw `git`, `python`,
///   `tar`, `find`, or shells.
/// * Treat every allowlist entry as granting the guest that binary's full
///   capability surface on the host.
///
/// False positives are expected: benign messages containing `<()`, globs,
/// or parentheses are rejected. Affected users should route those commands
/// through a wrapper script instead of loosening this filter.
pub(in crate::socket_host) fn validate_host_exec_args(args: &[String]) -> Result<(), String> {
    for arg in args {
        if arg.contains(';')
            || arg.contains('|')
            || arg.contains('&')
            || arg.contains('$')
            || arg.contains('`')
            || arg.contains('\n')
            || arg.contains('\r')
        {
            return Err(format!("argument {arg:?} contains shell metacharacters"));
        }
        if arg.contains('<') || arg.contains('>') {
            return Err(format!("argument {arg:?} contains redirection operators"));
        }
        if arg.contains('*')
            || arg.contains('?')
            || arg.contains('[')
            || arg.contains(']')
            || arg.contains('{')
            || arg.contains('}')
        {
            return Err(format!(
                "argument {arg:?} contains glob or brace characters"
            ));
        }
        if arg.contains('(') || arg.contains(')') || arg.contains('\\') {
            return Err(format!(
                "argument {arg:?} contains subshell or escape characters"
            ));
        }
        let lower = arg.to_ascii_lowercase();
        if lower.starts_with("--exec-path")
            || lower.starts_with("--config")
            || lower.starts_with("--plugin")
            || lower.starts_with("--load")
            || lower.starts_with("--module")
            || lower.starts_with("--remote=")
            || lower == "-o"
        {
            return Err(format!("argument {arg:?} uses a restricted flag pattern"));
        }
    }
    Ok(())
}

/// Glob match with `*` (any run, including empty) and `?` (one char).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut match_from = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            match_from = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            match_from += 1;
            ti = match_from;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn allow_pattern_matches(tokens: &[&str], args: &[String]) -> bool {
    fn go(tokens: &[&str], args: &[String], ti: usize, ai: usize) -> bool {
        if ti == tokens.len() {
            return ai == args.len();
        }
        if tokens[ti] == "*" {
            return (ai..=args.len()).any(|next| go(tokens, args, ti + 1, next));
        }
        ai < args.len() && glob_match(tokens[ti], &args[ai]) && go(tokens, args, ti + 1, ai + 1)
    }
    go(tokens, args, 0, 0)
}

/// Validate a guest request's argv against a declarative allow/deny policy.
///
/// `deny` patterns are checked against every single argument (a match
/// rejects the request). When `allow` is non-empty the whole argument
/// sequence must match at least one allow pattern: whitespace-separated
/// tokens, one glob per argument, with a bare `*` token matching zero or
/// more arguments.
pub(super) fn validate_args_policy(
    args: &[String],
    policy: &HostExecArgsPolicy,
) -> Result<(), String> {
    for arg in args {
        for deny in &policy.deny {
            if glob_match(deny, arg) {
                return Err(format!("argument {arg:?} matches denied pattern {deny:?}"));
            }
        }
    }
    if !policy.allow.is_empty() {
        let matched = policy.allow.iter().any(|pattern| {
            let tokens: Vec<&str> = pattern.split_whitespace().collect();
            allow_pattern_matches(&tokens, args)
        });
        if !matched {
            return Err(format!(
                "arguments do not match any allow pattern (allowed: {})",
                policy.allow.join(", ")
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::config::{HostExecApproval, HostExecConfig, HostExecCwd, HostExecEntry};

    fn policy(allow: &[&str], deny: &[&str]) -> HostExecArgsPolicy {
        HostExecArgsPolicy {
            allow: allow.iter().map(|s| (*s).to_string()).collect(),
            deny: deny.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn glob_matches_stars_and_question_marks() {
        assert!(glob_match("--exec-path*", "--exec-path=/tmp"));
        assert!(glob_match("-c", "-c"));
        assert!(!glob_match("-c", "-C"));
        assert!(glob_match("log *", "log --oneline"));
        assert!(glob_match("*", ""));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "ac"));
    }

    #[test]
    fn allow_patterns_match_argument_sequences() {
        let p = policy(&["status", "log *"], &["-c", "-C", "--exec-path*"]);
        assert!(validate_args_policy(&args(&["status"]), &p).is_ok());
        assert!(validate_args_policy(&args(&["log"]), &p).is_ok());
        assert!(validate_args_policy(&args(&["log", "--oneline"]), &p).is_ok());
        assert!(validate_args_policy(&args(&["push"]), &p).is_err());
        assert!(validate_args_policy(&args(&["status", "extra"]), &p).is_err());
        // Deny is checked against any single argument.
        assert!(validate_args_policy(&args(&["log", "-c"]), &p).is_err());
        let err = validate_args_policy(&args(&["-C", "/root"]), &p).expect_err("deny");
        assert!(err.contains("denied pattern \"-C\""), "{err}");
    }

    #[test]
    fn deny_only_policy_allows_everything_else() {
        let p = policy(&[], &["--upload-pack*"]);
        assert!(validate_args_policy(&args(&["push", "origin"]), &p).is_ok());
        assert!(validate_args_policy(&args(&["fetch", "--upload-pack=evil"]), &p).is_err());
    }

    #[test]
    fn resolve_applies_the_policy_before_path_resolution() {
        let mut allowlist = BTreeMap::new();
        allowlist.insert(
            "git".to_string(),
            HostExecEntry::Detailed {
                path: "/usr/bin/git".to_string(),
                filter: false,
                shim: true,
                refuse_home: true,
                timeout: None,
                args: Some(policy(&["status"], &["-c"])),
            },
        );
        let cfg = IntegrationConfig {
            host_exec: HostExecConfig {
                enabled: true,
                allowlist: Some(allowlist),
                cwd: HostExecCwd::Map,
                approval: HostExecApproval::Never,
            },
            ..IntegrationConfig::default()
        };
        let err = resolve_host_exec_request(&cfg, "git", &args(&["push"])).expect_err("denied");
        assert!(err.contains("do not match any allow pattern"), "{err}");
    }
}
