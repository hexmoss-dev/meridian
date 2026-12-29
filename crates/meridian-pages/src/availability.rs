//! Installed-component availability for optional Settings pages and shell
//! surfaces. Checks installed presence (executables on `PATH`, systemd unit
//! files, activatable or owned D-Bus names, and kernel sysfs capabilities) so
//! a stopped daemon or powered-off radio does not make pages vanish.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use zbus::{Connection, OwnedObjectPath, OwnedVariant, fdo::DBusProxy};

use crate::{Needs, Page, page};

pub const STREAM_PROGRAM: &str = "meridian-stream";
pub const STREAM_UNIT: &str = "meridian-stream.service";
pub const BLUEZ_SERVICE: &str = "org.bluez";
pub const BLUEZ_UNIT: &str = "bluetooth.service";
pub const NM_SERVICE: &str = "org.freedesktop.NetworkManager";
pub const NM_UNIT: &str = "NetworkManager.service";

const BLUEZ_DBUS_SERVICE_FILE: &str = "org.bluez.service";
const NM_DBUS_SERVICE_FILE: &str = "org.freedesktop.NetworkManager.service";
const BLUEZ_ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_DEVICE_INTERFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_DEVICE_TYPE_WIFI: u32 = 2;

const SYSTEM_UNIT_DIRS: &[&str] = &[
    "/etc/systemd/system",
    "/run/systemd/system",
    "/usr/local/lib/systemd/system",
    "/usr/lib/systemd/system",
    "/lib/systemd/system",
];

const DBUS_SYSTEM_SERVICE_DIRS: &[&str] = &[
    "/etc/dbus-1/system-services",
    "/usr/local/share/dbus-1/system-services",
    "/usr/share/dbus-1/system-services",
];

const USER_SYSTEM_UNIT_DIRS: &[&str] = &[
    "/etc/systemd/user",
    "/run/systemd/user",
    "/usr/local/lib/systemd/user",
    "/usr/lib/systemd/user",
    "/lib/systemd/user",
];

const SYS_BLUETOOTH: &str = "/sys/class/bluetooth";
const SYS_NET: &str = "/sys/class/net";

/// Observed installation and hardware signals used to compute [`Availability`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Probe {
    pub stream_binary: bool,
    pub stream_unit: bool,
    pub bluez_bus_activatable: bool,
    pub bluez_bus_owned: bool,
    pub bluez_unit: bool,
    pub bluetooth_adapter: bool,
    pub nm_bus_activatable: bool,
    pub nm_bus_owned: bool,
    pub nm_unit: bool,
    pub wireless_interface: bool,
}

impl Probe {
    /// Synchronous filesystem-only probe (executables on `PATH`, systemd unit
    /// files, D-Bus system service files, and kernel sysfs classes) without
    /// waiting on D-Bus.
    pub fn local() -> Self {
        Self {
            stream_binary: meridian_desktop::entry::find_program(STREAM_PROGRAM).is_some(),
            stream_unit: unit_exists(&user_unit_dirs(), STREAM_UNIT),
            bluez_bus_activatable: unit_exists(DBUS_SYSTEM_SERVICE_DIRS, BLUEZ_DBUS_SERVICE_FILE),
            bluez_bus_owned: false,
            bluez_unit: unit_exists(SYSTEM_UNIT_DIRS, BLUEZ_UNIT),
            bluetooth_adapter: has_bluetooth_adapter_in(Path::new(SYS_BLUETOOTH)),
            nm_bus_activatable: unit_exists(DBUS_SYSTEM_SERVICE_DIRS, NM_DBUS_SERVICE_FILE),
            nm_bus_owned: false,
            nm_unit: unit_exists(SYSTEM_UNIT_DIRS, NM_UNIT),
            wireless_interface: has_wireless_interface_in(Path::new(SYS_NET)),
        }
    }
}

/// Which optional Settings pages and Control Center features are available on
/// this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Availability {
    pub streaming: bool,
    pub bluetooth: bool,
    pub wifi: bool,
}

impl Availability {
    pub const fn all() -> Self {
        Self {
            streaming: true,
            bluetooth: true,
            wifi: true,
        }
    }

