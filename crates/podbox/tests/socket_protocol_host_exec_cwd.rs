#![allow(clippy::unwrap_used, clippy::expect_used)]
//! V2 host-exec working-directory mapping, fallback, and refusal tests.

#[path = "support/socket_protocol.rs"]
mod socket_protocol;

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use podbox::config::{Config, HostExecEntry};
use podbox::protocol::{CAP_HOST_EXEC, CAP_HOST_EXEC_FDS, GuestMessage, HostMessage, write_frame};
use podbox::socket_host::{CwdMap, serve_connection};
use socket_protocol::{Recorder, enabled_config, finish, hello, recv, send};

/// Hello with `host_exec_fds` granted.
fn hello_fds() -> GuestMessage {
    hello(&[CAP_HOST_EXEC, CAP_HOST_EXEC_FDS])
}

/// Serialize a `HostExecV2` frame and send it with descriptors attached,
/// exactly the way the guest shim does.
fn send_v2_with_fds(c: &mut UnixStream, msg: &GuestMessage, fds: &[OwnedFd]) {
    let mut wire = Vec::new();
    write_frame(&mut wire, msg).unwrap();
    let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
    podbox::protocol::sysutil::send_bytes_with_fds(c, &[&wire], &borrowed).unwrap();
}

/// A pipe whose read end the child will take as one of its stdio fds.
/// Sending the descriptors over SCM_RIGHTS transfers the *same pipe*, so
/// the bytes the guest writes are the bytes the child reads — with no
/// protocol frame carrying them at all.
fn pipe_pair() -> (OwnedFd, OwnedFd) {
    let (read, write) = std::io::pipe().unwrap();
    (read.into(), write.into())
}

/// A config that also allowlists `sleep` for the relay test.
fn fds_config() -> Config {
    let mut cfg = enabled_config();
    cfg.integration
        .host_exec
        .allowlist
        .as_mut()
        .unwrap()
        .insert(
            "sleep".to_string(),
            HostExecEntry::Simple("/usr/bin/sleep".into()),
        );
    cfg
}

/// Start the loop with an explicitly pinned cwd map.
fn start_cwd(
    cfg: Config,
    cwd_map: CwdMap,
    rec: Arc<Recorder>,
) -> (UnixStream, JoinHandle<anyhow::Result<()>>) {
    let (client, mut server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let handle =
        std::thread::spawn(move || serve_connection(&mut server, &cfg, "dev", &*rec, &cwd_map));
    (client, handle)
}

/// A V2 request with a guest working directory attached.
fn v2_cwd(cmd: &str, args: Vec<String>, cwd: Option<String>) -> GuestMessage {
    GuestMessage::HostExecV2 {
        cmd: cmd.into(),
        args,
        env: vec![],
        cwd,
        tty: false,
    }
}

/// A allowlisted script that prints its working directory.
fn pwd_script(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("showpwd.sh");
    std::fs::write(&script, "#!/bin/sh\npwd\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script.to_string_lossy().into_owned()
}

/// Config + cwd map pair used by the cwd tests: the container's staging
/// home, the "host home" the map falls back to, and a container-side cwd
/// under the map's derived container-home prefix.
struct CwdFixture {
    staging: tempfile::TempDir,
    fallback: tempfile::TempDir,
    cfg: Config,
    cwd_map: CwdMap,
}

impl CwdFixture {
    /// A fds-capable config allowlisting a `pwd` script, whose home is the
    /// staging dir, whose cwd policy is `policy`, and whose cwd map is
    /// built against `fallback` as the host home.
    fn new(policy: podbox::config::HostExecCwd) -> Self {
        Self::with_refuse_home(policy, true)
    }

    fn with_refuse_home(policy: podbox::config::HostExecCwd, refuse_home: bool) -> Self {
        let staging = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        let mut cfg = fds_config();
        let path = pwd_script(staging.path());
        let entry = if refuse_home {
            // Exercise the simple form's default-on guard at runtime.
            HostExecEntry::Simple(path)
        } else {
            HostExecEntry::Detailed {
                path,
                filter: false,
                shim: true,
                refuse_home: false,
                timeout: None,
                args: None,
            }
        };
        cfg.integration
            .host_exec
            .allowlist
            .as_mut()
            .unwrap()
            .insert("showpwd".to_string(), entry);
        cfg.integration.host_exec.cwd = policy;
        // The map is built from a config whose home is the staging dir;
        // rebuilding through `Config::parse` keeps the fixture closely
        // aligned with a real parsed definition.
        let home = staging.path().to_string_lossy().into_owned();
        let mut mapped_home = Config::parse(&format!(
            "[image]\nbase = \"fedora:41\"\nname = \"env\"\n[container]\nname = \"env\"\nhome = \"{home}\"\n"
        ))
        .unwrap();
        let container_user = fallback
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("root");
        // A deliberately dangerous mapping used to prove the guard also
        // rejects a translation that resolves exactly to host home.
        mapped_home.container.mounts.extra.push(format!(
            "{}:/home/{container_user}/hosthome",
            fallback.path().display()
        ));
        let cwd_map = CwdMap::build(&mapped_home, None, fallback.path());
        Self {
            staging,
            fallback,
            cfg,
            cwd_map,
        }
    }
}

/// With cwd = "map", the child starts in the host directory the guest cwd
/// is bound from: a guest `…/projects` ends up in the staging home's
/// `projects`, and the exit is clean.
#[test]
fn mapped_guest_cwd_starts_the_child_on_the_host_path() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Map);
    let container_user = fix
        .fallback
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("root");
    let sub = fix.staging.path().join("subdir");
    std::fs::create_dir(&sub).unwrap();

    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    let (out_r, out_w) = pipe_pair();
    let (_, stderr_w) = pipe_pair();
    send_v2_with_fds(
        &mut c,
        &v2_cwd(
            "showpwd",
            vec![],
            Some(format!("/home/{container_user}/subdir")),
        ),
        &[pipe_pair().0, out_w, stderr_w],
    );
    let mut out = String::new();
    use std::io::Read;
    std::fs::File::from(out_r).read_to_string(&mut out).unwrap();
    assert_eq!(
        out.trim(),
        sub.canonicalize().unwrap().to_string_lossy().to_string(),
        "the child ran in the mapped host directory"
    );
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 0, .. }
    ));
    finish(c, h).unwrap();
}

