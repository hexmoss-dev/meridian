//! Connectivity Shelf domain model, D-Bus snapshot parsing, and display
//! formatting.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use meridian_desktop::exec::path_of_uri;
use meridian_locale::tr;
use meridian_loop::bus::{self, Properties};

/// Maximum paired devices accepted from the service snapshot.
const MAX_DEVICES: usize = 128;
/// Maximum transfers retained in the shelf snapshot.
const MAX_TRANSFERS: usize = 256;
/// Maximum paths parsed from one drag-and-drop payload.
const MAX_DROP_PATHS: usize = 256;
/// Maximum characters retained from a dropped URL or text snippet.
const MAX_DROP_TEXT: usize = 4096;
/// Maximum saved paths retained per transfer record.
const MAX_SAVED_PATHS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportKind {
    Lan,
    Tailscale,
    Offline,
}

impl TransportKind {
    pub(crate) fn from_wire(online: bool, wire: &str) -> Self {
        if !online {
            return Self::Offline;
        }
        match wire {
            "tailscale" => Self::Tailscale,
            _ => Self::Lan,
        }
    }

    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::Lan => "LAN",
            Self::Tailscale => "TS",
            Self::Offline => "OFF",
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Lan => "LAN".to_owned(),
            Self::Tailscale => "Tailscale".to_owned(),
            Self::Offline => tr!("connectivity-shelf-offline"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairedDeviceInfo {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) lan_addresses: Vec<String>,
    pub(crate) tailscale_addresses: Vec<String>,
    pub(crate) last_seen: u64,
    pub(crate) file_sharing: String,
    pub(crate) clipboard: String,
    pub(crate) allow_streaming: bool,
    pub(crate) online: bool,
    pub(crate) transport: TransportKind,
}

impl PairedDeviceInfo {
    pub(crate) fn can_send_clipboard(&self) -> bool {
        matches!(self.clipboard.as_str(), "send" | "both")
    }

