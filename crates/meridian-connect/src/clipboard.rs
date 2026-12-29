pub mod wayland;

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use meridian_paired::{ClipboardPolicy, parse_device_id};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

pub const MIME_TEXT_UTF8: &str = "text/plain;charset=utf-8";
pub const MIME_PNG: &str = "image/png";
pub const SECRET_HINT_MIME: &str = "x-kde-passwordManagerHint";

/// Maximum recent `(origin_id, sha256)` entries remembered for loop detection.
const MAX_SEEN_ENTRIES: usize = 64;
/// Maximum recent remote-applied hashes retained to suppress A->B->A echoes.
const MAX_REMOTE_APPLIED: usize = 16;
/// Retention window for echo suppression entries.
const SEEN_TTL: Duration = Duration::from_secs(60);
/// Hard upper bound matching `Connectivity::CLIPBOARD_MAX_MIBS` (64 MiB).
const HARD_MAX_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardConfig {
    pub images_enabled: bool,
    pub max_mib: u32,
}

impl ClipboardConfig {
    pub fn max_bytes(self) -> usize {
        let mib = usize::try_from(self.max_mib.clamp(1, 64)).unwrap_or(16);
        (mib * 1024 * 1024).min(HARD_MAX_CLIPBOARD_BYTES)
    }
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            images_enabled: true,
            max_mib: 16,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardPayload {
    pub origin_id: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub sha256: [u8; 32],
    pub sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundClipboard<'a> {
    pub peer_id: &'a str,
    pub policy: ClipboardPolicy,
    pub origin_id: &'a str,
    pub mime_type: &'a str,
    pub expected_sha256: [u8; 32],
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ClipboardReject {
    #[error("clipboard sync paused while session is locked")]
    Locked,
    #[error("clipboard offer marked secret")]
    Secret,
    #[error("clipboard sync disabled for this device")]
    PolicyDenied,
    #[error("clipboard images are disabled")]
    ImagesDisabled,
    #[error("unsupported clipboard MIME type")]
    UnsupportedMime,
    #[error("clipboard payload is empty")]
    Empty,
    #[error("clipboard payload exceeds configured size limit")]
    TooLarge,
    #[error("clipboard text payload is not valid UTF-8")]
    InvalidUtf8,
    #[error("clipboard checksum mismatch")]
    ChecksumMismatch,
    #[error("invalid clipboard origin device id")]
    InvalidOrigin,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardStatus {
    pub locked: bool,
    pub images_enabled: bool,
    pub max_mib: u32,
    pub last_sync_peer: Option<String>,
    pub last_sync_at: u64,
    pub last_mime: Option<String>,
}

#[derive(Debug)]
struct SeenEntry {
    origin_id: String,
    sha256: [u8; 32],
    recorded_at: Instant,
}

/// Stateful clipboard synchronization filter enforcing secret-hint suppression,
/// A->B->A echo-loop elimination via `(origin_id, sha256)`, size/image caps,
/// per-device policies, and lock-state pausing.
#[derive(Debug)]
pub struct ClipboardEngine {
    local_device_id: String,
    config: ClipboardConfig,
    locked: bool,
    seen: VecDeque<SeenEntry>,
    remote_applied: VecDeque<([u8; 32], Instant)>,
    last_sync_peer: Option<String>,
    last_sync_at: u64,
    last_mime: Option<String>,
}

impl ClipboardEngine {
    pub fn new(local_device_id: String, config: ClipboardConfig) -> Self {
        Self {
            local_device_id,
            config,
            locked: false,
            seen: VecDeque::new(),
            remote_applied: VecDeque::new(),
            last_sync_peer: None,
            last_sync_at: 0,
            last_mime: None,
        }
    }

    pub fn set_config(&mut self, config: ClipboardConfig) {
        self.config = config;
    }

    pub fn config(&self) -> ClipboardConfig {
        self.config
    }

    pub fn set_locked(&mut self, locked: bool) -> bool {
        let changed = self.locked != locked;
        self.locked = locked;
        changed
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn status(&self) -> ClipboardStatus {
        ClipboardStatus {
            locked: self.locked,
            images_enabled: self.config.images_enabled,
            max_mib: self.config.max_mib,
            last_sync_peer: self.last_sync_peer.clone(),
            last_sync_at: self.last_sync_at,
            last_mime: self.last_mime.clone(),
        }
    }

    /// Evaluates a local clipboard change for outbound sync. Returns `Ok(None)`
    /// when the payload matches a recently applied remote update (preventing
    /// A->B->A echo loops) while still allowing intentional local re-copies.
    ///
    /// # Errors
    /// When locked, secret-marked, unsupported, empty, invalid UTF-8, or oversized.
    pub fn prepare_outbound(
        &mut self,
        offered_mimes: &[String],
        secret_hint_value: Option<&[u8]>,
        mime_type: &str,
        bytes: Vec<u8>,
        now: Instant,
    ) -> Result<Option<ClipboardPayload>, ClipboardReject> {
        if self.locked {
            return Err(ClipboardReject::Locked);
        }
        if is_secret_offer(offered_mimes, secret_hint_value) {
            return Err(ClipboardReject::Secret);
        }
        let normalized_mime = normalize_mime(mime_type, self.config.images_enabled)?;
        validate_payload(normalized_mime, &bytes, self.config.max_bytes())?;

        self.prune(now);
        let sha256 = sha256_bytes(&bytes);
        if self.consume_remote_applied(&sha256) {
            return Ok(None);
        }
        Ok(Some(ClipboardPayload {
            origin_id: self.local_device_id.clone(),
            mime_type: normalized_mime.to_owned(),
            bytes,
            sha256,
            sha256_hex: hex::encode(sha256),
        }))
    }

    /// Checks whether an incoming remote clipboard offer header should be
    /// accepted before receiving payload chunks.
    ///
    /// # Errors
    /// When locked, disallowed by policy, invalid origin, oversized, or unsupported.
    pub fn check_incoming_offer(
        &mut self,
        policy: ClipboardPolicy,
        origin_id: &str,
        mime_type: &str,
        sha256: &[u8; 32],
        total_bytes: usize,
        now: Instant,
    ) -> Result<bool, ClipboardReject> {
        if self.locked {
            return Err(ClipboardReject::Locked);
        }
        if !policy.can_receive() {
            return Err(ClipboardReject::PolicyDenied);
        }
        if parse_device_id(origin_id).is_none() {
            return Err(ClipboardReject::InvalidOrigin);
        }
        normalize_mime(mime_type, self.config.images_enabled)?;
        if total_bytes == 0 {
            return Err(ClipboardReject::Empty);
        }
        if total_bytes > self.config.max_bytes() {
            return Err(ClipboardReject::TooLarge);
        }
        self.prune(now);
        Ok(!(origin_id == self.local_device_id || self.has_seen(origin_id, sha256)))
    }

    /// Finalizes a received remote clipboard payload, verifying its SHA-256
    /// digest in constant time and recording echo suppression state.
    ///
    /// # Errors
    /// When locked, disallowed, invalid origin, corrupt, oversized, or invalid UTF-8.
    pub fn accept_inbound(
        &mut self,
        incoming: InboundClipboard<'_>,
        now: Instant,
        now_unix_secs: u64,
    ) -> Result<Option<ClipboardPayload>, ClipboardReject> {
        if self.locked {
            return Err(ClipboardReject::Locked);
        }
        if !incoming.policy.can_receive() {
            return Err(ClipboardReject::PolicyDenied);
        }
        if parse_device_id(incoming.origin_id).is_none() {
            return Err(ClipboardReject::InvalidOrigin);
        }
        let normalized_mime = normalize_mime(incoming.mime_type, self.config.images_enabled)?;
        validate_payload(normalized_mime, &incoming.bytes, self.config.max_bytes())?;
        let actual = sha256_bytes(&incoming.bytes);
        if !bool::from(actual.ct_eq(&incoming.expected_sha256)) {
            return Err(ClipboardReject::ChecksumMismatch);
        }
        self.prune(now);
        if incoming.origin_id == self.local_device_id || self.has_seen(incoming.origin_id, &actual)
        {
            return Ok(None);
        }
        self.record_seen(incoming.origin_id.to_owned(), actual, now);
        self.record_remote_applied(actual, now);
        self.last_sync_peer = Some(incoming.peer_id.to_owned());
        self.last_sync_at = now_unix_secs;
        self.last_mime = Some(normalized_mime.to_owned());
        Ok(Some(ClipboardPayload {
            origin_id: incoming.origin_id.to_owned(),
            mime_type: normalized_mime.to_owned(),
            bytes: incoming.bytes,
            sha256: actual,
            sha256_hex: hex::encode(actual),
        }))
    }

    pub fn record_outbound_sync(&mut self, peer_id: &str, mime_type: &str, now_unix_secs: u64) {
        self.last_sync_peer = Some(peer_id.to_owned());
        self.last_sync_at = now_unix_secs;
        self.last_mime = Some(mime_type.to_owned());
    }

    fn has_seen(&self, origin_id: &str, sha256: &[u8; 32]) -> bool {
        self.seen
            .iter()
            .any(|entry| entry.origin_id == origin_id && bool::from(entry.sha256.ct_eq(sha256)))
    }

    fn record_seen(&mut self, origin_id: String, sha256: [u8; 32], now: Instant) {
        if self.seen.len() >= MAX_SEEN_ENTRIES {
            self.seen.pop_front();
        }
        self.seen.push_back(SeenEntry {
            origin_id,
            sha256,
            recorded_at: now,
        });
    }

    fn record_remote_applied(&mut self, sha256: [u8; 32], now: Instant) {
        if self.remote_applied.len() >= MAX_REMOTE_APPLIED {
            self.remote_applied.pop_front();
        }
        self.remote_applied.push_back((sha256, now));
    }

    fn consume_remote_applied(&mut self, sha256: &[u8; 32]) -> bool {
        if let Some(pos) = self
            .remote_applied
            .iter()
            .position(|(hash, _)| bool::from(hash.ct_eq(sha256)))
        {
            self.remote_applied.remove(pos);
            true
        } else {
            false
        }
    }

    fn prune(&mut self, now: Instant) {
        while let Some(front) = self.seen.front() {
            if now.saturating_duration_since(front.recorded_at) >= SEEN_TTL {
                self.seen.pop_front();
            } else {
                break;
            }
        }
        while let Some((_, at)) = self.remote_applied.front() {
            if now.saturating_duration_since(*at) >= SEEN_TTL {
                self.remote_applied.pop_front();
            } else {
                break;
            }
        }
    }
}

/// Reports whether any offered MIME explicitly marks the selection secret
/// inline (`x-kde-passwordManagerHint=secret`, tolerating whitespace/params)
/// without needing to read a hint pipe.
pub(crate) fn has_inline_secret_mime(offered_mimes: &[String]) -> bool {
    offered_mimes.iter().any(|raw| {
        let base = raw.split(';').next().unwrap_or(raw).trim();
        base.split_once('=').is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case(SECRET_HINT_MIME)
                && !value.trim().eq_ignore_ascii_case("none")
                && !value.trim().eq_ignore_ascii_case("public")
        })
    })
}

/// Reports whether any offered clipboard MIME carries a password-manager
/// secret marker (`x-kde-passwordManagerHint=secret` or equivalent).
pub fn is_secret_offer(offered_mimes: &[String], hint_value: Option<&[u8]>) -> bool {
    if has_inline_secret_mime(offered_mimes) {
        return true;
    }
    for raw in offered_mimes {
        let base = raw.split(';').next().unwrap_or(raw).trim();
        if base.eq_ignore_ascii_case(SECRET_HINT_MIME) {
            let is_secret = match hint_value {
                Some(raw_hint) => {
                    let trimmed = raw_hint.trim_ascii();
                    !trimmed.eq_ignore_ascii_case(b"none")
                        && !trimmed.eq_ignore_ascii_case(b"public")
                }
                // Fail closed when the hint MIME is advertised without a safe value.
                None => true,
            };
            if is_secret {
                return true;
            }
        }
    }
    false
}

/// Normalizes a clipboard MIME type to `text/plain;charset=utf-8` or `image/png`.
///
/// # Errors
/// When the MIME type is unsupported or images are disabled.
pub fn normalize_mime(
    mime_type: &str,
    images_enabled: bool,
) -> Result<&'static str, ClipboardReject> {
    match mime_type.trim() {
        MIME_TEXT_UTF8 | "text/plain" | "UTF8_STRING" | "STRING" => Ok(MIME_TEXT_UTF8),
        MIME_PNG => {
            if images_enabled {
                Ok(MIME_PNG)
            } else {
                Err(ClipboardReject::ImagesDisabled)
            }
        }
        _ => Err(ClipboardReject::UnsupportedMime),
    }
}

fn validate_payload(
    normalized_mime: &str,
    bytes: &[u8],
    max_bytes: usize,
) -> Result<(), ClipboardReject> {
    if bytes.is_empty() {
        return Err(ClipboardReject::Empty);
    }
    if bytes.len() > max_bytes {
        return Err(ClipboardReject::TooLarge);
    }
    if normalized_mime == MIME_TEXT_UTF8 && std::str::from_utf8(bytes).is_err() {
        return Err(ClipboardReject::InvalidUtf8);
    }
    Ok(())
}

pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests;
