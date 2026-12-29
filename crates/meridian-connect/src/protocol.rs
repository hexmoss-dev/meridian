use meridian_paired::DeviceKind;
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum wire size for any encrypted frame (2 MiB control offer or 256 KiB chunk).
pub const MAX_WIRE_FRAME_BYTES: usize = 2 * 1024 * 1024 + 512;
/// Maximum JSON control payload size, sized to carry up to `MAX_TRANSFER_ENTRIES`.
pub const MAX_CONTROL_JSON_BYTES: usize = 2 * 1024 * 1024;
/// Maximum file or clipboard data chunk payload size.
pub const MAX_DATA_CHUNK_BYTES: usize = 256 * 1024;
/// Maximum length of a transfer ID on the wire.
pub const MAX_TRANSFER_ID_BYTES: usize = 128;

pub const FRAME_HELLO: u8 = 0x01;
pub const FRAME_PING: u8 = 0x02;
pub const FRAME_PONG: u8 = 0x03;
pub const FRAME_TRANSFER_OFFER: u8 = 0x10;
pub const FRAME_TRANSFER_DECISION: u8 = 0x11;
pub const FRAME_FILE_CHUNK: u8 = 0x12;
pub const FRAME_FILE_COMPLETE: u8 = 0x13;
pub const FRAME_TRANSFER_COMPLETE: u8 = 0x14;
pub const FRAME_CLIPBOARD_OFFER: u8 = 0x20;
pub const FRAME_CLIPBOARD_CHUNK: u8 = 0x21;
pub const FRAME_CLIPBOARD_COMPLETE: u8 = 0x22;
pub const FRAME_CLIPBOARD_REJECT: u8 = 0x23;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("unknown frame kind {0:#x}")]
    UnknownFrame(u8),
    #[error("invalid JSON frame: {0}")]
    Json(#[from] serde_json::Error),
    #[error("malformed binary frame: {0}")]
    Malformed(&'static str),
    #[error("frame payload of {actual} bytes exceeds limit {limit}")]
    TooLarge { actual: usize, limit: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHello {
    pub protocol_version: u16,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub listen_port: u16,
    pub clipboard_images: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WireTransferKind {
    Files,
    Folder,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferEntry {
    pub relative_path: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferOffer {
    pub transfer_id: String,
    pub kind: WireTransferKind,
    pub title: String,
    pub total_bytes: u64,
    #[serde(default)]
    pub entries: Vec<OfferEntry>,
    #[serde(default)]
    pub link_url: Option<String>,
    #[serde(default)]
    pub link_text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionKind {
    Accept,
    Decline,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferDecision {
    pub transfer_id: String,
    pub decision: DecisionKind,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChunk {
    pub transfer_id: String,
    pub entry_index: u32,
    pub offset: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileComplete {
    pub transfer_id: String,
    pub entry_index: u32,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferComplete {
    pub transfer_id: String,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardOffer {
    pub origin_id: String,
    pub sha256_hex: String,
    pub mime_type: String,
    pub total_bytes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardChunk {
    pub sha256: [u8; 32],
    pub offset: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardComplete {
    pub origin_id: String,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardReject {
    pub sha256_hex: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Hello(SessionHello),
    Ping(u64),
    Pong(u64),
    TransferOffer(TransferOffer),
    TransferDecision(TransferDecision),
    FileChunk(FileChunk),
    FileComplete(FileComplete),
    TransferComplete(TransferComplete),
    ClipboardOffer(ClipboardOffer),
    ClipboardChunk(ClipboardChunk),
    ClipboardComplete(ClipboardComplete),
    ClipboardReject(ClipboardReject),
}

impl Frame {
    /// Encodes `self` into `(frame_kind, payload_bytes)`.
    ///
    /// # Errors
    /// When a payload exceeds protocol size limits or fails serialization.
    pub fn encode(&self) -> Result<(u8, Vec<u8>), ProtocolError> {
        match self {
            Self::Hello(msg) => encode_json(FRAME_HELLO, msg),
            Self::Ping(nonce) => Ok((FRAME_PING, nonce.to_be_bytes().to_vec())),
            Self::Pong(nonce) => Ok((FRAME_PONG, nonce.to_be_bytes().to_vec())),
            Self::TransferOffer(msg) => encode_json(FRAME_TRANSFER_OFFER, msg),
            Self::TransferDecision(msg) => encode_json(FRAME_TRANSFER_DECISION, msg),
            Self::FileChunk(chunk) => encode_file_chunk(chunk),
            Self::FileComplete(msg) => encode_json(FRAME_FILE_COMPLETE, msg),
            Self::TransferComplete(msg) => encode_json(FRAME_TRANSFER_COMPLETE, msg),
            Self::ClipboardOffer(msg) => encode_json(FRAME_CLIPBOARD_OFFER, msg),
            Self::ClipboardChunk(chunk) => encode_clipboard_chunk(chunk),
            Self::ClipboardComplete(msg) => encode_json(FRAME_CLIPBOARD_COMPLETE, msg),
            Self::ClipboardReject(msg) => encode_json(FRAME_CLIPBOARD_REJECT, msg),
        }
    }

    /// Decodes a validated frame from `(kind, payload)`.
    ///
    /// # Errors
    /// When the kind is unknown or the payload is malformed or oversized.
    pub fn decode(kind: u8, payload: &[u8]) -> Result<Self, ProtocolError> {
        match kind {
            FRAME_HELLO => decode_json(payload).map(Self::Hello),
            FRAME_PING => decode_u64(payload).map(Self::Ping),
            FRAME_PONG => decode_u64(payload).map(Self::Pong),
            FRAME_TRANSFER_OFFER => decode_json(payload).map(Self::TransferOffer),
            FRAME_TRANSFER_DECISION => decode_json(payload).map(Self::TransferDecision),
            FRAME_FILE_CHUNK => decode_file_chunk(payload).map(Self::FileChunk),
            FRAME_FILE_COMPLETE => decode_json(payload).map(Self::FileComplete),
            FRAME_TRANSFER_COMPLETE => decode_json(payload).map(Self::TransferComplete),
            FRAME_CLIPBOARD_OFFER => decode_json(payload).map(Self::ClipboardOffer),
            FRAME_CLIPBOARD_CHUNK => decode_clipboard_chunk(payload).map(Self::ClipboardChunk),
            FRAME_CLIPBOARD_COMPLETE => decode_json(payload).map(Self::ClipboardComplete),
            FRAME_CLIPBOARD_REJECT => decode_json(payload).map(Self::ClipboardReject),
            other => Err(ProtocolError::UnknownFrame(other)),
        }
    }
}

fn encode_json<T: Serialize>(kind: u8, value: &T) -> Result<(u8, Vec<u8>), ProtocolError> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_CONTROL_JSON_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: bytes.len(),
            limit: MAX_CONTROL_JSON_BYTES,
        });
    }
    Ok((kind, bytes))
}

fn decode_json<T: for<'de> Deserialize<'de>>(payload: &[u8]) -> Result<T, ProtocolError> {
    if payload.len() > MAX_CONTROL_JSON_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: payload.len(),
            limit: MAX_CONTROL_JSON_BYTES,
        });
    }
    Ok(serde_json::from_slice(payload)?)
}

fn decode_u64(payload: &[u8]) -> Result<u64, ProtocolError> {
    let bytes: [u8; 8] = payload
        .try_into()
        .map_err(|_| ProtocolError::Malformed("expected 8-byte nonce"))?;
    Ok(u64::from_be_bytes(bytes))
}

fn encode_file_chunk(chunk: &FileChunk) -> Result<(u8, Vec<u8>), ProtocolError> {
    let id_bytes = chunk.transfer_id.as_bytes();
    if id_bytes.is_empty() || id_bytes.len() > MAX_TRANSFER_ID_BYTES {
        return Err(ProtocolError::Malformed("invalid transfer id length"));
    }
    if chunk.data.len() > MAX_DATA_CHUNK_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: chunk.data.len(),
            limit: MAX_DATA_CHUNK_BYTES,
        });
    }
    let mut out = Vec::with_capacity(1 + id_bytes.len() + 4 + 8 + chunk.data.len());
    out.push(id_bytes.len() as u8);
    out.extend_from_slice(id_bytes);
    out.extend_from_slice(&chunk.entry_index.to_be_bytes());
    out.extend_from_slice(&chunk.offset.to_be_bytes());
    out.extend_from_slice(&chunk.data);
    Ok((FRAME_FILE_CHUNK, out))
}

fn decode_file_chunk(payload: &[u8]) -> Result<FileChunk, ProtocolError> {
    let (&id_len, rest) = payload
        .split_first()
        .ok_or(ProtocolError::Malformed("empty file chunk"))?;
    let id_len = usize::from(id_len);
    if id_len == 0 || id_len > MAX_TRANSFER_ID_BYTES || rest.len() < id_len + 12 {
        return Err(ProtocolError::Malformed("truncated file chunk header"));
    }
    let (id_raw, rest) = rest.split_at(id_len);
    let transfer_id = std::str::from_utf8(id_raw)
        .map_err(|_| ProtocolError::Malformed("non-UTF-8 transfer id"))?
        .to_owned();
    let (entry_raw, rest) = rest.split_at(4);
    let (offset_raw, data) = rest.split_at(8);
    if data.len() > MAX_DATA_CHUNK_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: data.len(),
            limit: MAX_DATA_CHUNK_BYTES,
        });
    }
    let entry_index = u32::from_be_bytes([entry_raw[0], entry_raw[1], entry_raw[2], entry_raw[3]]);
    let offset = u64::from_be_bytes([
        offset_raw[0],
        offset_raw[1],
        offset_raw[2],
        offset_raw[3],
        offset_raw[4],
        offset_raw[5],
        offset_raw[6],
        offset_raw[7],
    ]);
    Ok(FileChunk {
        transfer_id,
        entry_index,
        offset,
        data: data.to_vec(),
    })
}

fn encode_clipboard_chunk(chunk: &ClipboardChunk) -> Result<(u8, Vec<u8>), ProtocolError> {
    if chunk.data.len() > MAX_DATA_CHUNK_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: chunk.data.len(),
            limit: MAX_DATA_CHUNK_BYTES,
        });
    }
    let mut out = Vec::with_capacity(32 + 4 + chunk.data.len());
    out.extend_from_slice(&chunk.sha256);
    out.extend_from_slice(&chunk.offset.to_be_bytes());
    out.extend_from_slice(&chunk.data);
    Ok((FRAME_CLIPBOARD_CHUNK, out))
}

fn decode_clipboard_chunk(payload: &[u8]) -> Result<ClipboardChunk, ProtocolError> {
    if payload.len() < 36 {
        return Err(ProtocolError::Malformed("truncated clipboard chunk"));
    }
    let mut sha256 = [0_u8; 32];
    sha256.copy_from_slice(&payload[..32]);
    let offset = u32::from_be_bytes([payload[32], payload[33], payload[34], payload[35]]);
    let data = &payload[36..];
    if data.len() > MAX_DATA_CHUNK_BYTES {
        return Err(ProtocolError::TooLarge {
            actual: data.len(),
            limit: MAX_DATA_CHUNK_BYTES,
        });
    }
    Ok(ClipboardChunk {
        sha256,
        offset,
        data: data.to_vec(),
    })
}

#[cfg(test)]
mod tests;
