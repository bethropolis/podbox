//! Unix-only process helpers both the host CLI and the guest daemon need.
//!
//! Small, dependency-light implementations shared so each of them exists
//! exactly once: the built-in guest cannot be rebuilt for users, but its
//! behaviour tracks the host whenever the helpers agree. Keep this module
//! free of podbox types — it only touches the standard library plus the
//! `rustix`/`signal-hook` shims, so the wire-pure core of the crate
//! stays usable from wasm targets (this module is compiled out there).

use std::ffi::OsString;
use std::io::{self, IoSlice};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// `$XDG_RUNTIME_DIR`, or the fallback every caller re-derived by hand: the
/// uid's systemd user-runtime directory. Matches how systemd populates the
/// variable for user sessions, so the fallback only ever fires outside one.
pub fn xdg_runtime_dir() -> PathBuf {
    xdg_runtime_dir_from(
        |key| std::env::var_os(key),
        rustix::process::getuid().as_raw(),
    )
}

/// Pure core of [`xdg_runtime_dir`]: `lookup("XDG_RUNTIME_DIR")` when set
/// and non-empty, else `/run/user/<uid>`. Factored out so tests exercise
/// the selection logic without mutating the process environment.
fn xdg_runtime_dir_from(lookup: impl Fn(&str) -> Option<OsString>, uid: u32) -> PathBuf {
    lookup("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{uid}")))
}

/// Open a pidfd for `pid` (Linux 5.3+).
///
/// Returns `Err` on old kernels or when the pid does not exist.
pub fn open_pidfd(pid: i32) -> std::io::Result<std::os::fd::OwnedFd> {
    let pid = rustix::process::Pid::from_raw(pid)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid PID"))?;
    rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
        .map_err(std::io::Error::from)
}

/// Register SIGTERM/SIGINT handlers that set the returned flag.
///
/// Callers poll this on their loop tick, so no SA_RESTART/EINTR coordination
/// is needed and every event loop turns the same flag into a clean exit.
pub fn install_shutdown_signal_handler() -> Arc<AtomicBool> {
    use signal_hook::consts::{SIGINT, SIGTERM};

    let shutdown = Arc::new(AtomicBool::new(false));
    for sig in [SIGTERM, SIGINT] {
        // Registration failure only happens before the flag exists; nothing
        // to return can express it better than ignoring a failed signal
        // handler like every duplicated copy did.
        let _ = signal_hook::flag::register(sig, Arc::clone(&shutdown)); // best effort: handler registration failure has no better fallback here (see above)
    }
    shutdown
}

/// Wait for `child`, SIGKILLing it once `timeout` has elapsed.
pub fn wait_child_timeout(
    child: Child,
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    let pid = rustix::process::Pid::from_child(&child);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if rx.recv_timeout(timeout).is_err() {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL); // best effort: timeout kill; the child may already have exited
        }
    });
    let output = child.wait_with_output()?;
    let _ = tx.send(()); // best effort: the receiver may already be gone; there is nothing to recover
    Ok(output)
}

