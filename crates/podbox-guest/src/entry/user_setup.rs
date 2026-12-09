use std::collections::HashMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A parsed `/etc/passwd` line: the numeric ids plus the login shell.
struct PasswdIds {
    uid: u32,
    gid: u32,
    shell: String,
}

/// Look `user` up in passwd-format text. Returns `None` for an unknown
/// user, a malformed line, or an empty shell field.
fn passwd_entry(passwd_content: &str, user: &str) -> Option<PasswdIds> {
    let line = passwd_content
        .lines()
        .find(|l| l.split(':').next().is_some_and(|n| n == user))?;
    let mut fields = line.split(':');
    let uid: u32 = fields.nth(2)?.parse().ok()?;
    let gid: u32 = fields.next()?.parse().ok()?;
    let shell = fields.nth(2)?.to_string();
    if shell.is_empty() {
        return None;
    }
    Some(PasswdIds { uid, gid, shell })
}

/// Login shell recorded for `user` in `/etc/passwd`, if any.
pub(super) fn passwd_shell(user: &str) -> Option<String> {
    let content = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd_entry(&content, user).map(|e| e.shell)
}

/// First shell binary present on this image, for fresh accounts.
fn best_shell() -> &'static str {
    ["/bin/bash", "/bin/zsh", "/bin/fish", "/bin/sh"]
        .into_iter()
        .find(|s| std::path::Path::new(s).exists())
        .unwrap_or("/bin/sh")
}

/// Create a fresh account for the host user (useradd, or adduser on
/// minimal images). Best-effort like the rest of setup: failures are
/// reported by the tools themselves, and the fail-closed privilege drop
/// in `run` still refuses to continue as root.
fn create_user(user: &str, uid: u32, gid: u32, home_dir: &Path) {
    let shell = best_shell();
    let status = std::process::Command::new("useradd")
        .args([
            "-u",
            &uid.to_string(),
            "-g",
            &gid.to_string(),
            "-d",
            &home_dir.to_string_lossy(),
            "-s",
            shell,
            "-m",
            user,
        ])
        .status();
    if status.is_err() || !status.unwrap().success() {
        let _ = std::process::Command::new("adduser")
            .args([
                "-u",
                &uid.to_string(),
                "-D",
                "-h",
                &home_dir.to_string_lossy(),
                "-s",
                shell,
                user,
            ])
            .status();
    }
}

/// Mounts at or below `dir`, parsed from a /proc/self/mountinfo dump.
///
/// The value is the mountinfo `root` field, the subpath of the mounted
/// filesystem. It distinguishes a Podman volume (`…/containers/storage/
/// volumes/<name>/_data`) from a host bind mount (`…/Projects`) without
/// guessing from the destination path.
///
/// Read-only host shares (fonts, icons, themes) are bind mounts under the
/// home: their ownership belongs to the host, not to this box, so the
/// ownership sweep skips them wholesale instead of chowning host state.
fn mounts_from(content: &str, dir: &Path) -> HashMap<PathBuf, PathBuf> {
    let mut out = HashMap::new();
    for line in content.lines() {
        // mountinfo layout: "id parent major:minor root mountpoint
        // options... - fstype source superopts" — fields 4 and 5 are the
        // mount root and the mount point, and everything after the "-"
        // separator is irrelevant here.
        let fields: Vec<&str> = line.split_whitespace().collect();
        if let (Some(mount_root), Some(mountpoint)) = (fields.get(3), fields.get(4))
            && Path::new(mountpoint).starts_with(dir)
        {
            out.insert(PathBuf::from(mountpoint), PathBuf::from(mount_root));
        }
    }
    out
}

/// Whether a mount comes from Podman's volume store.
///
/// Named volumes are the only mounts under the home that the box owns
/// outright: podbox creates them and nothing on the host can write them.
/// Bind mounts under the home belong to the host, even when their source
/// happens to live under a container store path.
fn is_podman_volume(mount_root: &Path) -> bool {
    mount_root
        .to_string_lossy()
        .contains("/containers/storage/volumes/")
}

