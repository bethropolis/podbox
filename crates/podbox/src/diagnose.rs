//! Known-failure classifier (spec 12/E4): turn raw `systemctl` / `podman`
//! stderr into a presentable [`Problem`] with a stable code and one
//! actionable hint.
//!
//! Pure string matching — no OS calls — so this compiles for wasm with the
//! rest of the lib. Patterns are deliberately substring-based on the
//! lowercased text; the seed list was verified against real captured stderr
//! in `crates/podbox/tests/fixtures/stderr/` (see the unit tests below).
//! Patterns whose real output could not be captured cheaply (subuid,
//! netavark/pasta *missing*, disk full, cgroup, OCI runtime) are covered by
//! synthetic-input tests and are labelled as such there.
//!
//! New codes are contract (`docs/cli.md`, `docs/clients.md`): every code
//! returned here is documented in both, and exit codes are unchanged —
//! these problems ride existing error paths.

use crate::error::{Problem, Source};

/// Classify raw stderr/journal text from `source` into a [`Problem`], or
/// `None` when nothing matches (the caller keeps its generic error).
///
/// The returned problem's `detail` is the input text (trimmed), so the raw
/// output stays recoverable behind `--debug` / in `last-error.log`; callers
/// that captured a fuller report (e.g. a diagnostic card) replace it.
///
/// Matching is on the stderr text only — argv-free by design: every seed
/// pattern is recognisable from the tool's own words, and a caller's argv
/// would only add noise (and possible secrets) to the result.
pub fn classify(source: Source, stderr: &str) -> Option<Problem> {
    let text = stderr.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    let has = |needle: &str| lower.contains(needle);

    // Order matters: specific shapes first. A pasta port conflict mentions
    // "pasta" too, so the port check precedes the network-helper check; a
    // missing unit mentions "not found", so it precedes generic shapes.
    let (code, summary, hint): (&'static str, String, Option<String>) = if has(
        "failed to connect to bus",
    ) || has(
        "failed to connect to user scope bus",
    ) || has(
        "$xdg_runtime_dir",
    ) && has(
        "not defined",
    ) || has(
        "$dbus_session_bus_address",
    ) || has(
        "no medium found",
    ) || has(
        "transport endpoint is not connected",
    ) {
        (
            "user_session_missing",
            "systemd user session not available (SSH without a login session?)".into(),
            Some(
                "enable linger with `loginctl enable-linger $USER`, or log in over a real session, then retry"
                    .into(),
            ),
        )
    } else if has("nosuchunit") || has("unit") && (has("not found") || has("could not be found")) {
        (
            "unit_missing",
            "systemd unit not found".into(),
            Some("run `podbox enable` to (re)install the unit, or `podbox build` first".into()),
        )
    } else if has("no such object") && source == Source::Podman {
        (
            "container_missing",
            "podman container not found".into(),
            Some("run `podbox build` and `podbox enable` first".into()),
        )
    } else if has("did not resolve to an alias") || has("short-name") && has("did not resolve") {
        (
            "image_unresolved",
            "image name did not resolve to a registry reference".into(),
            Some("use a fully-qualified image name (e.g. docker.io/library/…)".into()),
        )
    } else if has("address already in use")
        || has("port already in use")
        || has("listen failed") && has("port")
        || has("already allocated") && has("port")
    {
        (
            "port_allocated",
            "a mapped port is already in use on the host".into(),
            Some("free the port, or change the host port in [network]ports".into()),
        )
    } else if has("newuidmap") || has("subuid") || has("no subordinate") {
        (
            "subuid_missing",
            "subordinate UID/GID ranges not configured for this user".into(),
            Some("add a range for your user in /etc/subuid and /etc/subgid".into()),
        )
    } else if (has("netavark") || has("pasta"))
        && (has("not found")
            || has("could not find")
            || has("no such file")
            || has("failed to execute")
            || has("executable file not found"))
    {
        (
            "network_helper_missing",
            "podman network helper (netavark/pasta) not found".into(),
            Some(
                "install netavark (and pasta for rootless networking) with your package manager"
                    .into(),
            ),
        )
    } else if has("no space left on device") {
        (
            "disk_full",
            "no space left on device".into(),
            Some("free disk space (e.g. `podbox cache prune`), then retry".into()),
        )
    } else if has("cgroup v1") || has("cgroupv1") {
        (
            "cgroup_v1_unsupported",
            "cgroup v1 is not supported by this podman/systemd combination".into(),
            Some("boot with the unified cgroup v2 hierarchy enabled".into()),
        )
    } else if has("access denied") || has("polkit") || has("permission denied") {
        (
            "access_denied",
            "permission denied".into(),
            Some(
                "check that your user may manage user units/containers, and that \
                 home and mount directories are accessible"
                    .into(),
            ),
        )
    } else if has("oci runtime") || has("crun") {
        (
            "oci_runtime_failed",
            "container runtime (OCI) error".into(),
            Some("run `podbox logs <name>` for the runtime's own error output".into()),
        )
    } else if has("job for") && has("failed")
        || has("start request repeated too quickly")
        || has("start-limit")
        || has("start limit")
        || has("failed with result")
    {
        // Generic unit-failure shape last: a journal tail for a port or
        // subuid failure also carries "Failed with result …", and the
        // root-cause hint above must win over this one.
        (
            "unit_failed",
            "unit failed to start".into(),
            Some("run `podbox logs <name>` for the recent journal output".into()),
        )
    } else {
        return None;
    };

    Some(Problem {
        code,
        summary,
        hint,
        source,
        detail: Some(text.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stderr")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
    }

    fn classified(source: Source, stderr: &str) -> Problem {
        classify(source, stderr).expect("expected a classification")
    }

    // --- Captured real stderr (E0 fixtures) ---

    #[test]
    fn unit_missing_from_captured_systemctl_stderr() {
        let p = classified(Source::Systemd, &fixture("unit_missing_systemd.txt"));
        assert_eq!(p.code, "unit_missing");
        assert_eq!(p.source, Source::Systemd);
        assert!(
            p.hint
                .as_deref()
                .is_some_and(|h| h.contains("podbox enable"))
        );
    }

    #[test]
    fn user_session_missing_from_captured_systemctl_stderr() {
        let p = classified(
            Source::Systemd,
            &fixture("user_session_missing_systemd.txt"),
        );
        assert_eq!(p.code, "user_session_missing");
        assert!(
            p.hint
                .as_deref()
                .is_some_and(|h| h.contains("enable-linger"))
        );
    }

    #[test]
    fn unit_failed_from_captured_job_failure() {
        let p = classified(Source::Systemd, &fixture("unit_job_failed_systemd.txt"));
        assert_eq!(p.code, "unit_failed");
        assert!(p.detail.as_deref().is_some_and(|d| d.contains("Job for")));
    }

    #[test]
    fn image_unresolved_from_captured_podman_stderr() {
        let p = classified(Source::Podman, &fixture("podman_short_name.txt"));
        assert_eq!(p.code, "image_unresolved");
    }

    #[test]
    fn port_allocated_from_captured_pasta_stderr() {
        // Real pasta output: names pasta *and* the busy port — the port
        // shape must win over the network-helper shape.
        let p = classified(Source::Podman, &fixture("podman_port_allocated.txt"));
        assert_eq!(p.code, "port_allocated");
    }

    #[test]
    fn container_missing_reuses_existing_code_for_podman_inspect() {
        let p = classified(Source::Podman, &fixture("podman_inspect_missing.txt"));
        assert_eq!(p.code, "container_missing");
    }

    #[test]
    fn podbox_start_missing_fixture_is_already_a_podbox_error_shape() {
        // Captured `podbox start <missing>`: the container_missing error is
        // produced by podbox itself, so the classifier must not claim it
        // under the systemd source.
        assert!(classify(Source::Systemd, &fixture("podbox_start_missing.txt")).is_none());
    }

    // --- Synthetic inputs (patterns not cheaply capturable live) ---

    #[test]
    fn synthetic_subuid_and_helpers() {
        assert_eq!(
            classified(
                Source::Podman,
                "Error: newuidmap: write to newuidmap failed"
            )
            .code,
            "subuid_missing"
        );
        assert_eq!(
            classified(Source::Podman, "Error: cannot find subuid ranges for user").code,
            "subuid_missing"
        );
        assert_eq!(
            classified(Source::Podman, "Error: could not find netavark executable").code,
            "network_helper_missing"
        );
        assert_eq!(
            classified(
                Source::Podman,
                "Error: pasta: exec: \"pasta\": executable file not found in $PATH"
            )
            .code,
            "network_helper_missing"
        );
    }

    #[test]
    fn synthetic_disk_cgroup_access_oci() {
        assert_eq!(
            classified(
                Source::Podman,
                "Error: write failed: no space left on device"
            )
            .code,
            "disk_full"
        );
        assert_eq!(
            classified(Source::Host, "Error: cgroup v1 is not supported").code,
            "cgroup_v1_unsupported"
        );
        assert_eq!(
            classified(Source::Systemd, "Access denied (policykit).").code,
            "access_denied"
        );
        assert_eq!(
            classified(Source::Podman, "Error: OCI runtime error: crun failed").code,
            "oci_runtime_failed"
        );
    }

    #[test]
    fn start_limit_and_bus_disconnect_shapes() {
        assert_eq!(
            classified(
                Source::Systemd,
                "podbox-dev.service: Start request repeated too quickly."
            )
            .code,
            "unit_failed"
        );
        assert_eq!(
            classified(Source::Systemd, "Transport endpoint is not connected").code,
            "user_session_missing"
        );
    }

    #[test]
    fn unknown_stderr_is_not_classified() {
        assert!(classify(Source::Podman, "some brand-new failure mode").is_none());
        assert!(classify(Source::Systemd, "").is_none());
        assert!(classify(Source::Systemd, "  \n").is_none());
    }
}