    pub const fn none() -> Self {
        Self {
            streaming: false,
            bluetooth: false,
            wifi: false,
        }
    }

    /// Combines two availability snapshots, preserving any capability confirmed
    /// by either.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        Self {
            streaming: self.streaming || other.streaming,
            bluetooth: self.bluetooth || other.bluetooth,
            wifi: self.wifi || other.wifi,
        }
    }

    /// Resolves availability from probed installation and capability signals.
    pub const fn from_probe(probe: &Probe) -> Self {
        let streaming = probe.stream_binary || probe.stream_unit;
        let bluez_installed =
            probe.bluez_bus_activatable || probe.bluez_bus_owned || probe.bluez_unit;
        let bluetooth = bluez_installed && probe.bluetooth_adapter;
        let nm_installed = probe.nm_bus_activatable || probe.nm_bus_owned || probe.nm_unit;
        let wifi = nm_installed && probe.wireless_interface;
        Self {
            streaming,
            bluetooth,
            wifi,
        }
    }

    /// Synchronous filesystem-only probe (executables on `PATH`, systemd unit
    /// files, D-Bus system service files, and kernel sysfs classes) without
    /// waiting on D-Bus.
    pub fn local() -> Self {
        Self::from_probe(&Probe::local())
    }

    /// Whether a system D-Bus probe can still discover an additional optional
    /// capability beyond what local filesystem checks already confirmed.
    pub const fn needs_bus_probe(self) -> bool {
        !self.bluetooth || !self.wifi
    }

    /// Completes a locally collected [`Probe`] with system D-Bus
    /// `ListActivatableNames`, `ListNames`, and adapter/device checks for any
    /// capability not already confirmed locally.
    pub async fn detect_with(mut probe: Probe, system_bus: Option<&Connection>) -> Self {
        let initial = Self::from_probe(&probe);
        if !initial.needs_bus_probe() {
            return initial;
        }
        if let Some(bus) = system_bus {
            let (activatable, owned) = bus_names(bus).await;
            probe.bluez_bus_activatable |= activatable.contains(BLUEZ_SERVICE);
            probe.bluez_bus_owned |= owned.contains(BLUEZ_SERVICE);
            probe.nm_bus_activatable |= activatable.contains(NM_SERVICE);
            probe.nm_bus_owned |= owned.contains(NM_SERVICE);
            if probe.bluez_bus_owned && !probe.bluetooth_adapter {
                probe.bluetooth_adapter = bluez_has_adapter(bus).await;
            }
            if probe.nm_bus_owned && !probe.wireless_interface {
                probe.wireless_interface = nm_has_wireless(bus).await;
            }
        }
        Self::from_probe(&probe)
    }

    /// Full asynchronous probe combining off-thread filesystem checks with
    /// system D-Bus `ListActivatableNames` and `ListNames`.
    pub async fn detect(system_bus: Option<&Connection>) -> Self {
        let probe = meridian_loop::off_thread(Probe::local)
            .await
            .unwrap_or_default();
        Self::detect_with(probe, system_bus).await
    }

    /// Whether a page with requirement `needs` should be listed.
    pub const fn supports(&self, needs: Needs, has_modem: bool) -> bool {
        match needs {
            Needs::Nothing => true,
            Needs::Modem => has_modem,
            Needs::Streaming => self.streaming,
            Needs::Bluetooth => self.bluetooth,
            Needs::Wifi => self.wifi,
        }
    }

    /// Whether `page` should be listed in sidebars and search indexes.
    pub fn lists_page(&self, page: &Page, has_modem: bool) -> bool {
        self.supports(page.needs(), has_modem)
    }

    /// Whether subpage `subpage_id` on `page` should be listed in navigation
    /// and search indexes.
    pub fn lists_subpage(&self, page: &Page, subpage_id: &str, has_modem: bool) -> bool {
        self.lists_page(page, has_modem) && self.supports(page.subpage_needs(subpage_id), has_modem)
    }

    /// Whether a resolved navigation `target` is available on this machine.
    pub fn lists_target(&self, target: crate::Target, has_modem: bool) -> bool {
        let Some(found) = page(target.page) else {
            return true;
        };
        match target.subpage {
            Some(sub_id) => self.lists_subpage(found, sub_id, has_modem),
            None => self.lists_page(found, has_modem),
        }
    }

    /// Whether the page, subpage path, or legacy alias named `name` should be
    /// listed in sidebars and search indexes.
    pub fn lists_name(&self, name: &str, has_modem: bool) -> bool {
        crate::resolve(name).is_none_or(|target| self.lists_target(target, has_modem))
    }
}