/// Whether a home entry's (uid, gid) differ from the runtime user's. Pure,
/// so the rule stays testable without a real filesystem.
fn needs_repair(entry: (u32, u32), runtime: (u32, u32)) -> bool {
    entry != runtime
}

/// Chown everything below `root` to `uid:gid`, never following symlinks
/// and never entering nested mounts.
///
/// `root` itself is repaired by the caller. This is only used for Podman
/// volumes under the home, which the box owns; host bind mounts are never
/// entered.
fn repair_tree(root: &Path, uid: u32, gid: u32, mounts: &HashMap<PathBuf, PathBuf>) -> usize {
    let mut repaired = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            // `lchown`, not `chown`: a link's target may live on the host,
            // and following it would corrupt host ownership.
            if needs_repair((meta.uid(), meta.gid()), (uid, gid))
                && std::os::unix::fs::lchown(&path, Some(uid), Some(gid)).is_ok()
            {
                repaired += 1;
            }
            if meta.is_dir() && !mounts.contains_key(&path) {
                stack.push(path);
            }
        }
    }
    repaired
}

/// Chown every foreign-owned entry under `root` to `uid:gid`.
///
/// A box that once ran under a different userns mapping (or an image
/// skeleton, or a root-run first shell) leaves foreign-owned entries in the
/// home, and every later write into them fails: mise cannot create
/// `~/.cache`, fish cannot write its history. This repairs the whole home,
/// on every start, because it is cheap and idempotent.
///
/// Two deliberate omissions: symlinks are never followed (lchown changes
/// only the link, whose target may live on the host), and host bind mounts
/// are never entered — their ownership belongs to the host. Podman-managed
/// volumes are the exception: the box owns them, so a cache left root-owned
/// by an earlier `:U` mount (or a root-run build) is repaired recursively.
/// The home root itself is left alone: podbox created it, and rewriting a
/// volume mount point's ownership is the host's business, not a repair this
/// box should attempt.
fn repair_home_ownership(root: &Path, uid: u32, gid: u32) -> usize {
    let mounts =
        std::fs::read_to_string("/proc/self/mountinfo").map_or_default(|c| mounts_from(&c, root));
    let mut repaired = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // `symlink_metadata` + `lchown`: probe and change the link itself,
            // never its target, which may live on the host.
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if needs_repair((meta.uid(), meta.gid()), (uid, gid))
                && std::os::unix::fs::lchown(&path, Some(uid), Some(gid)).is_ok()
            {
                repaired += 1;
            }
            if meta.is_dir() {
                match mounts.get(&path) {
                    Some(mount_root) if is_podman_volume(mount_root) => {
                        repaired += repair_tree(&path, uid, gid, &mounts);
                    }
                    Some(_) => {}
                    None => stack.push(path),
                }
            }
        }
    }
    repaired
}

