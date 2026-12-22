//! Best-effort `last-error.log` writer (spec 12/E3), lifted out of
//! `main.rs` for the M1 module move. Never panics and never masks the
//! original error.

/// Best-effort `last-error.log` writer (spec 12/E3). Never panics and never
/// masks the original error: every failure here is ignored by the caller.
pub(super) fn write_last_error(err: &anyhow::Error, problem: &crate::error::Problem) {
    drop(write_last_error_inner(err, problem)); // best effort: diagnostic last-error log; see fn doc — failures must never mask the real error
}

fn write_last_error_inner(
    err: &anyhow::Error,
    problem: &crate::error::Problem,
) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let Some(path) = last_error_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // argv[1] only: the full argv may carry the user's own command
    // arguments (and secrets) meant for the container, not for a log.
    let command = std::env::args_os()
        .nth(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    let contents = last_error_contents(
        err,
        problem,
        command.as_deref(),
        podman_version_line().as_deref(),
    );
    let redacted = redact_log(&contents, std::env::var("HOME").ok().as_deref());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(redacted.as_bytes())?;
    // An existing file keeps its old mode across truncate; tighten it.
    drop(std::fs::set_permissions(
        &path,
        std::fs::Permissions::from_mode(0o600),
    )); // best effort: permission hardening on the diagnostic log; the write above already succeeded
    Ok(())
}

/// `$XDG_STATE_HOME/podbox/last-error.log` via `dirs::state_dir()` (which
/// honours `XDG_STATE_HOME`, else `$HOME/.local/state`), with an explicit
/// `$HOME`-based fallback when even that has no answer.
fn last_error_path() -> Option<std::path::PathBuf> {
    let base = dirs::state_dir().or_else(|| {
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .map(|home| home.join(".local").join("state"))
    })?;
    Some(base.join("podbox").join("last-error.log"))
}

/// One `podman --version` spawn with a short timeout; `None` (section
/// skipped) on any failure — this must never delay or fail the error path
/// beyond the timeout.
fn podman_version_line() -> Option<String> {
    let output = crate::process::run_piped_timeout(
        "podman",
        &crate::process::args(&["--version"]),
        std::time::Duration::from_secs(2),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// The log body: timestamp, versions, argv[1] command name, the Problem
/// triple, and the full detail. Unredacted here; [`redact_log`] runs last.
fn last_error_contents(
    err: &anyhow::Error,
    problem: &crate::error::Problem,
    command: Option<&str>,
    podman_version: Option<&str>,
) -> String {
    let detail = problem.detail.clone().unwrap_or_else(|| format!("{err:?}"));
    let mut out = format!(
        "time: {}\npodbox: {} (build {})\n",
        crate::history::now_rfc3339(),
        crate::VERSION,
        crate::BUILD_VERSION,
    );
    use std::fmt::Write as _;
    if let Some(podman_version) = podman_version.filter(|v| !v.trim().is_empty()) {
        let _written = writeln!(out, "podman: {}", podman_version.trim()); // best effort: writing to an in-memory String cannot fail
    }
    if let Some(command) = command.filter(|c| !c.is_empty()) {
        let _written = writeln!(out, "command: {command}"); // best effort: writing to an in-memory String cannot fail
    }
    let _written = write!(
        // best effort: writing to an in-memory String cannot fail
        out,
        "code: {}\nsummary: {}\n",
        problem.code,
        problem.summary
    );
    if let Some(hint) = problem.hint.as_deref() {
        let _written = writeln!(out, "hint: {hint}"); // best effort: writing to an in-memory String cannot fail
    }
    let _written = writeln!(out, "detail:\n{detail}"); // best effort: writing to an in-memory String cannot fail
    out
}

const LAST_ERROR_MAX_BYTES: usize = 64 * 1024;

/// Redact secrets and the home prefix, then cap at 64 KiB. A line naming a
/// secret-ish key with an `=` loses everything after the `=` (over-redaction
/// is safe for a best-effort debug log); `$HOME` collapses to `~`.
fn redact_log(text: &str, home: Option<&str>) -> String {
    let mut joined = text
        .lines()
        .map(redact_secrets_in_line)
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        joined = joined.replace(home, "~");
    }
    truncate_to_bytes(&joined, LAST_ERROR_MAX_BYTES)
}

fn redact_secrets_in_line(line: &str) -> String {
    const KEYS: &[&str] = &[
        "secret", "token", "password", "api_key", "api-key", "apikey",
    ];
    // ASCII fold: byte indices stay aligned with `line` for slicing.
    let lower = line.to_ascii_lowercase();
    let key_at = KEYS.iter().filter_map(|key| lower.find(key)).min();
    let Some(pos) = key_at else {
        return line.to_string();
    };
    match line[pos..].find('=') {
        Some(eq) => format!("{}=<redacted>", &line[..pos + eq]),
        None => line.to_string(),
    }
}

fn truncate_to_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    const MARKER: &str = "\n<truncated>\n";
    let mut end = max.saturating_sub(MARKER.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{MARKER}", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_problem() -> crate::error::Problem {
        crate::error::Problem {
            code: "unit_missing",
            summary: "systemd unit not found".into(),
            hint: Some("run `podbox enable`".into()),
            source: crate::error::Source::Systemd,
            detail: Some("Unit x.service not found.".into()),
        }
    }

    #[test]
    fn last_error_contents_carry_code_versions_and_detail() {
        let err = anyhow::anyhow!("Unit x.service not found.");
        let text = last_error_contents(
            &err,
            &sample_problem(),
            Some("start"),
            Some("podman version 6.2.1"),
        );
        assert!(text.contains("code: unit_missing"), "{text}");
        assert!(text.contains("summary: systemd unit not found"), "{text}");
        assert!(text.contains("podbox: "), "{text}");
        assert!(text.contains("podman: podman version 6.2.1"), "{text}");
        assert!(text.contains("command: start"), "{text}");
        assert!(text.contains("Unit x.service not found."), "{text}");
        // No podman version obtainable: the section is skipped, not faked.
        let text = last_error_contents(&err, &sample_problem(), None, None);
        assert!(!text.contains("podman:"), "{text}");
        assert!(!text.contains("command:"), "{text}");
    }

    #[test]
    fn redact_log_hides_secret_values_and_home_prefix() {
        let text = "API_KEY=hunter2\npassword = s3cret\nhome is /home/tester/box\nplain line";
        let out = redact_log(text, Some("/home/tester"));
        assert!(out.contains("API_KEY=<redacted>"), "{out}");
        assert!(out.contains("password =<redacted>"), "{out}");
        assert!(out.contains("home is ~/box"), "{out}");
        assert!(out.contains("plain line"), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        assert!(!out.contains("s3cret"), "{out}");
    }

    #[test]
    fn redact_log_caps_at_64_kib_on_a_char_boundary() {
        let text = "é".repeat(40_000); // 80_000 bytes, 2-byte chars
        let out = redact_log(&text, None);
        assert!(out.len() <= LAST_ERROR_MAX_BYTES, "{}", out.len());
        assert!(out.ends_with("<truncated>\n"), "{out:?}");
    }
}