/// Whether `meridian-stream` is installed (executable on `PATH` or systemd
/// user unit present).
pub fn streaming_installed() -> bool {
    meridian_desktop::entry::find_program(STREAM_PROGRAM).is_some()
        || unit_exists(&user_unit_dirs(), STREAM_UNIT)
}

fn user_unit_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![meridian_dirs::config_home().join("systemd/user")];
    if let Some(runtime) = meridian_dirs::runtime_dir() {
        dirs.push(runtime.join("systemd/user"));
    }
    for folder in meridian_dirs::data_folders() {
        dirs.push(folder.join("systemd/user"));
    }
    for fixed in USER_SYSTEM_UNIT_DIRS {
        let path = PathBuf::from(fixed);
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    dirs
}

fn unit_exists<P: AsRef<Path>>(dirs: &[P], unit: &str) -> bool {
    dirs.iter().any(|dir| dir.as_ref().join(unit).is_file())
}

fn has_bluetooth_adapter_in(sys_bluetooth: &Path) -> bool {
    let Ok(entries) = fs::read_dir(sys_bluetooth) else {
        return false;
    };
    entries.flatten().next().is_some()
}

fn has_wireless_interface_in(sys_net: &Path) -> bool {
    let Ok(entries) = fs::read_dir(sys_net) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let iface = entry.path();
        iface.join("wireless").exists() || iface.join("phy80211").exists()
    })
}

async fn bus_names(bus: &Connection) -> (HashSet<String>, HashSet<String>) {
    let Ok(proxy) = DBusProxy::new(bus).await else {
        return (HashSet::new(), HashSet::new());
    };
    let activatable = proxy
        .list_activatable_names()
        .await
        .map(|names| names.into_iter().map(|name| name.to_string()).collect())
        .unwrap_or_default();
    let owned = proxy
        .list_names()
        .await
        .map(|names| names.into_iter().map(|name| name.to_string()).collect())
        .unwrap_or_default();
    (activatable, owned)
}

async fn bluez_has_adapter(bus: &Connection) -> bool {
    let Ok(reply) = bus
        .call_method(
            Some(BLUEZ_SERVICE),
            "/",
            Some(meridian_loop::bus::OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await
    else {
        return false;
    };
    let Ok((objects,)) = reply.body().deserialize::<(meridian_loop::bus::Objects,)>() else {
        return false;
    };
    objects_have_bluez_adapter(&objects)
}

fn objects_have_bluez_adapter(objects: &meridian_loop::bus::Objects) -> bool {
    objects
        .values()
        .any(|interfaces| interfaces.contains_key(BLUEZ_ADAPTER_INTERFACE))
}

async fn nm_has_wireless(bus: &Connection) -> bool {
    let Ok(reply) = bus
        .call_method(
            Some(NM_SERVICE),
            NM_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(NM_SERVICE, "Devices"),
        )
        .await
    else {
        return false;
    };
    let Ok(devices) = reply.body().deserialize::<OwnedVariant>() else {
        return false;
    };
    let Ok(paths) = Vec::<OwnedObjectPath>::try_from(devices) else {
        return false;
    };
    for path in paths {
        let Ok(reply) = bus
            .call_method(
                Some(NM_SERVICE),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(NM_DEVICE_INTERFACE, "DeviceType"),
            )
            .await
        else {
            continue;
        };
        let Ok(kind) = reply.body().deserialize::<OwnedVariant>() else {
            continue;
        };
        if u32::try_from(kind).ok() == Some(NM_DEVICE_TYPE_WIFI) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
