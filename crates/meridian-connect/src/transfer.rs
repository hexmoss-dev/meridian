mod fs_ops;

use std::{
    collections::{HashMap, VecDeque},
    io,
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use meridian_files::user::Folder;
use serde::{Deserialize, Serialize};

pub use self::fs_ops::{
    IncomingFileWriter, collect_send_plan, create_pinned_dirs, ensure_subdir_fd, open_receive_root,
    plan_receive_destinations, unique_destination_path, unique_name_in_dir,
};
use crate::protocol::{OfferEntry, WireTransferKind};

/// Maximum number of files or directories accepted in one transfer batch,
/// aligned with `MAX_CONTROL_JSON_BYTES` so every offer serializes in one frame.
pub const MAX_TRANSFER_ENTRIES: usize = 2_000;
/// Maximum aggregate byte size of a single transfer (64 GiB).
pub const MAX_TRANSFER_BYTES: u64 = 64 * 1024 * 1024 * 1024;
/// Maximum byte length of one relative transfer path.
pub const MAX_REL_PATH_BYTES: usize = 1024;
/// Maximum length of a single path component.
pub const MAX_COMPONENT_BYTES: usize = 255;
/// Maximum directory nesting depth for recursive folder transfers.
pub const MAX_PATH_DEPTH: usize = 32;
/// Maximum byte length of a shared URL or text snippet.
pub const MAX_LINK_BYTES: usize = 16 * 1024;
/// Maximum byte length of a transfer identifier.
pub const MAX_TRANSFER_ID_BYTES: usize = 128;
/// Maximum byte length of a sanitized peer-provided label or reason string.
pub const MAX_LABEL_BYTES: usize = 256;
/// Maximum `(2)`..`(N)` collision suffixes attempted for one filename.
pub const MAX_COLLISION_ATTEMPTS: u32 = 1000;
/// Maximum recent and active transfers kept in memory.
pub const MAX_TRACKED_TRANSFERS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid transfer path: {0}")]
    InvalidPath(String),
    #[error("unsafe symlink blocked: {0}")]
    UnsafeSymlink(String),
    #[error("transfer limit exceeded: {0}")]
    LimitExceeded(&'static str),
    #[error("file integrity mismatch on {0}")]
    ChecksumMismatch(String),
    #[error("file size mismatch on {path}: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("invalid link payload: {0}")]
    InvalidLink(&'static str),
    #[error("could not find an unused destination name for {0}")]
    CollisionExhausted(String),
    #[error("transfer protocol violation: {0}")]
    Protocol(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferDirection {
    Incoming,
    Outgoing,
}

impl TransferDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Incoming => "incoming",
            Self::Outgoing => "outgoing",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferKind {
    Files,
    Folder,
    Link,
}

impl TransferKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Folder => "folder",
            Self::Link => "link",
        }
    }

    pub fn from_wire(wire: WireTransferKind) -> Self {
        match wire {
            WireTransferKind::Files => Self::Files,
            WireTransferKind::Folder => Self::Folder,
            WireTransferKind::Link => Self::Link,
        }
    }

    pub fn to_wire(self) -> WireTransferKind {
        match self {
            Self::Files => WireTransferKind::Files,
            Self::Folder => WireTransferKind::Folder,
            Self::Link => WireTransferKind::Link,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferState {
    PendingApproval,
    Running,
    Done,
    Declined,
    Canceled,
    Failed,
}

impl TransferState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PendingApproval => "pending-approval",
            Self::Running => "running",
            Self::Done => "done",
            Self::Declined => "declined",
            Self::Canceled => "canceled",
            Self::Failed => "failed",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::PendingApproval | Self::Running)
    }

    pub fn is_finished(self) -> bool {
        !self.is_active()
    }
}

/// Snapshot of a single transfer tracked for Settings, Connectivity Shelf, and
/// the Dock Transfers bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferRecord {
    pub id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub direction: TransferDirection,
    pub kind: TransferKind,
    pub title: String,
    pub state: TransferState,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u32,
    pub files_total: u32,
    pub speed_bps: u64,
    pub eta_secs: Option<u64>,
    pub saved_paths: Vec<PathBuf>,
    pub link_url: Option<String>,
    pub link_text: Option<String>,
    pub error: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Planned source entry collected from disk before sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendEntry {
    pub source_path: PathBuf,
    pub relative_path: String,
    pub size: u64,
    pub is_dir: bool,
}

/// Validated outgoing file/folder transfer plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendPlan {
    pub kind: TransferKind,
    pub title: String,
    pub total_bytes: u64,
    pub files_total: u32,
    pub entries: Vec<SendEntry>,
}

/// FD-pinned receive plan holding the verified receive root descriptor and
/// deduplicated remapped relative paths beneath it.
pub struct PlannedReceive {
    pub root_fd: OwnedFd,
    pub receive_dir: PathBuf,
    pub entries: Vec<(PathBuf, OfferEntry)>,
}