    pub(crate) fn primary_address(&self) -> Option<&str> {
        match self.transport {
            TransportKind::Tailscale => self
                .tailscale_addresses
                .first()
                .or_else(|| self.lan_addresses.first())
                .map(String::as_str),
            TransportKind::Lan | TransportKind::Offline => self
                .lan_addresses
                .first()
                .or_else(|| self.tailscale_addresses.first())
                .map(String::as_str),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferDirection {
    Incoming,
    Outgoing,
}

impl TransferDirection {
    fn from_wire(wire: &str) -> Self {
        match wire {
            "outgoing" => Self::Outgoing,
            _ => Self::Incoming,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferKind {
    Files,
    Folder,
    Link,
}

impl TransferKind {
    fn from_wire(wire: &str) -> Self {
        match wire {
            "folder" => Self::Folder,
            "link" => Self::Link,
            _ => Self::Files,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferState {
    PendingApproval,
    Running,
    Done,
    Declined,
    Canceled,
    Failed,
}

impl TransferState {
    fn from_wire(wire: &str) -> Self {
        match wire {
            "pending-approval" => Self::PendingApproval,
            "running" => Self::Running,
            "done" => Self::Done,
            "declined" => Self::Declined,
            "canceled" => Self::Canceled,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransferInfo {
    pub(crate) id: String,
    pub(crate) peer_id: String,
    pub(crate) peer_name: String,
    pub(crate) direction: TransferDirection,
    pub(crate) kind: TransferKind,
    pub(crate) title: String,
    pub(crate) state: TransferState,
    pub(crate) bytes_done: u64,
    pub(crate) bytes_total: u64,
    pub(crate) files_done: u32,
    pub(crate) files_total: u32,
    pub(crate) speed_bps: u64,
    pub(crate) eta_secs: Option<u64>,
    pub(crate) saved_paths: Vec<PathBuf>,
    pub(crate) link_url: Option<String>,
    pub(crate) link_text: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

impl TransferInfo {
    pub(crate) fn progress(&self) -> f32 {
        match self.state {
            TransferState::Done => 1.0,
            TransferState::Running if self.bytes_total > 0 => {
                (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
            }
            TransferState::Running if self.files_total > 0 => {
                (f64::from(self.files_done) / f64::from(self.files_total)).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    pub(crate) fn is_draggable(&self) -> bool {
        if self.state != TransferState::Done {
            return false;
        }
        match self.kind {
            TransferKind::Link => self.link_payload().is_some(),
            TransferKind::Files | TransferKind::Folder => !self.saved_paths.is_empty(),
        }
    }

    pub(crate) fn link_payload(&self) -> Option<&str> {
        self.link_url
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .or_else(|| {
                self.link_text
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
            })
    }

    pub(crate) fn primary_path(&self) -> Option<&Path> {
        self.saved_paths.first().map(PathBuf::as_path)
    }

    pub(crate) fn is_newly_incoming(&self) -> bool {
        self.direction == TransferDirection::Incoming
            && matches!(
                self.state,
                TransferState::PendingApproval | TransferState::Running | TransferState::Done
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairingPrompt {
    pub(crate) session_id: String,
    pub(crate) peer_name: String,
    pub(crate) code: Option<String>,
    pub(crate) expires_at: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ConnectSnapshot {
    pub(crate) enabled: bool,
    pub(crate) available: bool,
    pub(crate) locked: bool,
    pub(crate) devices: Vec<PairedDeviceInfo>,
    pub(crate) transfers: Vec<TransferInfo>,
    pub(crate) pairing_prompt: Option<PairingPrompt>,
}

impl ConnectSnapshot {
    pub(crate) fn visible_transfers<'a>(
        &'a self,
        dismissed: &'a HashSet<String>,
    ) -> Vec<&'a TransferInfo> {
        self.transfers
            .iter()
            .filter(|transfer| !dismissed.contains(&transfer.id))
            .collect()
    }

    pub(crate) fn online_devices(&self) -> Vec<&PairedDeviceInfo> {
        self.devices.iter().filter(|device| device.online).collect()
    }

    pub(crate) fn device(&self, id: &str) -> Option<&PairedDeviceInfo> {
        self.devices.iter().find(|device| device.id == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectNotice {
    StateChanged,
    IncomingTransfer,
    IncomingPairing,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ShelfSummary {
    pub(crate) online_devices: usize,
    pub(crate) active_count: usize,
    pub(crate) ask_count: usize,
    pub(crate) done_count: usize,
    pub(crate) visible_count: usize,
    pub(crate) has_finished: bool,
    pub(crate) progress: f32,
}

pub(crate) fn summarize(snapshot: &ConnectSnapshot, dismissed: &HashSet<String>) -> ShelfSummary {
    let mut summary = ShelfSummary {
        online_devices: snapshot
            .devices
            .iter()
            .filter(|device| device.online)
            .count(),
        ..ShelfSummary::default()
    };
    let mut total_bytes: u64 = 0;
    let mut done_bytes: u64 = 0;
    for transfer in snapshot.visible_transfers(dismissed) {
        summary.visible_count += 1;
        match transfer.state {
            TransferState::Running => {
                summary.active_count += 1;
                let total = transfer.bytes_total.max(1);
                total_bytes = total_bytes.saturating_add(total);
                done_bytes = done_bytes.saturating_add(transfer.bytes_done.min(total));
            }
            TransferState::PendingApproval => summary.ask_count += 1,
            TransferState::Done => {
                summary.done_count += 1;
                summary.has_finished = true;
            }
            TransferState::Declined | TransferState::Canceled | TransferState::Failed => {
                summary.has_finished = true;
            }
        }
    }
    summary.progress = if total_bytes > 0 {
        (done_bytes as f64 / total_bytes as f64).clamp(0.0, 1.0) as f32
    } else if summary.done_count > 0 {
        1.0
    } else {
        0.0
    };
    summary
}

pub(crate) fn parse_paired_devices(dicts: Vec<Properties>) -> Vec<PairedDeviceInfo> {
    let mut devices: Vec<PairedDeviceInfo> = dicts
        .into_iter()
        .take(MAX_DEVICES)
        .filter_map(|dict| parse_paired_device(&dict))
        .collect();
    devices.sort_by(|left, right| {
        right
            .online
            .cmp(&left.online)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.id.cmp(&right.id))
    });
    devices
}

pub(crate) fn parse_paired_device(dict: &Properties) -> Option<PairedDeviceInfo> {
    let id = bus::get::<String>(dict, "id").filter(|id| !id.is_empty())?;
    let name = bus::get::<String>(dict, "name").filter(|name| !name.is_empty())?;
    let online = bus::get::<bool>(dict, "online").unwrap_or(false);
    let transport_raw = bus::get::<String>(dict, "transport").unwrap_or_default();
    Some(PairedDeviceInfo {
        id,
        name,
        kind: bus::get::<String>(dict, "kind").unwrap_or_default(),
        lan_addresses: bus::get::<Vec<String>>(dict, "lan_addresses").unwrap_or_default(),
        tailscale_addresses: bus::get::<Vec<String>>(dict, "tailscale_addresses")
            .unwrap_or_default(),
        last_seen: bus::get::<u64>(dict, "last_seen").unwrap_or(0),
        file_sharing: bus::get::<String>(dict, "file_sharing").unwrap_or_else(|| "ask".to_owned()),
        clipboard: bus::get::<String>(dict, "clipboard").unwrap_or_else(|| "off".to_owned()),
        allow_streaming: bus::get::<bool>(dict, "allow_streaming").unwrap_or(false),
        online,
        transport: TransportKind::from_wire(online, &transport_raw),
    })
}

pub(crate) fn parse_transfers(dicts: Vec<Properties>) -> Vec<TransferInfo> {
    let mut transfers: Vec<TransferInfo> = dicts
        .into_iter()
        .take(MAX_TRANSFERS)
        .filter_map(|dict| parse_transfer(&dict))
        .collect();
    transfers.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.updated_at.cmp(&left.updated_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    transfers
}

pub(crate) fn parse_transfer(dict: &Properties) -> Option<TransferInfo> {
    let id = bus::get::<String>(dict, "id").filter(|id| !id.is_empty())?;
    let title = bus::get::<String>(dict, "title").unwrap_or_default();
    let eta = bus::get::<u64>(dict, "eta_secs").filter(|&secs| secs > 0);
    let saved_paths = bus::get::<Vec<String>>(dict, "saved_paths")
        .unwrap_or_default()
        .into_iter()
        .take(MAX_SAVED_PATHS)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect();
    let non_empty = |key: &str| bus::get::<String>(dict, key).filter(|value| !value.is_empty());
    Some(TransferInfo {
        id,
        peer_id: bus::get::<String>(dict, "peer_id").unwrap_or_default(),
        peer_name: bus::get::<String>(dict, "peer_name").unwrap_or_default(),
        direction: TransferDirection::from_wire(
            &bus::get::<String>(dict, "direction").unwrap_or_default(),
        ),
        kind: TransferKind::from_wire(&bus::get::<String>(dict, "kind").unwrap_or_default()),
        title,
        state: TransferState::from_wire(&bus::get::<String>(dict, "state").unwrap_or_default()),
        bytes_done: bus::get::<u64>(dict, "bytes_done").unwrap_or(0),
        bytes_total: bus::get::<u64>(dict, "bytes_total").unwrap_or(0),
        files_done: bus::get::<u32>(dict, "files_done").unwrap_or(0),
        files_total: bus::get::<u32>(dict, "files_total").unwrap_or(0),
        speed_bps: bus::get::<u64>(dict, "speed_bps").unwrap_or(0),
        eta_secs: eta,
        saved_paths,
        link_url: non_empty("link_url"),
        link_text: non_empty("link_text"),
        error: non_empty("error"),
        created_at: bus::get::<u64>(dict, "created_at").unwrap_or(0),
        updated_at: bus::get::<u64>(dict, "updated_at").unwrap_or(0),
    })
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < MB {
        let kb = value / KB;
        if kb < 10.0 {
            format!("{kb:.1} KB")
        } else {
            format!("{kb:.0} KB")
        }
    } else if value < GB {
        let mb = value / MB;
        if mb < 100.0 {
            format!("{mb:.1} MB")
        } else {
            format!("{mb:.0} MB")
        }
    } else {
        format!("{:.2} GB", value / GB)
    }
}

pub(crate) fn format_speed(bps: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    if bps == 0 {
        return "0 KB/s".to_owned();
    }
    let value = bps as f64;
    if value < MB {
        format!("{:.0} KB/s", (value / KB).max(1.0))
    } else {
        let mb = value / MB;
        if mb < 10.0 {
            format!("{mb:.1} MB/s")
        } else {
            format!("{mb:.0} MB/s")
        }
    }
}

pub(crate) fn format_eta(secs: Option<u64>) -> String {
    match secs {
        None | Some(0) => tr!("connectivity-shelf-eta-finishing"),
        Some(seconds) if seconds < 60 => {
            tr!("connectivity-shelf-eta-seconds", seconds = seconds)
        }
        Some(seconds) => {
            let minutes = seconds / 60;
            let rem = seconds % 60;
            tr!(
                "connectivity-shelf-eta-minutes",
                minutes = minutes,
                seconds = rem
            )
        }
    }
}

pub(crate) fn format_saved_path(path: &Path) -> String {
    let home = meridian_dirs::home();
    if let Ok(relative) = path.strip_prefix(&home) {
        if relative.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", relative.display())
        }
    } else {
        path.display().to_string()
    }
}

pub(crate) fn format_pairing_code(code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.len() == 6 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        format!("{} {}", &trimmed[..3], &trimmed[3..])
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn file_policy_label(policy: &str) -> String {
    match policy {
        "auto-accept" => tr!("connectivity-shelf-policy-auto-accept"),
        "off" => tr!("off"),
        _ => tr!("connectivity-shelf-status-ask"),
    }
}

pub(crate) fn clipboard_policy_label(policy: &str) -> String {
    match policy {
        "send" => tr!("connectivity-shelf-policy-send"),
        "receive" => tr!("connectivity-shelf-policy-receive"),
        "both" => tr!("connectivity-shelf-policy-both"),
        _ => tr!("off"),
    }
}

pub(crate) fn parse_drop_uris(uris: &[String]) -> Vec<PathBuf> {
    uris.iter()
        .take(MAX_DROP_PATHS)
        .filter_map(|uri| path_of_uri(uri))
        .filter(|path| path.is_absolute())
        .collect()
}

pub(crate) fn is_http_url(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return false;
    }
    url::Url::parse(trimmed)
        .is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https") && parsed.has_host())
}

pub(crate) fn is_url_like(text: &str) -> bool {
    is_http_url(text)
}

pub(crate) fn extract_drop_link(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bounded: String = trimmed.chars().take(MAX_DROP_TEXT).collect();
    if is_url_like(&bounded) {
        Some((bounded, String::new()))
    } else {
        Some((String::new(), bounded))
    }
}

pub(crate) fn transfer_host_label(transfer: &TransferInfo) -> String {
    if let Some(url) = transfer.link_url.as_deref() {
        let stripped = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or(url);
        return stripped.to_owned();
    }
    transfer.link_text.clone().unwrap_or_default()
}

pub(crate) fn transfer_meta_line(transfer: &TransferInfo) -> String {
    match transfer.state {
        TransferState::Running => {
            format!(
                "{} · {}",
                format_speed(transfer.speed_bps),
                format_eta(transfer.eta_secs)
            )
        }
        TransferState::Done if transfer.kind == TransferKind::Link => transfer_host_label(transfer),
        TransferState::Done if transfer.direction == TransferDirection::Outgoing => {
            if transfer.bytes_total > 0 {
                format!(
                    "{} · {}",
                    tr!("connectivity-shelf-status-sent"),
                    format_bytes(transfer.bytes_total)
                )
            } else {
                tr!("connectivity-shelf-status-sent")
            }
        }
        TransferState::Done
            if transfer.kind == TransferKind::Folder && transfer.files_total > 0 =>
        {
            format!(
                "{} · {}",
                tr!(
                    "connectivity-shelf-files-count",
                    count = transfer.files_total
                ),
                format_bytes(transfer.bytes_total)
            )
        }
        _ => format_bytes(transfer.bytes_total),
    }
}

pub(crate) fn merge_incoming_transfer_ids(
    previous: &mut HashMap<String, TransferState>,
    transfers: &[TransferInfo],
    initialized: bool,
) -> bool {
    let mut new_incoming = false;
    let mut next = HashMap::with_capacity(transfers.len());
    for transfer in transfers {
        let seen_before = previous.get(&transfer.id).copied();
        if initialized && seen_before.is_none() && transfer.is_newly_incoming() {
            new_incoming = true;
        }
        next.insert(transfer.id.clone(), transfer.state);
    }
    *previous = next;
    new_incoming
}
