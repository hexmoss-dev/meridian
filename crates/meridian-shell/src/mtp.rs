//! Optional MTP removable device watcher backed by the
//! `io.github.meridian_de.Spiral.Vfs1` session service, allowing plugged-in
//! phones, tablets, and cameras to appear in the dock alongside `UDisks2`
//! drives.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    pin::pin,
    rc::{Rc, Weak},
};

use futures_util::StreamExt;
use meridian_loop::bus;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zbus::zvariant::{ObjectPath, Type};

pub const BUS_NAME: &str = "io.github.meridian_de.Spiral.Vfs1";
pub const OBJECT_PATH: &str = "/io/github/meridian_de/Spiral/Vfs1";
pub const MANAGER_INTERFACE: &str = "io.github.meridian_de.Spiral.Vfs1.Manager";
pub const DEVICE_BUSY_ERROR: &str = "io.github.meridian_de.Spiral.Vfs1.Error.DeviceBusy";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct MountInfo {
    pub id: String,
    pub uri: String,
    pub mount_path: String,
    pub display_name: String,
    pub icon_name: String,
    pub protocol_tag: String,
    pub is_removable: bool,
    pub can_copy_range: bool,
    pub has_random_write: bool,
    pub has_xattrs: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DiscoveredEntry {
    pub id: String,
    pub uri: String,
    pub display_name: String,
    pub icon_name: String,
    pub protocol_tag: String,
    pub is_removable: bool,
    pub bus_device: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MtpError {
    #[error("{0}")]
    Busy(String),
    #[error("{0}")]
    Call(String),
}

fn is_busy_error_name(name: &str) -> bool {
    name == DEVICE_BUSY_ERROR || name.rsplit('.').next() == Some("DeviceBusy")
}

impl MtpError {
    fn from_zbus(error: zbus::Error) -> Self {
        match error {
            zbus::Error::MethodError(name, detail, _) => {
                let message = detail.unwrap_or_else(|| name.to_string());
                if is_busy_error_name(name.as_str())
                    || message.to_ascii_lowercase().contains("busy")
                {
                    Self::Busy(message)
                } else {
                    Self::Call(message)
                }
            }
            other => {
                let message = other.to_string();
                if message.to_ascii_lowercase().contains("busy") {
                    Self::Busy(message)
                } else {
                    Self::Call(message)
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MtpState {
    Mounted {
        mount_id: String,
        mount_path: PathBuf,
    },
    Discovered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MtpDevice {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub icon_name: String,
    pub state: MtpState,
}

impl MtpDevice {
    pub fn is_mounted(&self) -> bool {
        matches!(self.state, MtpState::Mounted { .. })
    }

    pub fn mount_path(&self) -> Option<&Path> {
        match &self.state {
            MtpState::Mounted { mount_path, .. } => Some(mount_path.as_path()),
            MtpState::Discovered => None,
        }
    }

    pub fn mount_id(&self) -> Option<&str> {
        match &self.state {
            MtpState::Mounted { mount_id, .. } => Some(mount_id.as_str()),
            MtpState::Discovered => None,
        }
    }
}

fn uri_scheme(uri: &str) -> Option<&str> {
    uri.split_once("://").map(|(scheme, _)| scheme)
}

fn is_network_scheme(uri: &str) -> bool {
    uri_scheme(uri).is_some_and(|scheme| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "smb" | "sftp" | "ssh" | "dav" | "davs" | "nfs"
        )
    })
}

fn is_mtp_mount(mount: &MountInfo) -> bool {
    if uri_scheme(&mount.uri).is_some_and(|scheme| scheme.eq_ignore_ascii_case("mtp")) {
        return true;
    }
    mount.is_removable && !is_network_scheme(&mount.uri)
}

fn is_mtp_discovered(entry: &DiscoveredEntry) -> bool {
    entry.is_removable && !is_network_scheme(&entry.uri)
}

fn normalize_uri(uri: &str) -> String {
    if let Ok(parsed) = url::Url::parse(uri) {
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let path = parsed.path().trim_end_matches('/');
        return format!("{}://{host}{path}", parsed.scheme().to_ascii_lowercase());
    }
    uri.trim_end_matches('/').to_ascii_lowercase()
}

fn stable_device_id(id: &str, uri: &str) -> String {
    if id.is_empty() {
        normalize_uri(uri)
    } else {
        id.to_owned()
    }
}

fn discovered_display_name<'a>(
    mount: &MountInfo,
    normalized_uri: &str,
    discovered: &'a [DiscoveredEntry],
) -> Option<&'a str> {
    discovered
        .iter()
        .filter(|entry| is_mtp_discovered(entry) && !entry.display_name.is_empty())
        .find(|entry| {
            (!mount.id.is_empty() && !entry.id.is_empty() && entry.id == mount.id)
                || normalize_uri(&entry.uri) == normalized_uri
        })
        .map(|entry| entry.display_name.as_str())
}

/// Merges mounted MTP entries and unmounted removable discovered entries,
/// excluding network shares and deduplicating mounted devices.
pub fn merge_devices(mounts: &[MountInfo], discovered: &[DiscoveredEntry]) -> Vec<MtpDevice> {
    let mut devices = Vec::new();
    let mut mounted_ids: HashSet<&str> = HashSet::new();
    let mut mounted_uris: HashSet<String> = HashSet::new();

    for mount in mounts.iter().filter(|mount| is_mtp_mount(mount)) {
        if !mount.id.is_empty() {
            mounted_ids.insert(mount.id.as_str());
        }
        let normalized_uri = normalize_uri(&mount.uri);
        let name = discovered_display_name(mount, &normalized_uri, discovered)
            .map(str::to_owned)
            .or_else(|| (!mount.display_name.is_empty()).then(|| mount.display_name.clone()))
            .unwrap_or_else(|| mount.uri.clone());
        mounted_uris.insert(normalized_uri);
        devices.push(MtpDevice {
            id: stable_device_id(&mount.id, &mount.uri),
            uri: mount.uri.clone(),
            name,
            icon_name: mount.icon_name.clone(),
            state: MtpState::Mounted {
                mount_id: mount.id.clone(),
                mount_path: PathBuf::from(&mount.mount_path),
            },
        });
    }

    for entry in discovered.iter().filter(|entry| is_mtp_discovered(entry)) {
        let already_mounted = (!entry.id.is_empty() && mounted_ids.contains(entry.id.as_str()))
            || mounted_uris.contains(&normalize_uri(&entry.uri));
        if already_mounted {
            continue;
        }
        let name = if entry.display_name.is_empty() {
            entry.uri.clone()
        } else {
            entry.display_name.clone()
        };
        devices.push(MtpDevice {
            id: stable_device_id(&entry.id, &entry.uri),
            uri: entry.uri.clone(),
            name,
            icon_name: entry.icon_name.clone(),
            state: MtpState::Discovered,
        });
    }

    devices
}

type Changed = Rc<dyn Fn()>;

/// Live MTP devices reported by `io.github.meridian_de.Spiral.Vfs1` when present.
pub struct Mtp {
    devices: RefCell<Vec<MtpDevice>>,
    followers: RefCell<Vec<(u64, Changed)>>,
    next: Cell<u64>,
    following: RefCell<Option<meridian_loop::Task>>,
}

impl Mtp {
    pub fn follow() -> Rc<Self> {
        let mtp = Rc::new(Self {
            devices: RefCell::default(),
            followers: RefCell::default(),
            next: Cell::new(0),
            following: RefCell::default(),
        });
        let weak = Rc::downgrade(&mtp);
        let following = meridian_loop::Task::start(watch_daemon(weak));
        mtp.following.replace(Some(following));
        mtp
    }

    #[cfg(test)]
    fn detached() -> Rc<Self> {
        Rc::new(Self {
            devices: RefCell::default(),
            followers: RefCell::default(),
            next: Cell::new(0),
            following: RefCell::default(),
        })
    }

    pub fn connect(&self, changed: impl Fn() + 'static) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        self.followers.borrow_mut().push((id, Rc::new(changed)));
        id
    }

    pub fn disconnect(&self, id: u64) {
        self.followers
            .borrow_mut()
            .retain(|(known, _)| *known != id);
    }

    pub fn devices(&self) -> Vec<MtpDevice> {
        self.devices.borrow().clone()
    }

    pub fn find(&self, id: &str) -> Option<MtpDevice> {
        self.devices
            .borrow()
            .iter()
            .find(|device| device.id == id)
            .cloned()
    }

    fn apply_snapshot(&self, mounts: &[MountInfo], discovered: &[DiscoveredEntry]) {
        self.set_devices(merge_devices(mounts, discovered));
    }

    fn handle_owner_lost(&self) {
        self.set_devices(Vec::new());
    }

    fn set_devices(&self, next: Vec<MtpDevice>) {
        if *self.devices.borrow() == next {
            return;
        }
        self.devices.replace(next);
        let followers: Vec<Changed> = self
            .followers
            .borrow()
            .iter()
            .map(|(_, changed)| Rc::clone(changed))
            .collect();
        for changed in followers {
            changed();
        }
    }
}

enum DaemonEvent {
    Owner(Option<String>),
    Signal,
}

async fn watch_daemon(weak: Weak<Mtp>) {
    let Ok(connection) = bus::session().await else {
        tracing::debug!("MTP watcher cannot connect to session bus");
        return;
    };
    let Ok(owners) = bus::owners(&connection, BUS_NAME).await else {
        tracing::debug!("MTP watcher cannot follow {BUS_NAME} owner");
        return;
    };
    let Ok(signals) = bus::signals(
        &connection,
        (Some(BUS_NAME), OBJECT_PATH, MANAGER_INTERFACE),
        None,
    )
    .await
    else {
        tracing::debug!("MTP watcher cannot subscribe to {MANAGER_INTERFACE} signals");
        return;
    };
    let owner_events = pin!(owners.map(DaemonEvent::Owner));
    let signal_events = pin!(signals.filter_map(|message| {
        let relevant = matches!(
            message
                .header()
                .member()
                .map(zbus::names::MemberName::as_str),
            Some("Changed" | "MountLost" | "DiscoveryChanged")
        );
        std::future::ready(relevant.then_some(DaemonEvent::Signal))
    }));
    let mut events = futures_util::stream::select(owner_events, signal_events);
    let mut owned = false;
    while let Some(event) = events.next().await {
        let Some(mtp) = weak.upgrade() else {
            return;
        };
        match event {
            DaemonEvent::Owner(Some(_)) => {
                owned = true;
                refresh_from_daemon(&connection, &mtp).await;
            }
            DaemonEvent::Owner(None) => {
                owned = false;
                mtp.handle_owner_lost();
            }
            DaemonEvent::Signal if owned => {
                refresh_from_daemon(&connection, &mtp).await;
            }
            DaemonEvent::Signal => {}
        }
    }
}

async fn refresh_from_daemon(connection: &zbus::Connection, mtp: &Mtp) {
    let Ok((mounts, discovered)) = fetch_state(connection).await else {
        tracing::debug!("MTP state query skipped while {BUS_NAME} is unavailable");
        return;
    };
    mtp.apply_snapshot(&mounts, &discovered);
}

async fn fetch_state(
    connection: &zbus::Connection,
) -> zbus::Result<(Vec<MountInfo>, Vec<DiscoveredEntry>)> {
    let mounts: Vec<MountInfo> = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(MANAGER_INTERFACE),
            "ListMounts",
            &(),
        )
        .await?
        .body()
        .deserialize()?;
    let discovered: Vec<DiscoveredEntry> = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(MANAGER_INTERFACE),
            "ListDiscovered",
            &(),
        )
        .await?
        .body()
        .deserialize()?;
    Ok((mounts, discovered))
}

/// Mounts an MTP URI via `Vfs1.Manager.Mount` using `"/"` as the non-interactive prompt path.
pub async fn mount(uri: &str) -> Result<MountInfo, MtpError> {
    let connection = bus::session().await.map_err(MtpError::from_zbus)?;
    let options: BTreeMap<String, String> = BTreeMap::new();
    let prompt_path = ObjectPath::from_static_str_unchecked("/");
    connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(MANAGER_INTERFACE),
            "Mount",
            &(uri, options, prompt_path),
        )
        .await
        .map_err(MtpError::from_zbus)?
        .body()
        .deserialize()
        .map_err(MtpError::from_zbus)
}

/// Unmounts an active MTP mount via `Vfs1.Manager.Unmount`.
pub async fn unmount(mount_id: &str, force: bool) -> Result<(), MtpError> {
    let connection = bus::session().await.map_err(MtpError::from_zbus)?;
    connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(MANAGER_INTERFACE),
            "Unmount",
            &(mount_id, force),
        )
        .await
        .map_err(MtpError::from_zbus)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use zbus::zvariant::{LE, serialized::Context, to_bytes};

    use super::*;

    fn sample_mount(id: &str, uri: &str, is_removable: bool) -> MountInfo {
        MountInfo {
            id: id.to_owned(),
            uri: uri.to_owned(),
            mount_path: format!("/run/user/1000/spiral-vfs/{id}"),
            display_name: "Pixel 8".to_owned(),
            icon_name: "phone-symbolic".to_owned(),
            protocol_tag: if is_removable { "MTP" } else { "SMB" }.to_owned(),
            is_removable,
            can_copy_range: false,
            has_random_write: false,
            has_xattrs: false,
        }
    }

    fn sample_discovered(id: &str, uri: &str, is_removable: bool) -> DiscoveredEntry {
        DiscoveredEntry {
            id: id.to_owned(),
            uri: uri.to_owned(),
            display_name: "Pixel 8".to_owned(),
            icon_name: "phone-symbolic".to_owned(),
            protocol_tag: if is_removable { "MTP" } else { "SMB" }.to_owned(),
            is_removable,
            bus_device: "001:002".to_owned(),
        }
    }

    #[test]
    fn wire_dtos_roundtrip_in_dbus_format_with_expected_signatures() {
        assert_eq!(MountInfo::SIGNATURE.to_string(), "(ssssssbbbb)");
        assert_eq!(DiscoveredEntry::SIGNATURE.to_string(), "(sssssbs)");

        let context = Context::new_dbus(LE, 0);
        let mount = sample_mount("abcd1234", "mtp://usb-001-002/", true);
        let encoded = to_bytes(context, &mount).expect("encode MountInfo");
        let (decoded, _): (MountInfo, usize) = encoded.deserialize().expect("decode MountInfo");
        assert_eq!(decoded, mount);

        let discovered = sample_discovered("abcd1234", "mtp://usb-001-002/", true);
        let encoded = to_bytes(context, &discovered).expect("encode DiscoveredEntry");
        let (decoded, _): (DiscoveredEntry, usize) =
            encoded.deserialize().expect("decode DiscoveredEntry");
        assert_eq!(decoded, discovered);
    }

    #[test]
    fn merge_devices_includes_mtp_excludes_network_and_deduplicates() {
        let mounts = vec![
            sample_mount("mtp-1", "mtp://pixel-serial/", true),
            sample_mount("smb-1", "smb://nas.local/media", false),
            sample_mount("sftp-1", "sftp://box.local/", false),
            sample_mount("dav-1", "davs://cloud.local/", false),
            sample_mount("nfs-1", "nfs://server.local/export", false),
        ];
        let discovered = vec![
            sample_discovered("mtp-1", "mtp://pixel-serial/", true),
            sample_discovered("other-id", "MTP://PIXEL-SERIAL", true),
            sample_discovered("mtp-2", "mtp://usb-001-009/", true),
            sample_discovered("mdns-smb", "smb://nas.local/", false),
            sample_discovered("mdns-sftp", "sftp://box.local/", false),
            sample_discovered("mdns-dav", "dav://web.local/", false),
            sample_discovered("mdns-nfs", "nfs://files.local/", false),
        ];

        let merged = merge_devices(&mounts, &discovered);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "mtp-1");
        assert!(merged[0].is_mounted());
        assert_eq!(
            merged[0].mount_path(),
            Some(Path::new("/run/user/1000/spiral-vfs/mtp-1"))
        );
        assert_eq!(merged[0].mount_id(), Some("mtp-1"));

        assert_eq!(merged[1].id, "mtp-2");
        assert!(!merged[1].is_mounted());
        assert_eq!(merged[1].mount_path(), None);
        assert_eq!(merged[1].mount_id(), None);
    }

    #[test]
    fn owner_disappearance_clears_mtp_devices_and_notifies_followers() {
        let mtp = Mtp::detached();
        let notifications = Rc::new(Cell::new(0usize));
        let counter = Rc::clone(&notifications);
        let id = mtp.connect(move || counter.set(counter.get() + 1));

        let discovered = vec![sample_discovered("mtp-1", "mtp://usb-001-002/", true)];
        mtp.apply_snapshot(&[], &discovered);
        assert_eq!(mtp.devices().len(), 1);
        assert_eq!(notifications.get(), 1);

        // Identical snapshot does not spuriously notify.
        mtp.apply_snapshot(&[], &discovered);
        assert_eq!(notifications.get(), 1);

        // Owner disappearing clears all MTP devices cleanly and notifies once.
        mtp.handle_owner_lost();
        assert_eq!(mtp.devices(), Vec::new());
        assert_eq!(notifications.get(), 2);

        // Repeated owner loss when already empty does not notify again.
        mtp.handle_owner_lost();
        assert_eq!(notifications.get(), 2);

        mtp.disconnect(id);
    }

    #[test]
    fn merge_devices_prefers_discovered_display_name_for_mounted_device() {
        let mut raw_mount = sample_mount("mtp-1", "mtp://usb-001-002/", true);
        raw_mount.display_name = "usb-001-002".to_owned();

        let mut uri_only_mount = sample_mount("mtp-2", "mtp://usb-001-003/", true);
        uri_only_mount.display_name = "usb-001-003".to_owned();

        let mut fallback_mount = sample_mount("mtp-3", "mtp://usb-001-004/", true);
        fallback_mount.display_name = "Camera".to_owned();

        let mut friendly_by_id = sample_discovered("mtp-1", "mtp://usb-001-002/", true);
        friendly_by_id.display_name = "Google Pixel 8".to_owned();

        let mut friendly_by_uri = sample_discovered("other-id", "MTP://USB-001-003", true);
        friendly_by_uri.display_name = "Galaxy Tab".to_owned();

        let mut empty_name = sample_discovered("mtp-3", "mtp://usb-001-004/", true);
        empty_name.display_name = String::new();

        let merged = merge_devices(
            &[raw_mount, uri_only_mount, fallback_mount],
            &[friendly_by_id, friendly_by_uri, empty_name],
        );

        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].name, "Google Pixel 8");
        assert_eq!(merged[1].name, "Galaxy Tab");
        assert_eq!(merged[2].name, "Camera");
    }

    #[test]
    fn mtp_error_matches_explicit_device_busy_names_before_message_fallback() {
        let dummy_msg = zbus::Message::method_call("/io/github/meridian_de/Spiral/Vfs1", "Unmount")
            .expect("method call builder")
            .build(&())
            .expect("build dummy message");

        let method_err = |name: &str, detail: Option<&str>| {
            MtpError::from_zbus(zbus::Error::MethodError(
                zbus::names::OwnedErrorName::try_from(name).expect("valid error name"),
                detail.map(str::to_owned),
                dummy_msg.clone(),
            ))
        };

        assert_eq!(
            method_err(DEVICE_BUSY_ERROR, Some("Устройство занято")),
            MtpError::Busy("Устройство занято".to_owned())
        );
        assert_eq!(
            method_err(
                "org.freedesktop.UDisks2.Error.DeviceBusy",
                Some("target in use"),
            ),
            MtpError::Busy("target in use".to_owned())
        );
        assert_eq!(
            method_err(
                "org.freedesktop.DBus.Error.Failed",
                Some("fusermount3: Device or resource BUSY"),
            ),
            MtpError::Busy("fusermount3: Device or resource BUSY".to_owned())
        );
        assert_eq!(
            method_err(
                "org.freedesktop.DBus.Error.Failed",
                Some("permission denied"),
            ),
            MtpError::Call("permission denied".to_owned())
        );
    }
}
