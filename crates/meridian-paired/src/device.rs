use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq as _;

use crate::{
    List, MAX_PAIRED_BYTES, Machine, ParseError, Quality, Size, clean_address, clean_name,
    directory, make_private_directory,
};

/// Caps the number of LAN or Tailscale addresses stored per paired device.
pub const MAX_ADDRESSES_PER_KIND: usize = 16;
/// Caps the byte length of a stored peer address or hostname.
pub const MAX_ADDRESS_BYTES: usize = 256;
/// Caps the number of paired device records loaded from disk.
pub const MAX_PAIRED_DEVICES: usize = 256;
/// Hex length of a 32-byte public key.
pub const DEVICE_ID_HEX_LEN: usize = 64;

const PEERS_DIR: &str = "peers";

/// Hardware class reported by a paired device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceKind {
    #[default]
    Desktop,
    Laptop,
    Tablet,
    Phone,
}

impl DeviceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Laptop => "laptop",
            Self::Tablet => "tablet",
            Self::Phone => "phone",
        }
    }

    /// # Errors
    /// When `value` is not one of `desktop`, `laptop`, `tablet`, or `phone`.
    pub fn parse(value: &str) -> Result<Self, ParseError> {
        match value {
            "" | "desktop" => Ok(Self::Desktop),
            "laptop" => Ok(Self::Laptop),
            "tablet" => Ok(Self::Tablet),
            "phone" => Ok(Self::Phone),
            _ => Err(ParseError::DeviceKind(value.to_owned())),
        }
    }

    /// Symbolic icon name representing this device class.
    #[must_use]
    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Desktop => "video-display-symbolic",
            Self::Laptop => "computer-symbolic",
            Self::Tablet => "tablet-symbolic",
            Self::Phone => "phone-symbolic",
        }
    }
}

/// Incoming file and folder sharing policy for a paired device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileSharePolicy {
    #[default]
    Ask,
    AutoAccept,
    Off,
}

impl FileSharePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AutoAccept => "auto-accept",
            Self::Off => "off",
        }
    }

    /// # Errors
    /// When `value` is not one of `ask`, `auto-accept`, or `off`.
    pub fn parse(value: &str) -> Result<Self, ParseError> {
        match value {
            "" | "ask" => Ok(Self::Ask),
            "auto-accept" | "auto_accept" => Ok(Self::AutoAccept),
            "off" => Ok(Self::Off),
            _ => Err(ParseError::FileSharePolicy(value.to_owned())),
        }
    }
}

/// Clipboard sync direction permitted with a paired device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClipboardPolicy {
    #[default]
    Off,
    Send,
    Receive,
    Both,
}

impl ClipboardPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Send => "send",
            Self::Receive => "receive",
            Self::Both => "both",
        }
    }

    pub fn can_send(self) -> bool {
        matches!(self, Self::Send | Self::Both)
    }

    pub fn can_receive(self) -> bool {
        matches!(self, Self::Receive | Self::Both)
    }

    /// # Errors
    /// When `value` is not one of `off`, `send`, `receive`, or `both`.
    pub fn parse(value: &str) -> Result<Self, ParseError> {
        match value {
            "" | "off" => Ok(Self::Off),
            "send" => Ok(Self::Send),
            "receive" => Ok(Self::Receive),
            "both" => Ok(Self::Both),
            _ => Err(ParseError::ClipboardPolicy(value.to_owned())),
        }
    }
}

/// A symmetrically paired device trusted by its pinned static public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub public_key: [u8; 32],
    pub lan_addresses: Vec<String>,
    pub tailscale_addresses: Vec<String>,
    pub last_seen: u64,
    pub file_sharing: FileSharePolicy,
    pub clipboard: ClipboardPolicy,
    pub allow_streaming: bool,
    pub stream_size: Size,
    pub stream_millihertz: Option<u32>,
    pub stream_quality: Quality,
    pub stream_qualities: Option<bool>,
}

impl PairedDevice {
    /// Creates a newly paired device with conservative capability defaults.
    pub fn new(public_key: [u8; 32], name: &str, kind: DeviceKind) -> Self {
        Self {
            id: device_id_for_key(&public_key),
            name: clean_name(name),
            kind,
            public_key,
            lan_addresses: Vec::new(),
            tailscale_addresses: Vec::new(),
            last_seen: 0,
            file_sharing: FileSharePolicy::Ask,
            clipboard: ClipboardPolicy::Off,
            allow_streaming: false,
            stream_size: Size::Automatic,
            stream_millihertz: None,
            stream_quality: Quality::Automatic,
            stream_qualities: None,
        }
    }

