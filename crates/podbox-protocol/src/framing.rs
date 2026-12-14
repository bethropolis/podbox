use std::io::{self, Read, Write};

use serde::Serialize;

/// Write a length-prefixed JSON frame.
pub fn write_frame<W: Write>(w: &mut W, msg: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_vec(msg)?;
    if json.len() > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "frame too large: {} bytes (max {MAX_FRAME_SIZE})",
                json.len()
            ),
        ));
    }
    let len = u32::try_from(json.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame payload exceeds 4 GiB"))?
        .to_be_bytes();
    w.write_all(&len)?;
    w.write_all(&json)?;
    w.flush()?;
    Ok(())
}

/// Maximum frame size: 16 MiB.
const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

/// Read a length-prefixed JSON frame.
pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {len} bytes (max {MAX_FRAME_SIZE})"),
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// Incremental frame reader that survives read timeouts.
///
/// [`read_frame`] uses `read_exact`, which discards bytes it already read when
/// a timeout fires mid-frame. The stream is then misaligned: the next read
/// parses payload bytes as a length prefix. `FrameReader` keeps the partial
/// frame, so a timeout returns `WouldBlock`/`TimedOut` with nothing lost and
/// the caller can retry, or give up once [`FrameReader::stalled_for`] is long.
#[derive(Debug)]
pub struct FrameReader {
    prefix: [u8; 4],
    prefix_filled: usize,
    body: Vec<u8>,
    body_filled: usize,
    body_len: Option<usize>,
    /// When the first byte of the frame in progress arrived.
    started: Option<std::time::Instant>,
    /// Largest frame payload this reader accepts. Enforced from the
    /// length prefix before any body buffer is allocated, so a peer
    /// claiming a huge frame is refused without the allocation. The
    /// default is [`MAX_FRAME_SIZE`], preserving the historical cap for
    /// guest-side readers; the host socket narrows it before `Hello`
    /// (see `socket_host::conn`) and raises it after negotiation.
    max_len: usize,
}

impl Default for FrameReader {
    fn default() -> Self {
        Self {
            prefix: [0u8; 4],
            prefix_filled: 0,
            body: Vec::new(),
            body_filled: 0,
            body_len: None,
            started: None,
            max_len: MAX_FRAME_SIZE,
        }
    }
}

/// What a [`FrameReader::read`] call produced.
#[derive(Debug, PartialEq, Eq)]
pub enum FrameRead {
    /// A complete frame payload.
    Frame(Vec<u8>),
    /// The peer closed the stream at a frame boundary.
    Eof,
}