/// Send `data` on a Unix stream with file descriptors attached, so the
/// receiver reads both in one message.
///
/// This is the guest→host direction of descriptor passing (the host's
/// `process::recv_bytes_with_fds` mirrors it). Descriptors and frame bytes
/// travel together: when a `HostExecV2` request arrives, the host has the
/// stdio descriptors before it parses the frame. Retries on `EINTR`.
///
/// Callers pass borrowed descriptors (typically collected from their owned
/// handles with `AsFd::as_fd` and held through the call): rustix's
/// `ScmRights` needs `&[BorrowedFd]`, and minting those from a `RawFd`
/// would require an unsafe borrow at every call site.
pub fn send_bytes_with_fds(
    stream: &UnixStream,
    data: &[&[u8]],
    fds: &[BorrowedFd<'_>],
) -> io::Result<()> {
    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};

    let total: usize = data.iter().map(|chunk| chunk.len()).sum();
    // Sized for exactly the descriptors being sent (bound before the
    // loop, and `fds` outlives the calls below, so the temporary-slice
    // borrow ScmRights wants stays valid through every sendmsg).
    let mut space =
        vec![std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(fds.len()))];
    let mut sent = 0usize;
    let mut first = true;
    loop {
        // A SOCK_STREAM sendmsg may write fewer bytes than requested. Send
        // the remaining slices again, but pass the descriptors only once.
        let mut skip = sent;
        let mut iov: Vec<IoSlice<'_>> = Vec::with_capacity(data.len());
        for chunk in data {
            if skip >= chunk.len() {
                skip -= chunk.len();
                continue;
            }
            iov.push(IoSlice::new(&chunk[skip..]));
            skip = 0;
        }
        let mut control = SendAncillaryBuffer::new(&mut space);
        if first && !fds.is_empty() && !control.push(SendAncillaryMessage::ScmRights(fds)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ancillary buffer too small for the descriptors",
            ));
        }
        match sendmsg(stream.as_fd(), &iov, &mut control, SendFlags::empty()) {
            Ok(n) => {
                if n == 0 && sent == 0 {
                    // An empty frame still carries the descriptors.
                    return Ok(());
                }
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "sendmsg made no progress on a non-empty frame",
                    ));
                }
                sent += n;
                first = false;
                if sent >= total {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io::Error::from(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::IoSliceMut;
    use std::mem::MaybeUninit;
    use std::os::fd::AsFd;
    use std::os::fd::OwnedFd;

    #[test]
    fn runtime_dir_prefers_the_env_and_falls_back_per_uid() {
        // Env set: wins over the per-uid fallback.
        assert_eq!(
            xdg_runtime_dir_from(
                |key| (key == "XDG_RUNTIME_DIR").then(|| OsString::from("/run/user/4242")),
                1000,
            ),
            PathBuf::from("/run/user/4242")
        );
        // Env unset: the fallback is keyed to the caller's uid.
        assert_eq!(
            xdg_runtime_dir_from(|_| None, 1000),
            PathBuf::from("/run/user/1000")
        );
        // Env set-but-empty is treated as unset, as before.
        assert_eq!(
            xdg_runtime_dir_from(|_| Some(OsString::new()), 4242),
            PathBuf::from("/run/user/4242")
        );
    }

    /// Data and descriptors travel in one message: the frame payload is
    /// readable on the other end and the descriptor points at the file the
    /// sender chose.
    #[test]
    fn send_bytes_with_fds_delivers_data_and_descriptors_together() {
        let (tx, rx) = UnixStream::pair().unwrap();
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), b"sent-by-test").unwrap();
        let file = std::fs::File::open(tmp.path()).unwrap();

        let frame = b"proton frame bytes";
        send_bytes_with_fds(&tx, &[&frame[..], b""], &[file.as_fd()]).expect("sendmsg with rights");

        let mut buf = [0u8; 64];
        let (n, owned) = {
            let mut iov = [IoSliceMut::new(&mut buf)];
            let mut cmsg_space = [MaybeUninit::<u8>::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut cmsg_buf = rustix::net::RecvAncillaryBuffer::new(&mut cmsg_space);
            let msg = rustix::net::recvmsg(
                rx.as_fd(),
                &mut iov,
                &mut cmsg_buf,
                rustix::net::RecvFlags::CMSG_CLOEXEC,
            )
            .unwrap();
            let n = msg.bytes;
            let mut owned: Vec<OwnedFd> = Vec::new();
            for cmsg in cmsg_buf.drain() {
                if let rustix::net::RecvAncillaryMessage::ScmRights(fds) = cmsg {
                    owned.extend(fds);
                }
            }
            (n, owned)
        };
        assert_eq!(&buf[..n], frame, "frame bytes did not arrive");
        assert_eq!(owned.len(), 1);
        // Reopening through the descriptor proves it is the temp file.
        let target = tmp.path().to_path_buf();
        let mut fd_file = std::fs::File::from(owned.into_iter().next().unwrap());
        let mut contents = String::new();
        std::io::Read::read_to_string(&mut fd_file, &mut contents).unwrap();
        assert_eq!(contents, "sent-by-test");
        drop(target);
    }

    /// Large multi-slice frames may need several sendmsg calls on a stream
    /// socket; every byte must arrive exactly once.
    #[test]
    fn send_bytes_with_fds_handles_partial_writes() {
        use std::io::Read;

        let (tx, mut rx) = UnixStream::pair().unwrap();
        // Drain in parallel: a blocking sendmsg of more than the socket
        // buffer would otherwise wait for a reader that has not started.
        let reader = std::thread::spawn(move || {
            let mut received = Vec::new();
            rx.read_to_end(&mut received).unwrap();
            received
        });
        let a = vec![b'a'; 256 * 1024];
        let b = vec![b'b'; 128 * 1024];
        send_bytes_with_fds(&tx, &[&a, &b], &[]).expect("large frame");
        drop(tx);

        let received = reader.join().unwrap();
        let mut expected = a;
        expected.extend_from_slice(&b);
        assert_eq!(received, expected);
    }
}
