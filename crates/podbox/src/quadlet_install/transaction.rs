use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::units;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransactionState {
    Prepared,
    Committed,
    RolledBack,
    RollbackFailed,
}

/// Snapshot of every path a Quadlet install may replace.
///
/// The transaction owns the previous state explicitly. Rollback restores whole
/// directory trees (including the application layout and clean-stop drop-in),
/// not just the two unit files that happened to be easy to name.
pub(super) struct InstallTransaction {
    roots: Vec<PriorNode>,
    state: TransactionState,
}

#[derive(Debug)]
struct PriorNode {
    path: PathBuf,
    kind: PriorKind,
}

#[derive(Debug)]
enum PriorKind {
    Missing,
    File { bytes: Vec<u8>, mode: u32 },
    Symlink(PathBuf),
    Directory { mode: u32, children: Vec<PriorNode> },
}

impl InstallTransaction {
    pub(super) fn snapshot(name: &str, qdir: &Path, sdir: &Path) -> Result<Self> {
        let mut paths = vec![
            qdir.join(format!("{name}.container")),
            qdir.join(format!("{name}.build")),
            qdir.join(name),
        ];
        paths.extend(
            units::custom_unit_filenames(name)
                .iter()
                .map(|file| sdir.join(file)),
        );
        paths.push(sdir.join(format!("{name}.service.d")));

        let roots = paths
            .into_iter()
            .map(|path| {
                let kind = snapshot_path(&path).with_context(|| {
                    format!(
                        "failed to snapshot '{}' for install rollback",
                        path.display()
                    )
                })?;
                Ok(PriorNode { path, kind })
            })
            .collect::<Result<Vec<_>>>()?;

        tracing::debug!(
            roots = roots.len(),
            "quadlet install transaction prepared (spec 13/SM9: snapshot + per-path undo)"
        );
        Ok(Self {
            roots,
            state: TransactionState::Prepared,
        })
    }

    /// Mark a successful install. A committed transaction cannot roll back.
    pub(super) fn commit(&mut self) {
        tracing::debug!("quadlet install transaction committed");
        self.state = TransactionState::Committed;
    }

    /// Restore the snapshotted paths, returning the number that failed.
    ///
    /// Spec 13/SM9: the steps here were already enum-shaped —
    /// `TransactionState` is the lifecycle, `PriorKind` + `restore_path`
    /// is the per-path undo — so no `Step` enum was introduced; the
    /// remaining work (writing the new units) is linear code in the
    /// caller, whose failure simply triggers this rollback.
    pub(super) fn rollback(&mut self) -> usize {
        if self.state != TransactionState::Prepared {
            return 0;
        }
        tracing::debug!(
            roots = self.roots.len(),
            "quadlet install transaction rolling back"
        );
        let mut failed = 0;
        for root in &self.roots {
            if let Err(error) = restore_path(&root.path, &root.kind) {
                eprintln!(
                    "Warning: rollback could not restore '{}': {error:#}",
                    root.path.display()
                );
                failed += 1;
            }
        }
        self.state = if failed == 0 {
            TransactionState::RolledBack
        } else {
            TransactionState::RollbackFailed
        };
        tracing::debug!(
            failed,
            "quadlet install transaction rollback outcome: {:?}",
            self.state
        );
        failed
    }

    #[cfg(test)]
    fn state(&self) -> TransactionState {
        self.state
    }
}