/// Validated and sanitized link or text snippet transfer payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedLink {
    pub url: Option<String>,
    pub text: Option<String>,
    pub title: String,
}

/// Resolves the receive directory: explicit absolute config override if set,
/// otherwise `<XDG_DOWNLOAD_DIR>/Meridian` via `meridian_files` / `meridian_dirs`.
pub fn resolve_receive_dir(configured: &str) -> PathBuf {
    let trimmed = configured.trim();
    if !trimmed.is_empty() && !trimmed.as_bytes().contains(&0) {
        let candidate = PathBuf::from(trimmed);
        if candidate.is_absolute() {
            return candidate;
        }
    }
    let downloads = meridian_files::user::folder(Folder::Downloads)
        .unwrap_or_else(|| meridian_dirs::home().join("Downloads"));
    downloads.join("Meridian")
}

/// Validates a peer-supplied or caller-supplied transfer identifier.
pub fn is_valid_transfer_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_TRANSFER_ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Strips control characters and truncates untrusted text labels on a UTF-8
/// character boundary to at most `max_bytes`.
pub fn sanitize_label(raw: &str, max_bytes: usize) -> String {
    let mut cleaned = String::new();
    for ch in raw.chars() {
        let mapped = if ch == '\n' || ch == '\r' || ch == '\t' {
            ' '
        } else if ch.is_control() {
            continue;
        } else {
            ch
        };
        if cleaned.len() + mapped.len_utf8() > max_bytes {
            break;
        }
        cleaned.push(mapped);
    }
    cleaned.trim().to_owned()
}

/// Validates and sanitizes an untrusted relative path from a network peer.
/// Rejects empty paths, absolute paths, drive prefixes, backslashes, NUL or
/// control characters, `.` / `..`, overly deep paths, and oversized names.
///
/// # Errors
/// When `raw` violates any path-safety constraint.
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, TransferError> {
    if raw.is_empty()
        || raw.len() > MAX_REL_PATH_BYTES
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.bytes().any(|byte| byte == 0)
        || raw.chars().any(char::is_control)
    {
        return Err(TransferError::InvalidPath(raw.to_owned()));
    }
    let mut clean = PathBuf::new();
    let mut depth = 0_usize;
    for segment in raw.split('/') {
        validate_path_segment(raw, segment)?;
        depth += 1;
        if depth > MAX_PATH_DEPTH {
            return Err(TransferError::LimitExceeded("directory depth exceeded"));
        }
        let mut components = Path::new(segment).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(normal)), None) => clean.push(normal),
            _ => return Err(TransferError::InvalidPath(raw.to_owned())),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(TransferError::InvalidPath(raw.to_owned()));
    }
    Ok(clean)
}

fn validate_path_segment(raw: &str, segment: &str) -> Result<(), TransferError> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.len() > MAX_COMPONENT_BYTES
        || looks_like_drive_prefix(segment)
    {
        return Err(TransferError::InvalidPath(raw.to_owned()));
    }
    Ok(())
}

