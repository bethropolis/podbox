//! Guest-side checks: version/protocol, passwd entry, locale, and daemon
//! socket liveness.

use crate::config::Config;

use super::super::Check;

/// The guest version reported inside a running container: the daemon's
/// `/run/podbox/guest-version` file first, its `PODBOX_GUEST_VERSION`
/// environment variable as a fallback. `None` when neither answers.
fn guest_version_in_container(name: &str) -> Option<String> {
    for probe in [
        vec!["exec", name, "cat", "/run/podbox/guest-version"],
        vec!["exec", name, "printenv", "PODBOX_GUEST_VERSION"],
    ] {
        let args = crate::process::args(&probe);
        if let Ok(output) = crate::process::run_piped("podman", &args)
            && output.status.success()
        {
            let v = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

pub(crate) fn check_guest_version(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    // ── guest version / protocol (dual-purpose PODBOX_GUEST_VERSION) ──
    {
        let host_ver = crate::VERSION.to_string();
        let host_proto = crate::protocol::PROTOCOL_VERSION.to_string();
        let name = &config.container.name;
        // Try running container file first, then image labels.
        let mut guest_ver: Option<String> = None;
        let mut guest_proto: Option<String> = None;

        // 1) If container is running, ask it directly.
        let is_running = crate::podman::query_state(name)
            .is_ok_and(|s| s == crate::podman::ContainerState::Running);
        if is_running {
            guest_ver = guest_version_in_container(name);
        }

        // 2) Fallback to image labels (works even when not running)
        if guest_ver.is_none() || guest_proto.is_none() {
            let local_tag = config.local_image_tag();
            if let Ok(labels) = crate::labels::fetch(&local_tag) {
                if guest_ver.is_none() {
                    if let Some(v) = labels.get("podbox.guest_version") {
                        guest_ver = Some(v.clone());
                    }
                }
                if guest_proto.is_none() {
                    if let Some(v) = labels.get("podbox.protocol_version") {
                        guest_proto = Some(v.clone());
                    }
                }
            }
        }

        match (guest_ver, guest_proto) {
            (Some(gv), Some(gp)) => {
                if gv == host_ver {
                    out.push(Check::new("guest version", "pass", gv));
                } else {
                    out.push(Check::new(
                        "guest version",
                        "warn",
                        format!(
                            "guest {gv} vs host {host_ver} — run `podbox build --rebuild {name}`"
                        ),
                    ));
                }
                if gp == host_proto {
                    out.push(Check::new("protocol", "pass", format!("v{gp}")));
                } else {
                    out.push(Check::new(
                        "protocol",
                        "warn",
                        format!("guest protocol v{gp} vs host v{host_proto} — rebuild"),
                    ));
                }
            }
            (Some(gv), None) => {
                if gv == host_ver {
                    out.push(Check::new("guest version", "pass", gv));
                } else {
                    out.push(Check::new(
                        "guest version",
                        "warn",
                        format!(
                            "guest {gv} vs host {host_ver} — run `podbox build --rebuild {name}`"
                        ),
                    ));
                }
                out.push(Check::new(
                    "protocol",
                    "warn",
                    "unknown guest protocol — rebuild".to_string(),
                ));
            }
            (None, Some(gp)) => {
                out.push(Check::new(
                    "guest version",
                    "warn",
                    "unknown guest version — rebuild".to_string(),
                ));
                if gp == host_proto {
                    out.push(Check::new("protocol", "pass", format!("v{gp}")));
                } else {
                    out.push(Check::new(
                        "protocol",
                        "warn",
                        format!("guest protocol v{gp} vs host v{host_proto} — rebuild"),
                    ));
                }
            }
            (None, None) => {
                if is_running {
                    out.push(Check::new(
                        "guest version",
                        "warn",
                        "guest not reporting version (old image) — rebuild".to_string(),
                    ));
                    out.push(Check::new(
                        "protocol",
                        "warn",
                        "unknown — rebuild".to_string(),
                    ));
                } else {
                    out.push(Check::new(
                        "guest version",
                        "warn",
                        "container not running — cannot query guest version (rebuild to ensure match)".to_string(),
                    ));
                    out.push(Check::new(
                        "protocol",
                        "warn",
                        "container not running".to_string(),
                    ));
                }
            }
        }
    }
    out
}

fn is_running(name: &str) -> bool {
    crate::podman::query_state(name).is_ok_and(|s| s == crate::podman::ContainerState::Running)
}

/// The "I have no name!" symptom (012): the shell's uid has no passwd
/// entry in the image, so `$HOME` and the prompt are broken.
pub(crate) fn check_guest_user(config: &Config) -> Vec<Check> {
    let name = &config.container.name;
    if !is_running(name) {
        return Vec::new();
    }
    // Resolve the uid inside the container: with keep-id userns it matches
    // the host uid, but the shell's own `id -u` is what's actually broken.
    match crate::process::run_piped(
        "podman",
        &crate::process::args(&["exec", name, "sh", "-c", "getent passwd \"$(id -u)\""]),
    ) {
        Ok(output) => vec![passwd_entry_check(&String::from_utf8_lossy(&output.stdout))],
        Err(_) => Vec::new(),
    }
}

/// `getent` exits non-zero when there is no entry, but an empty stdout
/// from a successful run means the same thing — no passwd entry at all.
fn passwd_entry_check(stdout: &str) -> Check {
    if stdout.trim().is_empty() {
        Check::new(
            "guest user",
            "warn",
            "no passwd entry for the runtime uid — the prompt shows 'I have no name!'; create the user in the image (see docs/troubleshooting.md)",
        )
    } else {
        Check::new(
            "guest user",
            "pass",
            "passwd entry found for the runtime uid",
        )
    }
}

/// Locale handling (068): the image must generate the host `LANG`, or every
/// program prints `setlocale` warnings.
pub(crate) fn check_guest_locale(config: &Config) -> Vec<Check> {
    let lang = crate::env::resolve()
        .ok()
        .and_then(|env| env.host_locale)
        .unwrap_or_default()
        .trim()
        .to_string();
    if lang.is_empty() || lang == "C" || lang == "POSIX" {
        return Vec::new();
    }
    let name = &config.container.name;
    if !is_running(name) {
        return Vec::new();
    }
    match crate::process::run_piped(
        "podman",
        &crate::process::args(&["exec", name, "locale", "-a"]),
    ) {
        Ok(output) => vec![locale_check(
            &lang,
            &String::from_utf8_lossy(&output.stdout),
        )],
        Err(_) => Vec::new(),
    }
}

fn locale_check(lang: &str, list: &str) -> Check {
    let key = locale_key(lang);
    if list.lines().any(|l| locale_key(l) == key) {
        Check::new("guest locale", "pass", format!("{lang} available"))
    } else {
        Check::new(
            "guest locale",
            "warn",
            format!(
                "host LANG '{lang}' is not generated in the image — programs print setlocale warnings; rebuild with `podbox build --rebuild` to generate it (see docs/troubleshooting.md)"
            ),
        )
    }
}

/// Normalize a locale name for comparison: case-insensitive, `_` and `-`
/// interchangeable, @variant dropped, UTF-8 spelled either way.
fn locale_key(locale: &str) -> String {
    let lower = locale.trim().to_lowercase().replace('_', "-");
    let base = lower.split('@').next().unwrap_or(&lower);
    for suffix in [".utf-8", ".utf8"] {
        if let Some(stem) = base.strip_suffix(suffix) {
            return stem.strip_suffix('.').unwrap_or(stem).to_string();
        }
    }
    base.to_string()
}

/// Guest daemon liveness, decided from facts instead of a protocol replay.
///
/// The daemon writes `/run/podbox/guest-version` as it starts, so that file
/// *is* the liveness signal. A handshake probe cannot work from the host:
/// the host socket is served by `podbox serve`, which understands only
/// guest→host messages, so it can never answer a host→guest `GetInfo` — the
/// old probe failed on every container and leaked a raw serde error.
fn guest_daemon_check(running: bool, version: Option<&str>, unit: &str) -> Check {
    match (running, version) {
        (true, Some(v)) => Check::new(
            "guest socket",
            "pass",
            format!("guest daemon reachable via {unit} (guest {v})"),
        ),
        (false, _) => Check::new(
            "guest socket",
            "warn",
            format!(
                "{unit} is active but the container is not running — start it with `podbox start`"
            ),
        ),
        (true, None) => Check::new(
            "guest socket",
            "warn",
            format!(
                "{unit} is active but the guest daemon is not running inside the container — \
                 notifications, clipboard and xdg-open silently fail; check `podbox logs`"
            ),
        ),
    }
}

/// Guest socket (001): the `{name}.socket` unit must be active, and the
/// guest daemon inside the container must be running. Without this, the
/// interceptors (notify-send, clipboard, xdg-open) silently do nothing.
pub(crate) fn check_guest_socket(config: &Config) -> Vec<Check> {
    let name = &config.container.name;
    let unit = format!("{name}.socket");
    // No user manager, or the box was never installed: the earlier checks
    // cover those, and we cannot distinguish "down" from "uninstalled".
    if !crate::systemd::is_available() || !crate::quadlet_install::is_installed(name) {
        return Vec::new();
    }
    // `systemctl is-active` prints active/failed/... and exits accordingly.
    let active = crate::process::run_piped(
        "systemctl",
        &crate::process::args(&["--user", "is-active", &unit]),
    )
    .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "active");
    if let Some(down) = unit_state_check(active, &unit) {
        return vec![down];
    }
    let running = is_running(name);
    // The version file is the daemon's own startup receipt; asking a
    // stopped container for it would only report the wrong failure.
    let version = if running {
        guest_version_in_container(name)
    } else {
        None
    };
    vec![guest_daemon_check(running, version.as_deref(), &unit)]
}

/// `None` = unit active, the daemon check decides; `Some` = unit is down.
fn unit_state_check(active: bool, unit: &str) -> Option<Check> {
    if active {
        None
    } else {
        Some(Check::new(
            "guest socket",
            "warn",
            format!(
                "{unit} is not active — notifications, clipboard and xdg-open silently fail; start the box with `podbox start`"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwd_entry_passes_when_getent_prints() {
        let c = passwd_entry_check("bet:x:1000:1000:Bet:/home/bet:/bin/bash\n");
        assert_eq!(c.status, "pass");
    }

    #[test]
    fn missing_passwd_entry_warns() {
        let c = passwd_entry_check("   \n");
        assert_eq!(c.status, "warn");
        assert!(c.message.contains("I have no name!"));
    }

    #[test]
    fn host_locale_listed_in_container_passes() {
        // `locale -a` spells the code set differently than the host does.
        let c = locale_check("de_DE.UTF-8", "C\nC.utf8\nde_DE.utf8\nen_US.utf8\n");
        assert_eq!(c.status, "pass", "{c:?}");
    }

    #[test]
    fn missing_locale_warns_with_rebuild_hint() {
        let c = locale_check("de_DE.UTF-8", "C\nC.utf8\nen_US.utf8\n");
        assert_eq!(c.status, "warn", "{c:?}");
        assert!(c.message.contains("--rebuild"), "{c:?}");
    }

    #[test]
    fn locale_keys_unify_spellings() {
        assert_eq!(locale_key("de_DE.UTF-8"), locale_key("de_DE.utf8"));
        assert_eq!(locale_key("de_DE.UTF-8"), locale_key("de-de"));
        assert_eq!(locale_key("C.UTF-8"), "c");
        // Distinct base locales must not collapse into each other.
        assert_ne!(locale_key("de_DE.utf8"), locale_key("en_US.utf8"));
    }

    #[test]
    fn inactive_socket_warns() {
        let c = unit_state_check(false, "alpha.socket").unwrap();
        assert_eq!(c.status, "warn", "{c:?}");
        assert!(c.message.contains("alpha.socket"), "{c:?}");
    }

    #[test]
    fn active_socket_leaves_probe_to_decide() {
        assert!(unit_state_check(true, "alpha.socket").is_none());
    }

    #[test]
    fn guest_daemon_liveness_reads_the_version_file() {
        // The file is the daemon's startup receipt: present means alive.
        let up = guest_daemon_check(true, Some("v0.9.1"), "alpha.socket");
        assert_eq!(up.status, "pass", "{up:?}");
        assert!(up.message.contains("v0.9.1"), "{up:?}");
        // Active socket, container up, no file: the daemon never started.
        let dead = guest_daemon_check(true, None, "alpha.socket");
        assert_eq!(dead.status, "warn", "{dead:?}");
        assert!(dead.message.contains("podbox logs"), "{dead:?}");
        // Container stopped: say that, not a daemon failure.
        let stopped = guest_daemon_check(false, None, "alpha.socket");
        assert_eq!(stopped.status, "warn", "{stopped:?}");
        assert!(stopped.message.contains("podbox start"), "{stopped:?}");
    }
}