    /// Adds a LAN or Tailscale address while enforcing deduplication and bounds.
    pub fn record_address(&mut self, address: &str) {
        let cleaned = sanitize_address(address);
        if cleaned.is_empty() {
            return;
        }
        let target = if is_tailscale_address(&cleaned) {
            &mut self.tailscale_addresses
        } else {
            &mut self.lan_addresses
        };
        push_unique_bounded(target, cleaned);
    }

    fn sanitized(&self) -> Self {
        let mut device = self.clone();
        device.id = device_id_for_key(&self.public_key);
        device.name = clean_name(&self.name);
        device.lan_addresses = sanitize_address_list(&self.lan_addresses);
        device.tailscale_addresses = sanitize_address_list(&self.tailscale_addresses);
        device
    }
}

/// Lowercase 64-character hex identifier derived from a public key.
pub fn device_id_for_key(public_key: &[u8; 32]) -> String {
    hex::encode(public_key)
}

/// Validates that `id` is a 64-character lowercase hexadecimal device ID and
/// decodes its 32-byte public key.
pub fn parse_device_id(id: &str) -> Option<[u8; 32]> {
    if id.len() != DEVICE_ID_HEX_LEN
        || !id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut key = [0_u8; 32];
    hex::decode_to_slice(id, &mut key).ok()?;
    Some(key)
}

/// Reports whether `address` falls in Tailscale's CGNAT range (`100.64.0.0/10`),
/// Tailscale's ULA prefix (`fd7a:115c:a1e0::/48`), or ends with `.ts.net`.
pub fn is_tailscale_address(address: &str) -> bool {
    let host = strip_port_and_brackets(address);
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_tailscale_ipv4(v4),
            IpAddr::V6(v6) => is_tailscale_ipv6(v6),
        };
    }
    let lowered = host.trim_end_matches('.').to_ascii_lowercase();
    lowered.ends_with(".ts.net")
}

fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 100 && (second & 0b1100_0000) == 64
}

fn is_tailscale_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    segments[0] == 0xfd7a && segments[1] == 0x115c && segments[2] == 0xa1e0
}

fn strip_port_and_brackets(address: &str) -> &str {
    let trimmed = address.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        return rest.split_once(']').map_or(trimmed, |(host, _)| host);
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return trimmed;
    }
    trimmed
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        .map_or(trimmed, |(host, _)| host)
}

fn sanitize_address(address: &str) -> String {
    let cleaned = clean_address(address);
    if cleaned.len() <= MAX_ADDRESS_BYTES {
        return cleaned;
    }
    let mut end = MAX_ADDRESS_BYTES;
    while end > 0 && !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    cleaned[..end].to_owned()
}

fn sanitize_address_list(addresses: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for address in addresses {
        let cleaned = sanitize_address(address);
        if !cleaned.is_empty() {
            push_unique_bounded(&mut out, cleaned);
        }
    }
    out
}

