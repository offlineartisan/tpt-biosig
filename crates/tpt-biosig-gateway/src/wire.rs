//! Wire framing for Wi-Fi / MQTT-style ingestion.
//!
//! Postcard payloads are self-delimiting only when the reader knows where a
//! message ends, which is true for BLE GATT notifications and UDP datagrams but
//! not for a TCP byte stream. The gateway therefore accepts a tiny header:
//!
//! ```text
//! byte 0..2  magic "TB"
//! byte 2     protocol version (1)
//! byte 3     device id length (0..=64)
//! byte 4..6  payload length, u16 little endian (0..=512)
//! byte 6..   device id (UTF-8), then the postcard-encoded BiometricPacket
//! ```
//!
//! UDP additionally accepts *bare* postcard bytes (no header) for simple
//! senders; the device identity then comes from the listener default.

use std::fmt;
use std::io::{self, Read};

use tpt_biosig_core::raw::BiometricPacket;
use tpt_biosig_link::MAX_PACKET_BYTES;

/// Frame magic (`"TB"`, tpt-biosig).
pub const FRAME_MAGIC: [u8; 2] = [b'T', b'B'];
/// Framing protocol version understood by this build.
pub const PROTOCOL_VERSION: u8 = 1;
/// Fixed header size in bytes.
pub const HEADER_LEN: usize = 6;
/// Maximum accepted device-id length in bytes.
pub const MAX_DEVICE_ID_LEN: usize = 64;
/// Maximum size of a complete frame.
pub const MAX_FRAME_BYTES: usize = HEADER_LEN + MAX_DEVICE_ID_LEN + MAX_PACKET_BYTES;

/// Framing / decoding errors.
#[derive(Debug)]
#[non_exhaustive]
pub enum WireError {
    /// The header did not start with [`FRAME_MAGIC`].
    BadMagic,
    /// The frame announced an unsupported protocol version.
    UnsupportedVersion(u8),
    /// The device id exceeds [`MAX_DEVICE_ID_LEN`].
    DeviceIdTooLong(usize),
    /// The payload exceeds [`MAX_PACKET_BYTES`].
    PayloadTooLarge(usize),
    /// More bytes are needed to complete the frame.
    Truncated {
        /// Total frame length required so far.
        needed: usize,
        /// Bytes currently available.
        got: usize,
    },
    /// The device id was not valid UTF-8.
    Utf8,
    /// The postcard payload could not be decoded.
    Codec(postcard::Error),
    /// Underlying I/O failure.
    Io(io::Error),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::BadMagic => write!(f, "bad frame magic"),
            WireError::UnsupportedVersion(v) => write!(f, "unsupported protocol version {v}"),
            WireError::DeviceIdTooLong(n) => write!(f, "device id too long ({n} bytes)"),
            WireError::PayloadTooLarge(n) => write!(f, "payload too large ({n} bytes)"),
            WireError::Truncated { needed, got } => {
                write!(f, "truncated frame: need {needed} bytes, have {got}")
            }
            WireError::Utf8 => write!(f, "device id is not valid UTF-8"),
            WireError::Codec(e) => write!(f, "postcard decode failed: {e}"),
            WireError::Io(e) => write!(f, "i/o error: {e}"),
        }
    }
}

impl std::error::Error for WireError {}

impl From<io::Error> for WireError {
    fn from(e: io::Error) -> Self {
        WireError::Io(e)
    }
}

impl From<postcard::Error> for WireError {
    fn from(e: postcard::Error) -> Self {
        WireError::Codec(e)
    }
}

/// A decoded frame: a packet plus the device that sent it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Sending device identifier.
    pub device_id: String,
    /// Decoded packet.
    pub packet: BiometricPacket,
}

impl Frame {
    /// Create a frame.
    pub fn new(device_id: impl Into<String>, packet: BiometricPacket) -> Self {
        Self {
            device_id: device_id.into(),
            packet,
        }
    }
}

/// Encode `packet` from `device_id` into a self-delimiting frame.
pub fn encode_frame(device_id: &str, packet: &BiometricPacket) -> Result<Vec<u8>, WireError> {
    if device_id.len() > MAX_DEVICE_ID_LEN {
        return Err(WireError::DeviceIdTooLong(device_id.len()));
    }
    let mut scratch = [0u8; MAX_PACKET_BYTES];
    let n = tpt_biosig_link::encode(packet, &mut scratch)?;

    let mut out = Vec::with_capacity(HEADER_LEN + device_id.len() + n);
    out.extend_from_slice(&FRAME_MAGIC);
    out.push(PROTOCOL_VERSION);
    out.push(device_id.len() as u8);
    out.extend_from_slice(&(n as u16).to_le_bytes());
    out.extend_from_slice(device_id.as_bytes());
    out.extend_from_slice(&scratch[..n]);
    Ok(out)
}