/// Create a system user matching the host UID/GID, set up passwordless sudo,
/// and ensure runtime directories are owned by the user.
///
/// When the home directory already exists (e.g. bind-mounted), its actual
/// owner UID from the filesystem is used instead of `HOST_UID`, because
/// UserNS=keep-id keeps the host user's ids inside the container.  The chown
/// step is skipped entirely for pre-existing directories to avoid corrupting
/// host ownership.
///
/// All operations are idempotent — safe to call on every container start.
#[allow(clippy::too_many_lines)]
pub(super) fn setup_user(user: &str, uid: u32, gid: u32) {
    let home_dir = Path::new("/home").join(user);

    // /run is tmpfs, so this marker is recreated on every container
    // boot, not on every exec into a running container.  Skipping
    // setup_user on subsequent execs removes a noticeable amount of
    // per-exec latency (useradd/groupadd/chmod on every shell entry).
    let marker = Path::new("/run/podbox/.setup_done");
    if marker.exists() {
        return;
    }

    // Advisory file locking via fd-lock (flock) to prevent concurrent
    // setup_user calls from corrupting /etc/passwd and /etc/group.
    // flock auto-releases if the process crashes — no stale locks.
    let lock_path = Path::new("/run/podbox/setup.lock");
    let _ = std::fs::create_dir_all(lock_path.parent().unwrap());
    let Ok(lock_file) = std::fs::File::create(lock_path) else {
        return;
    };
    let mut lock = fd_lock::RwLock::new(lock_file);
    let Ok(_guard) = lock.write() else { return };
    if marker.exists() {
        return;
    }

    let passwd = || std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group_file = || std::fs::read_to_string("/etc/group").unwrap_or_default();

    // If a user with the target UID already exists under a different name,
    // remove it so we can create ours with the correct UID.
    if let Some(existing) = passwd()
        .lines()
        .find(|l| l.split(':').nth(2).is_some_and(|u| u == uid.to_string()))
        .and_then(|l| l.split(':').next())
        && existing != user
    {
        // Reuse the numeric id: drop the squatter so the useradd below can
        // claim the UID. Logged, since this deletes an image-shipped account.
        eprintln!("podbox-guest: removing a conflicting image account to reuse the runtime id");
        let _ = std::process::Command::new("userdel")
            .arg("-r")
            .arg(existing)
            .status();
    }

    // 1. Group
    let group_exists = group_file()
        .lines()
        .any(|l| l.starts_with(&format!("{user}:")));
    if !group_exists {
        let status = std::process::Command::new("groupadd")
            .args(["-g", &gid.to_string(), user])
            .status();
        if status.is_err() || !status.unwrap().success() {
            let _ = std::process::Command::new("addgroup")
                .args(["-g", &gid.to_string(), user])
                .status();
        }
    }

    // 2. User: create it, or reconcile an existing name onto our ids. An
    // image that already ships `user` with a different UID/GID would
    // otherwise leave `setuid` on an id with no passwd entry ("I have no
    // name!") and a broken `$HOME`.
    match passwd_entry(&passwd(), user) {
        None => create_user(user, uid, gid, &home_dir),
        Some(existing) if existing.uid != uid || existing.gid != gid => {
            let status = std::process::Command::new("usermod")
                .args([
                    "-u",
                    &uid.to_string(),
                    "-g",
                    &gid.to_string(),
                    "-d",
                    &home_dir.to_string_lossy(),
                    "-s",
                    best_shell(),
                    user,
                ])
                .status();
            if status.is_err() || !status.unwrap().success() {
                eprintln!(
                    "podbox-guest: cannot reconcile the runtime account; the shell may show \
                     'I have no name!'"
                );
            }
        }
        Some(_) => {}
    }

    // Make the home directory accessible (read+execute) to other users
    // and writable by the dynamic user.  755 (not 777) limits damage if
    // an untrusted process runs inside the container — it can read config
    // but cannot clobber the home directory.  chmod is safe because it
    // does NOT change ownership through the idmapped mount.
    let _ = std::process::Command::new("chmod")
        .args(["755", &home_dir.to_string_lossy()])
        .status();

    // 3. Supplementary groups — try common group names portably
    let supp_groups = ["wheel", "sudo", "video", "audio", "render", "input"];
    let existing_groups: Vec<&str> = supp_groups
        .iter()
        .filter(|g| {
            group_file()
                .lines()
                .any(|l| l.starts_with(&format!("{g}:")))
        })
        .copied()
        .collect();
    if !existing_groups.is_empty() {
        // Prefer usermod for transactional updates that keep /etc/gshadow in sync
        let mut usermod_ok = false;
        let groups_arg = existing_groups.join(",");
        if let Ok(status) = std::process::Command::new("usermod")
            .args(["-aG", &groups_arg, user])
            .status()
        {
            usermod_ok = status.success();
        }
        // Fall back to manual /etc/group patching only if usermod is unavailable or failed
        if !usermod_ok {
            let group_content = std::fs::read_to_string("/etc/group").unwrap_or_default();
            let mut modified = false;
            let patched: String = group_content
                .lines()
                .map(|line| {
                    let parts: Vec<&str> = line.splitn(4, ':').collect();
                    if parts.len() == 4 && existing_groups.contains(&parts[0]) {
                        let members = parts[3];
                        if members.split(',').any(|m| m == user) {
                            return line.to_string();
                        }
                        modified = true;
                        if members.is_empty() {
                            format!("{}:{}:{}:{}", parts[0], parts[1], parts[2], user)
                        } else {
                            format!(
                                "{}:{}:{}:{},{}",
                                parts[0], parts[1], parts[2], members, user
                            )
                        }
                    } else {
                        line.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            if modified {
                let _ = std::fs::write("/etc/group", patched + "\n");
            }
        }
    }

    // 4. Passwordless sudo, one file per user so removing a container
    // user cannot revoke another's access. The empty password also lets
    // `su` work on images without sudo.
    let sudoers_dir = Path::new("/etc/sudoers.d");
    if sudoers_dir.exists() {
        let _ = std::fs::remove_file(sudoers_dir.join("podbox"));
        let sudo_file = sudoers_dir.join(format!("podbox-{user}"));
        let _ = std::fs::write(&sudo_file, format!("{user} ALL=(ALL) NOPASSWD: ALL\n"));
        let _ = std::fs::set_permissions(&sudo_file, PermissionsExt::from_mode(0o440));
        let _ = std::process::Command::new("passwd")
            .args(["-d", user])
            .status();
    }

    // 5. Make runtime directory writable by all
    let runtime_dir = podbox_protocol::sysutil::xdg_runtime_dir();
    let _ = std::process::Command::new("chmod")
        .args(["777", &runtime_dir.to_string_lossy()])
        .status();

    // 6. Flatpak-info compatibility symlink (points to read-only host mount)
    let flatpak_info_symlink = Path::new(&runtime_dir).join("flatpak-info");
    let _ = std::fs::remove_file(&flatpak_info_symlink);
    let _ = std::os::unix::fs::symlink("//.flatpak-info", &flatpak_info_symlink);

    // 7. dconf subdirectory
    let dconf_dir = Path::new(&runtime_dir).join("dconf");
    let _ = std::fs::create_dir_all(&dconf_dir);
    let owner = format!("{uid}:{gid}");
    let _ = std::process::Command::new("chown")
        .args([&owner, dconf_dir.to_str().unwrap_or_default()])
        .status();
    let _ = std::process::Command::new("chmod")
        .args(["700", &dconf_dir.to_string_lossy()])
        .status();

    // 8. XDG data dirs must exist (distro skeletons do not ship them), then
    //    the whole home is swept for foreign ownership.  Anything mis-owned
    //    — a leftover from an earlier userns mapping, an image skeleton, a
    //    root-run first shell — breaks user writes (mise cannot create
    //    ~/.cache, fish cannot write its history).  The sweep is idempotent
    //    and silent when clean; read-only host bind mounts keep the host's
    //    ownership.
    let local_dir = home_dir.join(".local");
    let share_dir = local_dir.join("share");
    for dir in [&local_dir, &share_dir, &share_dir.join("fish")] {
        let _ = std::fs::create_dir_all(dir);
    }
    let repaired = repair_home_ownership(&home_dir, uid, gid);
    if repaired > 0 {
        eprintln!(
            "podbox-guest: home: repaired ownership of {repaired} entry(ies) left by an earlier userns mapping"
        );
    }

    // 9. Mark setup complete so subsequent execs in the same container
    // skip this whole block.  /run is tmpfs — re-runs once per boot.
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(marker, b"");

    // fd-lock guard drops → flock released automatically
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
         alice:x:1000:1000:Alice:/home/alice:/bin/zsh\n\
         noshell:x:1001:1001::/home/noshell:\n";

    #[test]
    fn passwd_entry_parses_ids_and_shell() {
        let entry = passwd_entry(PASSWD, "alice").expect("alice must parse");
        assert_eq!((entry.uid, entry.gid), (1000, 1000));
        assert_eq!(entry.shell, "/bin/zsh");
    }

    #[test]
    fn passwd_entry_rejects_unknown_users_and_empty_shells() {
        assert!(passwd_entry(PASSWD, "nobody").is_none());
        assert!(passwd_entry(PASSWD, "noshell").is_none());
        assert!(passwd_entry("garbage-without-colons", "garbage-without-colons").is_none());
    }

    #[test]
    fn mismatched_ids_are_detected_for_reconciliation() {
        // Image ships `alice` as 1001:1001 while the host is 1000:1000.
        let squatter = passwd_entry("alice:x:1001:1001::/home/alice:/bin/sh\n", "alice").unwrap();
        assert!(squatter.uid != 1000 || squatter.gid != 1000);
    }

    #[test]
    fn mountinfo_mount_points_and_roots_are_parsed() {
        // Real shapes: optional fields sit between the options and the "-"
        // separator, so the mount root and point stay at indexes 3 and 4.
        let content = "36 35 98:0 / / rw,relatime shared:1 - ext4 /dev/root rw\n\
                       45 35 0:61 /@home/bet/containers/android /home/bet/containers/android rw,relatime master:1 - btrfs /dev/sdb1 rw\n\
                       46 45 0:62 /@home/bet/containers/android/.fonts /home/bet/containers/android/.fonts ro,relatime master:2 - btrfs /dev/sdb2 ro\n\
                       47 45 0:63 / /etc/hosts rw,relatime - ext4 /dev/sdb3 rw\n";
        let home = Path::new("/home/bet/containers/android");
        let mounts = mounts_from(content, home);
        // The home volume and the read-only shares under it: skip both, but
        // keep the mount root so the sweep can tell volumes from binds.
        assert_eq!(
            mounts.get(home).map(PathBuf::as_path),
            Some(Path::new("/@home/bet/containers/android"))
        );
        assert!(
            mounts.contains_key(Path::new("/home/bet/containers/android/.fonts")),
            "{mounts:?}"
        );
        // Outside the home is not ours to skip.
        assert!(!mounts.contains_key(Path::new("/etc/hosts")), "{mounts:?}");
        // A mountinfo line without optional fields parses the same.
        let minimal = "25 1 0:22 / /home/bet/containers/android rw - ext4 /dev/sda4 rw\n";
        assert_eq!(
            mounts_from(minimal, home).get(home).map(PathBuf::as_path),
            Some(Path::new("/"))
        );
    }

    #[test]
    fn podman_volume_mounts_are_recognised_by_their_store_root() {
        for root in [
            "/@home/bet/.local/share/containers/storage/volumes/podbox-cache-mbx/_data",
            "/var/lib/containers/storage/volumes/podbox-cache-cargo-registry/_data",
        ] {
            assert!(is_podman_volume(Path::new(root)), "{root}");
        }
        for root in ["/@home/bet/Projects", "/@home/bet/.cache/mbx"] {
            assert!(!is_podman_volume(Path::new(root)), "{root}");
        }
    }

    #[test]
    fn ownership_repair_rule_needs_both_ids_to_match() {
        // The runtime user owns what it owns.
        assert!(!needs_repair((1000, 1000), (1000, 1000)));
        // The poisoning case from a different userns mapping.
        assert!(needs_repair((100_000, 100_000), (1000, 1000)));
        // A foreign gid alone still breaks writes.
        assert!(needs_repair((1000, 100_001), (1000, 1000)));
    }
}
