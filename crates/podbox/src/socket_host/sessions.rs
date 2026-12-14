//! Host-peer classification for the accept loop.
//!
//! Session registration is gone: the host no longer tracks terminal
//! sessions via pidfds (the `RegisterSession` message is still parsed
//! and ignored for wire compatibility with older CLIs — see `conn`).
//! What remains is the check the accept loop uses to tell host-side
//! peers (which may use the reserved overflow slots) from guest peers.

use std::os::unix::net::UnixStream;

use nix::sys::socket::{getsockopt, sockopt};

/// Whether the peer of `stream` lives in the host user namespace.
///
/// Compares `SO_PEERCRED`'s pid against `/proc/self/ns/user`. The host CLI
/// runs in the host userns; anything inside the container runs in the
/// container's private userns (rootless podman), so the inode differs.
///
/// Note the TOCTOU caveat: the pid is read from the socket, then
/// `/proc/<pid>/ns/user` is read in a separate step, so a recycled pid
/// could point at the wrong process. A pidfd-based check would close this.
pub(crate) fn peer_is_in_host_userns(stream: &UnixStream) -> bool {
    let creds = match getsockopt(stream, sockopt::PeerCredentials) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let self_ns = std::fs::read_link("/proc/self/ns/user").ok();
    let peer_ns = std::fs::read_link(format!("/proc/{}/ns/user", creds.pid())).ok();
    match (self_ns, peer_ns) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