/// Decode the first frame in `bytes`.
///
/// Returns the frame and the number of bytes consumed, so a stream reader can
/// drain its buffer. [`WireError::Truncated`] means "call again with more
/// bytes".
pub fn decode_frame(bytes: &[u8]) -> Result<(Frame, usize), WireError> {
    if bytes.len() < HEADER_LEN {
        return Err(WireError::Truncated {
            needed: HEADER_LEN,
            got: bytes.len(),
        });
    }
    if bytes[0..2] != FRAME_MAGIC {
        return Err(WireError::BadMagic);
    }
    if bytes[2] != PROTOCOL_VERSION {
        return Err(WireError::UnsupportedVersion(bytes[2]));
    }
    let id_len = bytes[3] as usize;
    if id_len > MAX_DEVICE_ID_LEN {
        return Err(WireError::DeviceIdTooLong(id_len));
    }
    let payload_len = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if payload_len > MAX_PACKET_BYTES {
        return Err(WireError::PayloadTooLarge(payload_len));
    }
    let total = HEADER_LEN + id_len + payload_len;
    if bytes.len() < total {
        return Err(WireError::Truncated {
            needed: total,
            got: bytes.len(),
        });
    }
    let device_id = std::str::from_utf8(&bytes[HEADER_LEN..HEADER_LEN + id_len])
        .map_err(|_| WireError::Utf8)?
        .to_string();
    let packet = tpt_biosig_link::decode(&bytes[HEADER_LEN + id_len..total])?;
    Ok((Frame { device_id, packet }, total))
}

/// Decode one datagram: a framed message, or bare postcard bytes attributed to
/// `default_device`.
pub fn decode_datagram(bytes: &[u8], default_device: &str) -> Result<Frame, WireError> {
    match decode_frame(bytes) {
        Ok((frame, _)) => Ok(frame),
        Err(WireError::BadMagic) | Err(WireError::Truncated { .. }) => {
            let packet = tpt_biosig_link::decode(bytes)?;
            Ok(Frame::new(default_device, packet))
        }
        Err(e) => Err(e),
    }
}

/// Read exactly one frame from a blocking reader.
///
/// Returns `Ok(None)` on a clean end of stream.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Frame>, WireError> {
    let mut header = [0u8; HEADER_LEN];
    let read = read_at_most(reader, &mut header)?;
    if read == 0 {
        return Ok(None);
    }
    if read < HEADER_LEN {
        return Err(WireError::Truncated {
            needed: HEADER_LEN,
            got: read,
        });
    }
    let id_len = header[3] as usize;
    let payload_len = u16::from_le_bytes([header[4], header[5]]) as usize;
    if id_len > MAX_DEVICE_ID_LEN {
        return Err(WireError::DeviceIdTooLong(id_len));
    }
    if payload_len > MAX_PACKET_BYTES {
        return Err(WireError::PayloadTooLarge(payload_len));
    }
    let mut buf = Vec::with_capacity(HEADER_LEN + id_len + payload_len);
    buf.extend_from_slice(&header);
    buf.resize(HEADER_LEN + id_len + payload_len, 0);
    reader.read_exact(&mut buf[HEADER_LEN..])?;
    decode_frame(&buf).map(|(frame, _)| Some(frame))
}

fn read_at_most<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    fn sample() -> BiometricPacket {
        BiometricPacket::Ppg(PpgRawSample::new(7, 8, 9))
    }

    #[test]
    fn frame_roundtrip() {
        let bytes = encode_frame("wrist-01", &sample()).unwrap();
        let (frame, used) = decode_frame(&bytes).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(frame.device_id, "wrist-01");
        assert_eq!(frame.packet, sample());
    }

    #[test]
    fn detects_truncation_then_completes() {
        let bytes = encode_frame("d", &sample()).unwrap();
        assert!(matches!(
            decode_frame(&bytes[..3]),
            Err(WireError::Truncated { .. })
        ));
        assert!(decode_frame(&bytes).is_ok());
    }

    #[test]
    fn two_frames_in_one_buffer() {
        let mut buf = encode_frame("a", &sample()).unwrap();
        buf.extend(encode_frame("b", &sample()).unwrap());
        let (first, used) = decode_frame(&buf).unwrap();
        assert_eq!(first.device_id, "a");
        let (second, used2) = decode_frame(&buf[used..]).unwrap();
        assert_eq!(second.device_id, "b");
        assert_eq!(used + used2, buf.len());
    }

    #[test]
    fn bare_postcard_datagram() {
        let mut scratch = [0u8; MAX_PACKET_BYTES];
        let n = tpt_biosig_link::encode(&sample(), &mut scratch).unwrap();
        let frame = decode_datagram(&scratch[..n], "fallback").unwrap();
        assert_eq!(frame.device_id, "fallback");
        assert_eq!(frame.packet, sample());
    }

    #[test]
    fn read_frame_from_stream() {
        let mut buf = encode_frame("stream-1", &sample()).unwrap();
        buf.extend(encode_frame("stream-2", &sample()).unwrap());
        let mut cursor = std::io::Cursor::new(buf);
        assert_eq!(
            read_frame(&mut cursor).unwrap().unwrap().device_id,
            "stream-1"
        );
        assert_eq!(
            read_frame(&mut cursor).unwrap().unwrap().device_id,
            "stream-2"
        );
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn rejects_long_device_id() {
        let long = "x".repeat(MAX_DEVICE_ID_LEN + 1);
        assert!(matches!(
            encode_frame(&long, &sample()),
            Err(WireError::DeviceIdTooLong(_))
        ));
    }
}