fn push_unique_bounded(list: &mut Vec<String>, address: String) {
    if list.iter().any(|existing| existing == &address) {
        return;
    }
    if list.len() >= MAX_ADDRESSES_PER_KIND {
        list.rotate_left(1);
        list.pop();
    }
    list.push(address);
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct StoredDevice {
    id: String,
    name: String,
    #[serde(default)]
    kind: DeviceKind,
    public_key: String,
    #[serde(default)]
    lan_addresses: Vec<String>,
    #[serde(default)]
    tailscale_addresses: Vec<String>,
    #[serde(default)]
    last_seen: u64,
    #[serde(default)]
    file_sharing: FileSharePolicy,
    #[serde(default)]
    clipboard: ClipboardPolicy,
    #[serde(default)]
    allow_streaming: bool,
    #[serde(default)]
    stream_size: String,
    #[serde(default)]
    stream_millihertz: Option<u32>,
    #[serde(default)]
    stream_quality: String,
    #[serde(default)]
    stream_qualities: Option<bool>,
}

impl From<&PairedDevice> for StoredDevice {
    fn from(device: &PairedDevice) -> Self {
        let clean = device.sanitized();
        Self {
            id: clean.id.clone(),
            name: clean.name,
            kind: clean.kind,
            public_key: hex::encode(clean.public_key),
            lan_addresses: clean.lan_addresses,
            tailscale_addresses: clean.tailscale_addresses,
            last_seen: clean.last_seen,
            file_sharing: clean.file_sharing,
            clipboard: clean.clipboard,
            allow_streaming: clean.allow_streaming,
            stream_size: clean.stream_size.as_arg().to_owned(),
            stream_millihertz: clean.stream_millihertz,
            stream_quality: clean.stream_quality.as_arg().to_owned(),
            stream_qualities: clean.stream_qualities,
        }
    }
}

impl StoredDevice {
    fn into_paired(self, expected_id: &str) -> Option<PairedDevice> {
        let key = parse_device_id(&self.public_key)?;
        let expected_key = parse_device_id(expected_id)?;
        if !bool::from(key.ct_eq(&expected_key)) {
            return None;
        }
        let canonical = device_id_for_key(&key);
        if !self.id.is_empty() && self.id != canonical {
            return None;
        }
        Some(PairedDevice {
            id: canonical,
            name: clean_name(&self.name),
            kind: self.kind,
            public_key: key,
            lan_addresses: sanitize_address_list(&self.lan_addresses),
            tailscale_addresses: sanitize_address_list(&self.tailscale_addresses),
            last_seen: self.last_seen,
            file_sharing: self.file_sharing,
            clipboard: self.clipboard,
            allow_streaming: self.allow_streaming,
            stream_size: Size::parse(&self.stream_size).unwrap_or_default(),
            stream_millihertz: self.stream_millihertz,
            stream_quality: Quality::parse(&self.stream_quality).unwrap_or_default(),
            stream_qualities: self.stream_qualities,
        })
    }
}

/// Shared trust store for symmetrically paired devices and legacy stream lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedStore {
    root: PathBuf,
}

impl PairedStore {
    /// Default user trust store under `$XDG_DATA_HOME/meridian-stream`.
    pub fn default_store() -> Self {
        let root =
            directory().unwrap_or_else(|| meridian_dirs::data_home().join("meridian-stream"));
        Self { root }
    }

