use std::io;

#[derive(Debug, thiserror::Error)]
pub enum GuestError {
    #[error("PODBOX_CONTAINER environment variable not set")]
    ContainerNameMissing,

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("protocol error: {0}")]
    ProtocolError(#[from] serde_json::Error),

    #[error("handshake failed: {0}")]
    HandshakeFailed(String),

    #[error("host rejected the handshake (likely a protocol version mismatch): {0}")]
    VersionMismatch(String),

    #[error("host did not accept capability '{0}' (is it enabled in the podbox config?)")]
    CapabilityRefused(String),

    #[error("PATH refresh failed: {0}")]
    RefreshPath(String),
}
