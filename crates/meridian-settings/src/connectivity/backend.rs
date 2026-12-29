//! Data model, configuration patches, and backend adapter boundary for the
//! Connectivity Settings page.

use std::path::{Path, PathBuf};

use meridian_config::groups;
use meridian_files::user::{self, Folder};
use meridian_paired::{
    ClipboardPolicy, DeviceKind, FileSharePolicy, Quality, Size, is_tailscale_address,
};

pub const DEFAULT_CONNECT_PORT: u16 = 47_992;
pub const CLIPBOARD_SIZE_CHOICES_MIB: [u32; 5] = [4, 8, 16, 32, 64];

const FILE_POLICIES: [FileSharePolicy; 3] = [
    FileSharePolicy::Ask,
    FileSharePolicy::AutoAccept,
    FileSharePolicy::Off,
];

const CLIPBOARD_POLICIES: [ClipboardPolicy; 4] = [
    ClipboardPolicy::Off,
    ClipboardPolicy::Send,
    ClipboardPolicy::Receive,
    ClipboardPolicy::Both,
];

pub fn file_policy_index(policy: FileSharePolicy) -> usize {
    FILE_POLICIES
        .iter()
        .position(|&candidate| candidate == policy)
        .unwrap_or(0)
}

pub fn file_policy_from_index(index: usize) -> FileSharePolicy {
    FILE_POLICIES
        .get(index)
        .copied()
        .unwrap_or(FileSharePolicy::Ask)
}

pub fn clipboard_policy_index(policy: ClipboardPolicy) -> usize {
    CLIPBOARD_POLICIES
        .iter()
        .position(|&candidate| candidate == policy)
        .unwrap_or(0)
}

pub fn clipboard_policy_from_index(index: usize) -> ClipboardPolicy {
    CLIPBOARD_POLICIES
        .get(index)
        .copied()
        .unwrap_or(ClipboardPolicy::Off)
}

/// Offered clipboard size choices in MiB, always including `current` when it
/// lies within the valid `1..=64` range.
pub fn clipboard_size_choices(current: u32) -> Vec<u32> {
    let mut choices = CLIPBOARD_SIZE_CHOICES_MIB.to_vec();
    if groups::Connectivity::CLIPBOARD_MAX_MIBS.contains(&current) && !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Lan,
    Tailscale,
    Offline,
}

impl TransportKind {
    pub fn from_wire(online: bool, transport: &str) -> Self {
        if !online {
            return Self::Offline;
        }
        match transport {
            "tailscale" => Self::Tailscale,
            _ => Self::Lan,
        }
    }