fn snapshot_path(path: &Path) -> io::Result<PriorKind> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(PriorKind::Missing),
        Err(error) => return Err(error),
    };

    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Ok(PriorKind::Symlink(fs::read_link(path)?));
    }
    if file_type.is_file() {
        return Ok(PriorKind::File {
            bytes: fs::read(path)?,
            mode: meta.permissions().mode() & 0o7777,
        });
    }
    if file_type.is_dir() {
        let mut children = fs::read_dir(path)?
            .map(|entry| {
                let entry = entry?;
                let child_path = entry.path();
                let kind = snapshot_path(&child_path)?;
                Ok(PriorNode {
                    path: child_path,
                    kind,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        children.sort_by(|a, b| a.path.cmp(&b.path));
        return Ok(PriorKind::Directory {
            mode: meta.permissions().mode() & 0o7777,
            children,
        });
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unsupported file type at '{}'", path.display()),
    ))
}

fn restore_path(path: &Path, kind: &PriorKind) -> Result<()> {
    match kind {
        PriorKind::Missing => Ok(remove_existing(path)?),
        PriorKind::File { bytes, mode } => {
            remove_existing(path)?;
            create_parent(path)?;
            crate::fsutil::write_atomic(path, bytes)?;
            fs::set_permissions(path, fs::Permissions::from_mode(*mode))?;
            Ok(())
        }
        PriorKind::Symlink(target) => {
            remove_existing(path)?;
            create_parent(path)?;
            symlink(target, path)?;
            Ok(())
        }
        PriorKind::Directory { mode, children } => {
            remove_existing(path)?;
            fs::create_dir_all(path)?;
            for child in children {
                restore_path(&child.path, &child.kind)?;
            }
            fs::set_permissions(path, fs::Permissions::from_mode(*mode))?;
            Ok(())
        }
    }
}

fn remove_existing(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn create_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_restores_files_directories_symlinks_and_missing_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let qdir = temp.path().join("quadlet");
        let sdir = temp.path().join("systemd");
        fs::create_dir_all(&qdir).unwrap();
        fs::create_dir_all(&sdir).unwrap();

        let flat = qdir.join("box.container");
        let app = qdir.join("box");
        let socket = sdir.join("box.socket");
        let dropin = sdir.join("box.service.d");
        fs::write(&flat, b"old flat").unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("box.container"), b"old app").unwrap();
        fs::write(&socket, b"old socket").unwrap();
        fs::create_dir_all(&dropin).unwrap();
        fs::write(dropin.join("99-podbox-clean-stop.conf"), b"old dropin").unwrap();
        let link = dropin.join("box-link");
        symlink("old-target", &link).unwrap();

        let mut transaction = InstallTransaction::snapshot("box", &qdir, &sdir).unwrap();

        fs::remove_file(&flat).unwrap();
        fs::write(&flat, b"new flat").unwrap();
        fs::remove_dir_all(&app).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("new-file"), b"new").unwrap();
        fs::remove_file(&socket).unwrap();
        fs::remove_dir_all(&dropin).unwrap();
        fs::create_dir_all(&dropin).unwrap();
        fs::write(dropin.join("new.conf"), b"new").unwrap();
        symlink("new-target", &link).unwrap();
        fs::write(qdir.join("box.build"), b"new build").unwrap();

        assert_eq!(transaction.rollback(), 0);
        assert_eq!(transaction.state(), TransactionState::RolledBack);
        assert_eq!(fs::read(&flat).unwrap(), b"old flat");
        assert_eq!(fs::read(app.join("box.container")).unwrap(), b"old app");
        assert!(!app.join("new-file").exists());
        assert_eq!(fs::read(&socket).unwrap(), b"old socket");
        assert_eq!(
            fs::read(dropin.join("99-podbox-clean-stop.conf")).unwrap(),
            b"old dropin"
        );
        assert!(!dropin.join("new.conf").exists());
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("old-target"));
        assert!(!qdir.join("box.build").exists());
    }

    #[test]
    fn committed_transaction_is_not_rolled_back() {
        let temp = tempfile::tempdir().expect("tempdir");
        let qdir = temp.path().join("quadlet");
        let sdir = temp.path().join("systemd");
        fs::create_dir_all(&qdir).unwrap();
        fs::create_dir_all(&sdir).unwrap();
        fs::write(qdir.join("box.container"), b"old").unwrap();

        let mut transaction = InstallTransaction::snapshot("box", &qdir, &sdir).unwrap();
        transaction.commit();
        fs::write(qdir.join("box.container"), b"new").unwrap();
        assert_eq!(transaction.rollback(), 0);
        assert_eq!(fs::read(qdir.join("box.container")).unwrap(), b"new");
    }
}