    /// Trust store rooted at an explicit directory.
    pub fn in_directory(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn peers_dir(&self) -> PathBuf {
        self.root.join(PEERS_DIR)
    }

    fn peer_file(&self, id: &str) -> Option<PathBuf> {
        parse_device_id(id)?;
        Some(self.peers_dir().join(format!("{id}.toml")))
    }

    /// Lists all paired devices, merging legacy `meridian-stream` `pcs/` and
    /// `devices/` entries that are not yet stored under `peers/`.
    pub fn list(&self) -> Vec<PairedDevice> {
        let mut by_id: BTreeMap<String, PairedDevice> = BTreeMap::new();
        self.load_peers_into(&mut by_id);
        self.merge_legacy_into(&mut by_id);
        let mut devices: Vec<PairedDevice> = by_id.into_values().collect();
        devices.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        devices
    }

    /// Looks up a paired device by its 64-character hex ID.
    pub fn get(&self, id: &str) -> Option<PairedDevice> {
        let key = parse_device_id(id)?;
        if let Some(device) = self.read_peer_file(id) {
            return Some(device);
        }
        self.read_legacy_device(id, key)
    }

    /// Looks up a paired device by its pinned 32-byte static public key.
    pub fn get_by_public_key(&self, public_key: &[u8; 32]) -> Option<PairedDevice> {
        self.get(&device_id_for_key(public_key))
    }

    /// Persists `device` atomically with `0600` file permissions inside `0700`
    /// folders.
    ///
    /// # Errors
    /// When the directory or file cannot be written.
    pub fn save(&self, device: &PairedDevice) -> io::Result<()> {
        let clean = device.sanitized();
        let Some(path) = self.peer_file(&clean.id) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid paired device id",
            ));
        };
        make_private_directory(&self.root)?;
        make_private_directory(&self.peers_dir())?;
        let stored = StoredDevice::from(&clean);
        let encoded = toml::to_string_pretty(&stored).map_err(io::Error::other)?;
        meridian_files::write_whole(
            &path,
            encoded.as_bytes(),
            meridian_files::WriteOptions::PRIVATE_SYNCED,
        )
    }

    /// Inserts a newly paired peer with conservative defaults or updates an
    /// existing peer's metadata and addresses without relaxing its policies.
    ///
    /// # Errors
    /// When the trust store cannot be written.
    pub fn upsert_paired(
        &self,
        public_key: [u8; 32],
        name: &str,
        kind: DeviceKind,
        address: Option<&str>,
        now_secs: u64,
    ) -> io::Result<PairedDevice> {
        let id = device_id_for_key(&public_key);
        let mut device = match self.get(&id) {
            Some(mut existing) => {
                let cleaned = clean_name(name);
                if !cleaned.is_empty() {
                    existing.name = cleaned;
                }
                existing.kind = kind;
                existing
            }
            None => PairedDevice::new(public_key, name, kind),
        };
        if let Some(addr) = address {
            device.record_address(addr);
        }
        if now_secs > device.last_seen {
            device.last_seen = now_secs;
        }
        self.save(&device)?;
        Ok(device)
    }

    /// Updates last-seen metadata and observed addresses for an already paired
    /// peer; returns `Ok(None)` if the peer is not paired.
    ///
    /// # Errors
    /// When saving the updated record fails.
    pub fn touch_seen(
        &self,
        id: &str,
        name: Option<&str>,
        kind: Option<DeviceKind>,
        address: Option<&str>,
        now_secs: u64,
    ) -> io::Result<Option<PairedDevice>> {
        let Some(mut device) = self.get(id) else {
            return Ok(None);
        };
        if let Some(name) = name {
            let cleaned = clean_name(name);
            if !cleaned.is_empty() {
                device.name = cleaned;
            }
        }
        if let Some(kind) = kind {
            device.kind = kind;
        }
        if let Some(addr) = address {
            device.record_address(addr);
        }
        if now_secs > device.last_seen {
            device.last_seen = now_secs;
        }
        self.save(&device)?;
        Ok(Some(device))
    }

    /// Removes a paired device from the unified store and any legacy
    /// `meridian-stream` list files.
    ///
    /// # Errors
    /// When removing an existing file fails.
    pub fn forget(&self, id: &str) -> io::Result<bool> {
        let Some(peer_path) = self.peer_file(id) else {
            return Ok(false);
        };
        let mut removed = false;
        for candidate in [
            peer_path,
            crate::file_of(&self.root, List::Pcs, id),
            crate::file_of(&self.root, List::Devices, id),
        ] {
            match fs::remove_file(&candidate) {
                Ok(()) => removed = true,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(removed)
    }

    fn read_peer_file(&self, id: &str) -> Option<PairedDevice> {
        let path = self.peer_file(id)?;
        let raw = meridian_files::read_text_bounded(&path, MAX_PAIRED_BYTES).ok()?;
        let stored: StoredDevice = toml::from_str(&raw).ok()?;
        stored.into_paired(id)
    }

    fn read_legacy_device(&self, id: &str, key: [u8; 32]) -> Option<PairedDevice> {
        let pc = Machine::read(crate::file_of(&self.root, List::Pcs, id));
        let dev = Machine::read(crate::file_of(&self.root, List::Devices, id));
        if pc.is_none() && dev.is_none() {
            return None;
        }
        let name = pc
            .as_ref()
            .filter(|machine| !machine.name.is_empty())
            .or(dev.as_ref())
            .map(|machine| machine.name.as_str())
            .unwrap_or_default();
        let mut device = PairedDevice::new(key, name, DeviceKind::Desktop);
        device.allow_streaming = dev.is_some();
        if let Some(pc) = pc {
            device.record_address(&pc.address);
            device.stream_size = pc.size;
            device.stream_millihertz = pc.millihertz;
            device.stream_quality = pc.quality;
            device.stream_qualities = pc.qualities;
        }
        if let Some(dev) = dev {
            device.record_address(&dev.address);
        }
        Some(device)
    }

    fn load_peers_into(&self, out: &mut BTreeMap<String, PairedDevice>) {
        let Ok(entries) = fs::read_dir(self.peers_dir()) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            if out.len() >= MAX_PAIRED_DEVICES {
                break;
            }
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Some(id) = name.strip_suffix(".toml") else {
                continue;
            };
            if let Some(device) = self.read_peer_file(id) {
                out.insert(device.id.clone(), device);
            }
        }
    }

    fn merge_legacy_into(&self, out: &mut BTreeMap<String, PairedDevice>) {
        let mut legacy_ids = HashSet::new();
        for list in [List::Pcs, List::Devices] {
            let Ok(entries) = fs::read_dir(self.root.join(list.directory())) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                let file_name = entry.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                if parse_device_id(name).is_some() {
                    legacy_ids.insert(name.to_owned());
                }
            }
        }
        for id in legacy_ids {
            if out.len() >= MAX_PAIRED_DEVICES {
                break;
            }
            if out.contains_key(&id) {
                continue;
            }
            if let Some(key) = parse_device_id(&id)
                && let Some(device) = self.read_legacy_device(&id, key)
            {
                out.insert(id, device);
            }
        }
    }
}