/// With `refuse_home = false`, cwd = "map" keeps the historical fallback:
/// a guest path with no binding starts in the host home and the guest gets
/// a stderr note naming the unmapped path before the child's output.
#[test]
fn unmapped_guest_cwd_falls_back_when_refuse_home_is_disabled() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::with_refuse_home(HostExecCwd::Map, false);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    let (out_r, out_w) = pipe_pair();
    let (our_err, err_w) = pipe_pair();
    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some("/srv/unmapped-dir".into())),
        &[pipe_pair().0, out_w, err_w],
    );

    let mut err = String::new();
    use std::io::Read;
    std::fs::File::from(our_err)
        .read_to_string(&mut err)
        .unwrap();
    assert!(
        err.contains("no mapping to the host") && err.contains("/srv/unmapped-dir"),
        "warning should name the guest path: {err:?}"
    );

    let mut out = String::new();
    std::fs::File::from(out_r).read_to_string(&mut out).unwrap();
    assert_eq!(
        out.trim(),
        fix.fallback
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string(),
        "fallback start directory is the host home of the map"
    );
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 0, .. }
    ));
    finish(c, h).unwrap();
}

/// The default per-entry guard turns an unmapped `map` request into a typed
/// refusal instead of falling back to host home. Legacy requests remain
/// usable on the same connection.
#[test]
fn refuse_home_rejects_an_unmapped_cwd_by_default() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Map);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    let guest = "/srv/unmapped-dir".to_string();
    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some(guest.clone())),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(reason.contains(&guest), "reason names the path: {reason:?}");
            assert!(
                reason.contains("refuse_home"),
                "reason names the guard: {reason:?}"
            );
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }

    send(
        &mut c,
        &GuestMessage::HostExec {
            cmd: "echo".into(),
            args: vec!["legacy-after-refuse".into()],
        },
    );
    match recv(&mut c) {
        HostMessage::HostExecStdout { data } => assert!(data.contains("legacy-after-refuse")),
        other => panic!("expected the legacy session to survive, got {other:?}"),
    }
    assert!(matches!(recv(&mut c), HostMessage::HostExecDone { .. }));
    finish(c, h).unwrap();
}

/// `refuse_home = true` also overrides an explicit global `cwd = "home"`.
#[test]
fn refuse_home_overrides_the_home_cwd_policy() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Home);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some("/home/somewhere/projects".into())),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(
                reason.contains("refuse_home"),
                "reason names the guard: {reason:?}"
            );
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }
    finish(c, h).unwrap();
}

/// A V2 request without a cwd would historically start in host home; the
/// default guard refuses that outcome too.
#[test]
fn refuse_home_rejects_a_missing_guest_cwd() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Map);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], None),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(
                reason.contains("no guest working directory"),
                "reason: {reason:?}"
            );
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }
    finish(c, h).unwrap();
}