fn looks_like_drive_prefix(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Validates and sanitizes both `url` and `text` in a link transfer payload,
/// rejecting NUL/control characters (allowing `\n`, `\r`, `\t` only in `text`)
/// and requiring an `http`/`https` URL with a non-empty host when present.
///
/// # Errors
/// When both fields are empty or either violates size, control, or URL checks.
pub fn validate_link_payload(
    url: Option<&str>,
    text: Option<&str>,
) -> Result<SanitizedLink, TransferError> {
    let clean_url = validate_optional_url(url)?;
    let clean_text = validate_optional_text(text)?;

    if clean_url.is_none() && clean_text.is_none() {
        return Err(TransferError::InvalidLink("link and text are both empty"));
    }
    let title = if let Some((_, host)) = &clean_url {
        host.clone()
    } else {
        let snippet = clean_text
            .as_deref()
            .ok_or(TransferError::InvalidLink("empty text snippet"))?;
        let first_line = snippet.lines().next().unwrap_or(snippet);
        sanitize_label(first_line, 64)
    };
    Ok(SanitizedLink {
        url: clean_url.map(|(url, _)| url),
        text: clean_text,
        title,
    })
}

fn validate_optional_url(url: Option<&str>) -> Result<Option<(String, String)>, TransferError> {
    let Some(raw) = url else {
        return Ok(None);
    };
    if raw.len() > MAX_LINK_BYTES || raw.chars().any(char::is_control) {
        return Err(TransferError::InvalidLink(
            "URL exceeds limit or contains control characters",
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed =
        url::Url::parse(trimmed).map_err(|_| TransferError::InvalidLink("invalid URL syntax"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(TransferError::InvalidLink(
            "only http and https URLs are permitted",
        ));
    }
    let host = parsed
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or(TransferError::InvalidLink("URL must include a host"))?;
    Ok(Some((trimmed.to_owned(), host.to_owned())))
}

fn validate_optional_text(text: Option<&str>) -> Result<Option<String>, TransferError> {
    let Some(raw) = text else {
        return Ok(None);
    };
    if raw.len() > MAX_LINK_BYTES {
        return Err(TransferError::InvalidLink("text snippet exceeds limit"));
    }
    if raw
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(TransferError::InvalidLink(
            "text snippet contains disallowed control characters",
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_owned()))
}

/// Bounded in-memory registry of active and recent transfers with live
/// throughput and ETA tracking.
#[derive(Debug, Default)]
pub struct TransferRegistry {
    order: VecDeque<String>,
    records: HashMap<String, TrackedTransfer>,
}

#[derive(Debug)]
struct TrackedTransfer {
    record: TransferRecord,
    started_at: Option<Instant>,
}

impl TransferRegistry {
    /// Inserts `record` and returns any older transfer IDs evicted to stay
    /// within `MAX_TRACKED_TRANSFERS`.
    pub fn insert(&mut self, record: TransferRecord) -> Vec<String> {
        let id = record.id.clone();
        let started_at = (record.state == TransferState::Running).then(Instant::now);
        if self
            .records
            .insert(id.clone(), TrackedTransfer { record, started_at })
            .is_none()
        {
            self.order.push_front(id);
            return self.prune_to_bound();
        }
        Vec::new()
    }

    pub fn get(&self, id: &str) -> Option<TransferRecord> {
        self.records.get(id).map(|tracked| tracked.record.clone())
    }

    pub fn list(&self) -> Vec<TransferRecord> {
        self.order
            .iter()
            .filter_map(|id| self.records.get(id).map(|tracked| tracked.record.clone()))
            .collect()
    }

    pub fn set_state(
        &mut self,
        id: &str,
        state: TransferState,
        error: Option<String>,
    ) -> Option<TransferRecord> {
        let tracked = self.records.get_mut(id)?;
        tracked.record.state = state;
        tracked.record.error = error;
        tracked.record.updated_at = unix_now_secs();
        if state == TransferState::Running && tracked.started_at.is_none() {
            tracked.started_at = Some(Instant::now());
        }
        if state.is_finished() {
            tracked.record.eta_secs = Some(0);
        }
        Some(tracked.record.clone())
    }

    pub fn update_progress(
        &mut self,
        id: &str,
        bytes_done: u64,
        files_done: u32,
        saved_path: Option<PathBuf>,
    ) -> Option<TransferRecord> {
        let tracked = self.records.get_mut(id)?;
        let started = *tracked.started_at.get_or_insert_with(Instant::now);
        tracked.record.bytes_done = bytes_done.min(tracked.record.bytes_total);
        tracked.record.files_done = files_done.min(tracked.record.files_total);
        if let Some(path) = saved_path
            && !tracked.record.saved_paths.contains(&path)
        {
            tracked.record.saved_paths.push(path);
        }
        let elapsed = started.elapsed().as_secs_f64();
        if elapsed > 0.01 && tracked.record.bytes_done > 0 {
            let speed = (tracked.record.bytes_done as f64 / elapsed).round() as u64;
            tracked.record.speed_bps = speed;
            let remaining = tracked
                .record
                .bytes_total
                .saturating_sub(tracked.record.bytes_done);
            tracked.record.eta_secs = (speed > 0).then(|| remaining.div_ceil(speed));
        }
        tracked.record.updated_at = unix_now_secs();
        Some(tracked.record.clone())
    }

    /// Removes all finished transfers and returns their IDs so the shell Dock
    /// bridge can drop corresponding job entries.
    pub fn clear_finished(&mut self) -> Vec<String> {
        let removed: Vec<String> = self
            .order
            .iter()
            .filter(|id| {
                self.records
                    .get(*id)
                    .is_some_and(|tracked| tracked.record.state.is_finished())
            })
            .cloned()
            .collect();
        self.order.retain(|id| {
            self.records
                .get(id)
                .is_some_and(|tracked| tracked.record.state.is_active())
        });
        self.records
            .retain(|_, tracked| tracked.record.state.is_active());
        removed
    }

    fn prune_to_bound(&mut self) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.order.len() > MAX_TRACKED_TRANSFERS {
            let evict_pos = self
                .order
                .iter()
                .rposition(|id| {
                    self.records
                        .get(id)
                        .is_some_and(|tracked| tracked.record.state.is_finished())
                })
                .unwrap_or(self.order.len() - 1);
            if let Some(id) = self.order.remove(evict_pos) {
                self.records.remove(&id);
                evicted.push(id);
            }
        }
        evicted
    }
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[cfg(test)]
mod tests;
