//! Terminal-integration checks for `podbox doctor` (spec 09/O8): the
//! host `$TERM` must resolve inside the container (the host terminfo
//! database is mounted read-only at enable time), and when OSC features
//! are opted in, the forwarded identity variables are listed.

use std::path::PathBuf;

use podbox::config::Config;

use super::super::Check;

fn is_running(name: &str) -> bool {
    podbox::podman::query_state(name).is_ok_and(|s| s == podbox::podman::ContainerState::Running)
}

/// Standard host terminfo directories, in search order. `$TERMINFO` and
/// the per-user database come first, system databases after — the same
/// places ncurses looks.
fn host_terminfo_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("TERMINFO")
        && !dir.is_empty()
    {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".terminfo"));
    }
    for dir in ["/etc/terminfo", "/lib/terminfo", "/usr/share/terminfo"] {
        dirs.push(PathBuf::from(dir));
    }
    dirs
}

/// Whether any database directory carries an entry for `term`, in either
/// on-disk layout ncurses uses: `<first-char>/<term>` and the hashed
/// `<first-byte-hex>/<term>`.
fn terminfo_entry_exists(term: &str, dirs: &[PathBuf]) -> bool {
    let Some(first) = term.as_bytes().first() else {
        return false;
    };
    let char_dir = (*first as char).to_string();
    let hex_dir = format!("{:02x}", *first);
    dirs.iter().any(|dir| {
        dir.join(&char_dir).join(term).exists() || dir.join(&hex_dir).join(term).exists()
    })
}

pub(crate) fn check_terminal(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();

    // ── TERM terminfo present ──
    out.push(check_terminfo(config));

    // ── terminal identity forwarded (only when OSC features are on) ──
    let osc = &config.integration.terminal.osc;
    if !osc.is_empty() {
        out.push(Check::new(
            "terminal identity",
            "pass",
            format!(
                "OSC features [{}] enabled; identity vars forwarded: {}",
                osc.join(", "),
                podbox::protocol::TERMINAL_ENV_KEYS.join(", ")
            ),
        ));
    }
    out
}

fn check_terminfo(config: &Config) -> Check {
    let name = config.container.name.as_str();
    let term = match std::env::var("TERM") {
        Ok(term) if !term.is_empty() => term,
        _ => {
            return Check::new(
                "TERM terminfo",
                "warn",
                "host TERM is not set — cannot verify the container terminfo entry",
            );
        }
    };
    if term == "dumb" {
        return Check::new(
            "TERM terminfo",
            "warn",
            "TERM=dumb — OSC features stay disabled in the guest shell",
        );
    }
    // The probe below interpolates TERM into an in-container `sh -c`;
    // refuse anything that is not a plain terminfo name.
    if !term
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
    {
        return Check::new(
            "TERM terminfo",
            "warn",
            format!("host TERM '{term}' is not a plain terminfo name — cannot verify safely"),
        );
    }
    if is_running(name) {
        // Same exec-probe shape as the guest user/locale checks: run the
        // lookup itself inside the container, with the host TERM the
        // session would forward.
        let probe = format!("infocmp {term} >/dev/null 2>&1");
        let env_arg = format!("--env=TERM={term}");
        return match podbox::process::run_piped(
            "podman",
            &podbox::process::args(&["exec", &env_arg, name, "sh", "-c", &probe]),
        ) {
            Ok(output) if output.status.success() => Check::new(
                "TERM terminfo",
                "pass",
                format!("terminfo entry for {term} resolves inside the container"),
            ),
            Ok(_) => Check::new(
                "TERM terminfo",
                "warn",
                format!(
                    "no terminfo entry for {term} inside the container — the host database is \
                     mounted read-only by `podbox enable`; if the terminal changed since, \
                     re-run enable and restart (see docs/troubleshooting.md)"
                ),
            ),
            Err(err) => Check::new(
                "TERM terminfo",
                "warn",
                format!("cannot verify terminfo inside the container: {err}"),
            ),
        };
    }
    // Container stopped: verify against the host databases the enable
    // step mounts, and say plainly that the inside check is pending.
    if terminfo_entry_exists(&term, &host_terminfo_dirs()) {
        Check::new(
            "TERM terminfo",
            "pass",
            format!(
                "host terminfo entry for {term} found; container not running — cannot verify \
                 inside it (the host database is mounted read-only at enable time)"
            ),
        )
    } else {
        Check::new(
            "TERM terminfo",
            "warn",
            format!(
                "no host terminfo entry for {term} — sessions fall back to a degraded TERM \
                 inside the container; install the terminal's terminfo on the host"
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::terminfo_entry_exists;
    use std::path::PathBuf;

    #[test]
    fn terminfo_lookup_finds_first_char_and_hex_layouts() {
        let base = tempfile::tempdir().unwrap();
        let db = base.path().join("terminfo");
        let dirs = vec![db.clone()];

        assert!(!terminfo_entry_exists("xterm-kitty", &dirs));

        std::fs::create_dir_all(db.join("x")).unwrap();
        std::fs::write(db.join("x").join("xterm-kitty"), b"").unwrap();
        assert!(terminfo_entry_exists("xterm-kitty", &dirs));

        // 'g' is 0x67: the hashed-database spelling.
        std::fs::create_dir_all(db.join("67")).unwrap();
        std::fs::write(db.join("67").join("ghostty"), b"").unwrap();
        assert!(terminfo_entry_exists("ghostty", &dirs));
        assert!(!terminfo_entry_exists("wezterm", &dirs));
        assert!(!terminfo_entry_exists("", &dirs));
    }

    #[test]
    fn terminfo_lookup_uses_pathbuf_dirs_as_given() {
        let base = tempfile::tempdir().unwrap();
        let db: PathBuf = base.path().join("t");
        std::fs::create_dir_all(db.join("76")).unwrap();
        std::fs::write(db.join("76").join("vt100"), b"").unwrap();
        // 'v' is 0x76.
        assert!(terminfo_entry_exists("vt100", std::slice::from_ref(&db)));
    }
}