/// A successful translation is still refused when it resolves exactly to
/// host home; subdirectories such as Projects remain allowed.
#[test]
fn refuse_home_rejects_a_mapping_to_the_host_home() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Map);
    let container_user = fix
        .fallback
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("root");
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    send_v2_with_fds(
        &mut c,
        &v2_cwd(
            "showpwd",
            vec![],
            Some(format!("/home/{container_user}/hosthome")),
        ),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(
                reason.contains("refuse_home"),
                "reason names the guard: {reason:?}"
            );
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }
    finish(c, h).unwrap();
}

/// A mount whose host path is the real home directory is still refused when
/// the map's host home is reached through a symlink.
#[test]
fn refuse_home_rejects_a_symlinked_host_home_mapping() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Map);
    let aliases = tempfile::tempdir().unwrap();
    let home_alias = aliases.path().join("home-alias");
    std::os::unix::fs::symlink(fix.fallback.path(), &home_alias).unwrap();

    let mut mapped_home = Config::parse(&format!(
        "[image]\nbase = \"fedora:41\"\nname = \"env\"\n[container]\nname = \"env\"\nhome = \"{}\"\n",
        fix.staging.path().display()
    ))
    .unwrap();
    mapped_home.container.mounts.extra.push(format!(
        "{}:/home/home-alias/hosthome",
        fix.fallback.path().display()
    ));
    let cwd_map = CwdMap::build(&mapped_home, None, &home_alias);

    let (mut c, h) = start_cwd(fix.cfg, cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));
    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some("/home/home-alias/hosthome".into())),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(
                reason.contains("refuse_home"),
                "reason names the guard: {reason:?}"
            );
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }
    finish(c, h).unwrap();
}

/// With cwd = "refuse", an unmappable guest path is a typed error naming
/// the path, nothing runs, and legacy requests are refused by the same
/// policy because they carry no guest working directory.
#[test]
fn refuse_policy_rejects_an_unmapped_cwd_without_executing() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::new(HostExecCwd::Refuse);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    let guest = "/srv/nowhere".to_string();
    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some(guest.clone())),
        &[pipe_pair().0, pipe_pair().1, pipe_pair().1],
    );
    match recv(&mut c) {
        HostMessage::Error { reason, code } => {
            assert!(reason.contains(&guest), "reason names the path: {reason:?}");
            assert_eq!(code.as_deref(), Some("not_allowed"));
        }
        other => panic!("expected typed Error, got {other:?}"),
    }
    // A legacy request carries no guest cwd, so the same `refuse` policy
    // turns it down instead of silently running it in host home.
    send(
        &mut c,
        &GuestMessage::HostExec {
            cmd: "echo".into(),
            args: vec!["after-refuse".into()],
        },
    );
    match recv(&mut c) {
        HostMessage::HostExecStderr { data } => {
            assert!(data.contains("cwd = \"refuse\""), "reason: {data:?}");
        }
        other => panic!("expected legacy refusal, got {other:?}"),
    }
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 1, .. }
    ));
    finish(c, h).unwrap();
}

/// With `refuse_home = false`, the `home` cwd policy ignores the guest
/// path: the child starts in the host home and no warning is emitted.
#[test]
fn home_cwd_policy_ignores_the_guest_path_when_refuse_home_is_disabled() {
    use podbox::config::HostExecCwd;
    let fix = CwdFixture::with_refuse_home(HostExecCwd::Home, false);
    let (mut c, h) = start_cwd(fix.cfg, fix.cwd_map, Arc::default());
    send(&mut c, &hello_fds());
    drop(recv(&mut c));

    let (out_r, out_w) = pipe_pair();
    let (our_err, err_w) = pipe_pair();
    send_v2_with_fds(
        &mut c,
        &v2_cwd("showpwd", vec![], Some("/home/somewhere/projects".into())),
        &[pipe_pair().0, out_w, err_w],
    );

    let mut err = String::new();
    use std::io::Read;
    std::fs::File::from(our_err)
        .read_to_string(&mut err)
        .unwrap();
    assert!(
        err.is_empty(),
        "no warning under the default policy: {err:?}"
    );

    let mut out = String::new();
    std::fs::File::from(out_r).read_to_string(&mut out).unwrap();
    assert_eq!(
        out.trim(),
        fix.fallback
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string(),
        "the guest cwd is ignored: the child starts in the host home"
    );
    assert!(matches!(
        recv(&mut c),
        HostMessage::HostExecDone { exit_code: 0, .. }
    ));
    finish(c, h).unwrap();
}