    pub fn classify(address: &str) -> Self {
        let host = address.trim();
        if host.is_empty() {
            return Self::Offline;
        }
        if is_tailscale_address(host) {
            Self::Tailscale
        } else {
            Self::Lan
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub lan_addresses: Vec<String>,
    pub tailscale_addresses: Vec<String>,
    pub last_seen: u64,
    pub online: bool,
    pub transport: TransportKind,
    pub file_sharing: FileSharePolicy,
    pub clipboard: ClipboardPolicy,
    pub allow_streaming: bool,
    pub stream_size: Size,
    pub stream_millihertz: Option<u32>,
    pub stream_quality: Quality,
    pub stream_qualities: Option<bool>,
}

impl PairedDevice {
    pub fn from_stored(device: &meridian_paired::PairedDevice) -> Self {
        Self {
            id: device.id.clone(),
            name: device.name.clone(),
            kind: device.kind,
            lan_addresses: device.lan_addresses.clone(),
            tailscale_addresses: device.tailscale_addresses.clone(),
            last_seen: device.last_seen,
            online: false,
            transport: TransportKind::Offline,
            file_sharing: device.file_sharing,
            clipboard: device.clipboard,
            allow_streaming: device.allow_streaming,
            stream_size: device.stream_size,
            stream_millihertz: device.stream_millihertz,
            stream_quality: device.stream_quality,
            stream_qualities: device.stream_qualities,
        }
    }

    pub fn primary_address(&self) -> String {
        let preferred = match self.transport {
            TransportKind::Tailscale => self
                .tailscale_addresses
                .first()
                .or_else(|| self.lan_addresses.first()),
            TransportKind::Lan | TransportKind::Offline => self
                .lan_addresses
                .first()
                .or_else(|| self.tailscale_addresses.first()),
        };
        preferred.cloned().unwrap_or_default()
    }

    pub fn merge_stream_fields(&mut self, stored: &meridian_paired::PairedDevice) {
        self.stream_size = stored.stream_size;
        self.stream_millihertz = stored.stream_millihertz;
        self.stream_quality = stored.stream_quality;
        self.stream_qualities = stored.stream_qualities;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub address: String,
    pub port: u16,
    pub paired: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardState {
    pub locked: bool,
    pub images_enabled: bool,
    pub max_mib: u32,
    pub last_sync_peer: Option<String>,
    pub last_sync_at: u64,
    pub last_mime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingSession {
    pub session_id: String,
    pub code: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSnapshot {
    pub enabled: bool,
    pub device_id: String,
    pub device_name: String,
    pub local_addresses: Vec<String>,
    pub paired_devices: Vec<PairedDevice>,
    pub discovered_devices: Vec<DiscoveredDevice>,
    pub clipboard: ClipboardState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigPatch {
    Enabled(bool),
    DeviceName(String),
    ReceiveDir(String),
    ClipboardImages(bool),
    ClipboardMaxMib(u32),
    ShelfHoverEdge(bool),
    ShelfAutoShow(bool),
    ShelfDwellMs(u32),
}

impl ConfigPatch {
    pub fn apply(&self, config: &mut groups::Connectivity) {
        match self {
            Self::Enabled(enabled) => config.enabled = *enabled,
            Self::DeviceName(name) => config.device_name.clone_from(name),
            Self::ReceiveDir(dir) => config.receive_dir.clone_from(dir),
            Self::ClipboardImages(images) => config.clipboard_images = *images,
            Self::ClipboardMaxMib(mib) => {
                config.clipboard_max_mib = (*mib).clamp(
                    *groups::Connectivity::CLIPBOARD_MAX_MIBS.start(),
                    *groups::Connectivity::CLIPBOARD_MAX_MIBS.end(),
                );
            }
            Self::ShelfHoverEdge(hover) => config.shelf_hover_edge = *hover,
            Self::ShelfAutoShow(auto_show) => config.shelf_auto_show = *auto_show,
            Self::ShelfDwellMs(dwell) => {
                config.shelf_dwell_ms = (*dwell).clamp(
                    *groups::Connectivity::SHELF_DWELL_MS.start(),
                    *groups::Connectivity::SHELF_DWELL_MS.end(),
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOption {
    Size(Size),
    Rate(Option<u32>),
    Quality(Quality),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitSyncResult {
    Applied,
    Unavailable,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error("connectivity service is not running")]
    ServiceUnavailable,
    #[error("{0}")]
    Rejected(String),
    #[error("device {0} is not paired")]
    UnknownDevice(String),
    #[error("paired device store failed: {0}")]
    Store(String),
}

impl ConnectError {
    pub fn user_message(&self) -> String {
        match self {
            Self::ServiceUnavailable => meridian_locale::tr!("connectivity-service-not-running"),
            Self::Rejected(detail) if !detail.trim().is_empty() => detail.clone(),
            Self::Rejected(_) => meridian_locale::tr!("connectivity-pairing-failed"),
            Self::UnknownDevice(_) | Self::Store(_) => {
                meridian_locale::tr!("connectivity-could-not-update-device")
            }
        }
    }
}

/// Abstract backend boundary between the Connectivity UI and live
/// `meridian-config` + `org.hexmoss.meridian.Connect` D-Bus / systemd calls.
pub trait ConnectAdapter {
    fn read_config(&self) -> groups::Connectivity;
    fn apply_config(&self, patch: ConfigPatch);
    fn set_service_enabled(&self, enabled: bool);
    fn start_watching(&self);
    fn refresh_snapshot(&self);
    fn refresh_discovery(&self);
    fn start_pairing(&self);
    fn pair_with_address(&self, address: String, port: u16, code: String);
    fn request_pairing(&self, address: String, port: u16);
    fn accept_pairing_request(&self, session_id: String, peer_name: String);
    fn confirm_pairing(&self, session_id: String, code: String);
    fn cancel_pairing(&self, session_id: String);
    fn set_device_policy(
        &self,
        device_id: String,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    );
    fn forget_device(&self, device_id: String);
    fn set_device_stream_option(&self, device_id: String, option: StreamOption);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectivityState {
    pub config: groups::Connectivity,
    pub host_name: String,
    pub device_id: String,
    pub service_online: bool,
    pub service_device_name: Option<String>,
    pub default_receive_dir: PathBuf,
    pub addresses: Vec<String>,
    pub devices: Vec<PairedDevice>,
    pub discovered: Vec<DiscoveredDevice>,
    pub clipboard: ClipboardState,
}

impl ConnectivityState {
    pub fn from_config(config: groups::Connectivity) -> Self {
        Self {
            config,
            host_name: meridian_desktop::system::host_name(),
            device_id: String::new(),
            service_online: false,
            service_device_name: None,
            default_receive_dir: fallback_default_destination(),
            addresses: Vec::new(),
            devices: Vec::new(),
            discovered: Vec::new(),
            clipboard: ClipboardState::default(),
        }
    }

    pub fn set_default_receive_dir(&mut self, path: PathBuf) {
        self.default_receive_dir = path;
    }

    pub fn effective_device_name(&self) -> String {
        let configured = self.config.device_name.trim();
        if !configured.is_empty() {
            return configured.to_owned();
        }
        if let Some(reported) = self
            .service_device_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return reported.to_owned();
        }
        self.host_name.clone()
    }

    pub fn receive_dir_path(&self) -> PathBuf {
        let configured = self.config.receive_dir.trim();
        if configured.is_empty() {
            self.default_receive_dir.clone()
        } else {
            PathBuf::from(configured)
        }
    }

    pub fn has_custom_receive_dir(&self) -> bool {
        !self.config.receive_dir.trim().is_empty()
    }

    pub fn device(&self, id: &str) -> Option<&PairedDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    pub fn device_mut(&mut self, id: &str) -> Option<&mut PairedDevice> {
        self.devices.iter_mut().find(|device| device.id == id)
    }

    pub fn upsert_device(&mut self, device: PairedDevice) {
        if let Some(existing) = self.device_mut(&device.id) {
            let was_online = existing.online;
            let was_transport = existing.transport;
            let stream_size = existing.stream_size;
            let stream_millihertz = existing.stream_millihertz;
            let stream_quality = existing.stream_quality;
            let stream_qualities = existing.stream_qualities;
            *existing = device;
            if !existing.online && was_online {
                existing.online = true;
                existing.transport = was_transport;
            }
            if existing.stream_qualities.is_none() {
                existing.stream_size = stream_size;
                existing.stream_millihertz = stream_millihertz;
                existing.stream_quality = stream_quality;
                existing.stream_qualities = stream_qualities;
            }
        } else {
            self.devices.push(device);
        }
        self.devices.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
    }

    /// Merges a `SetDevicePolicy` reply into an existing paired device without
    /// clobbering live reachability or per-device Streaming display fields.
    pub fn apply_policy_reply(&mut self, reply: PairedDevice) {
        if let Some(existing) = self.device_mut(&reply.id) {
            existing.name = reply.name;
            existing.kind = reply.kind;
            if !reply.lan_addresses.is_empty() {
                existing.lan_addresses = reply.lan_addresses;
            }
            if !reply.tailscale_addresses.is_empty() {
                existing.tailscale_addresses = reply.tailscale_addresses;
            }
            if reply.last_seen > existing.last_seen {
                existing.last_seen = reply.last_seen;
            }
            existing.file_sharing = reply.file_sharing;
            existing.clipboard = reply.clipboard;
            existing.allow_streaming = reply.allow_streaming;
        } else {
            self.upsert_device(reply);
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: ServiceSnapshot) {
        self.service_online = true;
        self.device_id = snapshot.device_id;
        self.service_device_name =
            (!snapshot.device_name.trim().is_empty()).then_some(snapshot.device_name);
        if !snapshot.local_addresses.is_empty() {
            self.addresses = dedup_addresses(snapshot.local_addresses);
        }
        self.devices = snapshot.paired_devices;
        self.discovered = snapshot.discovered_devices;
        self.clipboard = snapshot.clipboard;
    }

    pub fn set_fallback_addresses(
        &mut self,
        name: String,
        local: Vec<String>,
        tailscale: Option<String>,
    ) {
        if !name.trim().is_empty() {
            self.host_name = name;
        }
        if self.addresses.is_empty() || !self.service_online {
            let mut combined = local;
            if let Some(ts) = tailscale {
                combined.push(ts);
            }
            self.addresses = dedup_addresses(combined);
        }
    }

    pub fn unpaired_discovered(&self) -> impl Iterator<Item = &DiscoveredDevice> {
        self.discovered
            .iter()
            .filter(|peer| !peer.paired && self.device(&peer.id).is_none())
    }

    pub fn clipboard_enabled_count(&self) -> usize {
        self.devices
            .iter()
            .filter(|device| device.clipboard != ClipboardPolicy::Off)
            .count()
    }

    pub fn formatted_addresses(&self) -> Option<String> {
        (!self.addresses.is_empty()).then(|| self.addresses.join(" · "))
    }

    pub fn set_device_policy(
        &mut self,
        id: &str,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    ) -> bool {
        let Some(device) = self.device_mut(id) else {
            return false;
        };
        device.file_sharing = file_sharing;
        device.clipboard = clipboard;
        device.allow_streaming = allow_streaming;
        true
    }

    pub fn set_device_stream_option(&mut self, id: &str, option: StreamOption) -> bool {
        let Some(device) = self.device_mut(id) else {
            return false;
        };
        match option {
            StreamOption::Size(size) => device.stream_size = size,
            StreamOption::Rate(rate) => device.stream_millihertz = rate,
            StreamOption::Quality(quality) => device.stream_quality = quality,
        }
        true
    }

    pub fn forget_device(&mut self, id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|device| device.id != id);
        self.devices.len() != before
    }
}

pub fn dedup_addresses(addresses: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for addr in addresses {
        let trimmed = addr.trim();
        if !trimmed.is_empty() && !out.iter().any(|seen| seen == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub fn parse_port(text: &str) -> Option<u16> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(DEFAULT_CONNECT_PORT);
    }
    trimmed.parse::<u16>().ok().filter(|&port| port > 0)
}

pub fn normalize_code(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

pub fn clean_device_name(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Pure env-only default destination before off-thread XDG user-dirs lookup
/// completes.
pub fn fallback_default_destination() -> PathBuf {
    meridian_dirs::home().join("Downloads").join("Meridian")
}

/// Default received-files destination `<XDG_DOWNLOAD_DIR>/Meridian`, honoring
/// localized user directories; invoke off-thread to avoid UI-thread FS I/O.
pub fn default_destination() -> PathBuf {
    user::folder(Folder::Downloads)
        .unwrap_or_else(|| meridian_dirs::home().join("Downloads"))
        .join("Meridian")
}

/// Displays a path with `~` shorthand when it lies under the user's home.
pub fn display_path(path: &Path) -> String {
    let home = meridian_dirs::home();
    match path.strip_prefix(&home) {
        Ok(relative) if relative.as_os_str().is_empty() => "~".to_owned(),
        Ok(relative) => format!("~/{}", relative.display()),
        Err(_) => path.display().to_string(),
    }
}