impl FrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// A reader refusing frames larger than `max_len` bytes. See
    /// [`FrameReader::set_max_len`] for when the limit takes effect.
    pub fn with_max_len(max_len: usize) -> Self {
        Self {
            max_len,
            ..Self::default()
        }
    }

    /// Change the largest accepted frame payload. Applies from the next
    /// frame: a frame already in progress keeps the limit its length
    /// prefix was checked against, since its body is already allocated.
    /// The limit survives frame boundaries (it is not reset with the
    /// per-frame state).
    pub fn set_max_len(&mut self, max_len: usize) {
        self.max_len = max_len;
    }

    /// The largest frame payload this reader currently accepts.
    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// True when part of a frame has been read and the rest is still due.
    pub fn in_progress(&self) -> bool {
        self.started.is_some()
    }

    /// Time since the first byte of the frame in progress, if one is in progress.
    pub fn stalled_for(&self) -> Option<std::time::Duration> {
        self.started.map(|t| t.elapsed())
    }

    /// Read until one frame is complete. A timeout returns `Err` and keeps the
    /// partial frame, so a later call resumes exactly where this one stopped.
    pub fn read<R: Read>(&mut self, r: &mut R) -> io::Result<FrameRead> {
        while self.prefix_filled < 4 {
            let n = r.read(&mut self.prefix[self.prefix_filled..])?;
            if n == 0 {
                return if self.prefix_filled == 0 {
                    Ok(FrameRead::Eof)
                } else {
                    Err(io::Error::from(io::ErrorKind::UnexpectedEof))
                };
            }
            self.started.get_or_insert_with(std::time::Instant::now);
            self.prefix_filled += n;
        }
        let len = match self.body_len {
            Some(len) => len,
            None => {
                let len = u32::from_be_bytes(self.prefix) as usize;
                // Refuse from the length prefix, before allocating the
                // body: the length is peer-supplied, so allocating first
                // would let any unauthenticated peer force a huge
                // allocation with four bytes.
                if len > self.max_len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("frame too large: {len} bytes (max {})", self.max_len),
                    ));
                }
                self.body = vec![0u8; len];
                self.body_len = Some(len);
                len
            }
        };
        while self.body_filled < len {
            let n = r.read(&mut self.body[self.body_filled..])?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            self.body_filled += n;
        }
        let frame = std::mem::take(&mut self.body);
        // Reset the per-frame state but keep this reader's configured
        // limit: a narrow pre-Hello cap (or a raised post-Hello one)
        // must not silently revert to the default after one frame.
        let max_len = self.max_len;
        *self = Self::default();
        self.max_len = max_len;
        Ok(FrameRead::Frame(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameRead, FrameReader, MAX_FRAME_SIZE};

    /// Wire bytes for one frame with `payload` as its body (the reader
    /// does not parse JSON, so raw bytes exercise the length handling).
    fn wire(payload: &[u8]) -> Vec<u8> {
        let len = u32::try_from(payload.len()).expect("test payload fits a u32 prefix");
        let mut bytes = len.to_be_bytes().to_vec();
        bytes.extend_from_slice(payload);
        bytes
    }

    /// Only a length prefix claiming `len` bytes, with no body behind
    /// it: this reader can only answer `InvalidData` (refused at the
    /// prefix) — allocating the body first would need the bytes (or
    /// allocate `len` bytes to fail on EOF against).
    fn wire_prefix_only(len: u32) -> Vec<u8> {
        len.to_be_bytes().to_vec()
    }

    #[test]
    fn frame_over_limit_is_refused_from_the_prefix_without_allocating() {
        let mut reader = FrameReader::with_max_len(1024);
        // The prefix claims the largest frame the u32 field can name;
        // no body follows, so anything but a prefix refusal fails here.
        let input = wire_prefix_only(u32::MAX);
        let err = reader.read(&mut &input[..]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(
            err.to_string().contains(&u32::MAX.to_string()),
            "error should name the claimed length, got {err}"
        );
    }

    #[test]
    fn frame_at_limit_is_accepted_and_over_limit_is_not() {
        let payload = vec![b'x'; 8];
        let mut reader = FrameReader::with_max_len(8);
        let input = wire(&payload);
        assert_eq!(
            reader.read(&mut &input[..]).unwrap(),
            FrameRead::Frame(payload.clone())
        );

        let mut over = FrameReader::with_max_len(8);
        let input = wire(&[b'x'; 9]);
        let err = over.read(&mut &input[..]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    /// The host's pre-Hello shape: a small cap that accepts a `Hello`
    /// but refuses anything bigger claimed before negotiation.
    #[test]
    fn small_cap_is_enforced_until_raised() {
        const PRE_HELLO: usize = 4 * 1024;
        let mut reader = FrameReader::with_max_len(PRE_HELLO);

        let input = wire(&vec![b'h'; PRE_HELLO]);
        assert!(matches!(
            reader.read(&mut &input[..]).unwrap(),
            FrameRead::Frame(body) if body.len() == PRE_HELLO
        ));

        let input = wire(&vec![b'h'; PRE_HELLO + 1]);
        let err = reader.read(&mut &input[..]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

        // Raising the cap between frames (the post-Hello shape: the
        // refused reader above is discarded with its connection, this
        // one negotiated successfully) admits the larger frame…
        let mut reader = FrameReader::with_max_len(PRE_HELLO);
        let input = wire(&vec![b'h'; PRE_HELLO]);
        assert!(matches!(
            reader.read(&mut &input[..]).unwrap(),
            FrameRead::Frame(body) if body.len() == PRE_HELLO
        ));
        reader.set_max_len(PRE_HELLO + 1);
        assert_eq!(reader.max_len(), PRE_HELLO + 1);
        let input = wire(&vec![b'h'; PRE_HELLO + 1]);
        assert!(matches!(
            reader.read(&mut &input[..]).unwrap(),
            FrameRead::Frame(body) if body.len() == PRE_HELLO + 1
        ));
        // …and the raised cap survives the frame boundary (the reset in
        // `read` must not revert it to the default).
        assert_eq!(reader.max_len(), PRE_HELLO + 1);
    }

    #[test]
    fn default_reader_keeps_the_historical_cap() {
        // Guest-side readers construct `FrameReader::new()` and rely on
        // the pre-existing 16 MiB bound for clipboard/host-exec frames.
        assert_eq!(FrameReader::new().max_len(), MAX_FRAME_SIZE);
        assert_eq!(FrameReader::default().max_len(), MAX_FRAME_SIZE);
    }
}
