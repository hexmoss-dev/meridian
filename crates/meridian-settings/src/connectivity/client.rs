//! Async session D-Bus client for `org.hexmoss.meridian.Connect`, systemd
//! unit control for `meridian-connect.service`, and off-thread `PairedStore`
//! persistence.

use std::{cell::RefCell, collections::HashMap, pin::pin};

use futures_util::{
    StreamExt,
    future::{Either, join, select, try_join},
};
use meridian_config::groups;
use meridian_locale::tr;
use meridian_loop::bus::{self, PROPERTIES, Properties, body, get};
use meridian_paired::{
    ClipboardPolicy, DeviceKind, FileSharePolicy, List, Machine, PairedStore, Quality, Size,
};
use meridian_toolkit::Sender;
use zbus::Connection;

use super::{
    Message,
    backend::{
        ClipboardState, ConfigPatch, ConnectAdapter, ConnectError, DiscoveredDevice, PairedDevice,
        PairingSession, ServiceSnapshot, StreamOption, TransportKind, UnitSyncResult,
        default_destination,
    },
};
use crate::{bus as settings_bus, config, streaming, window::Message as Shown};

pub const CONNECT_BUS: &str = "org.hexmoss.meridian.Connect";
pub const CONNECT_PATH: &str = "/org/hexmoss/meridian/Connect";
pub const CONNECT_INTERFACE: &str = "org.hexmoss.meridian.Connect";
pub const CONNECT_UNIT: &str = "meridian-connect.service";

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";

async fn call_connect(
    connection: &Connection,
    method: &str,
    args: &(impl serde::Serialize + zbus::DynamicType),
) -> zbus::Result<zbus::Message> {
    connection
        .call_method(
            Some(CONNECT_BUS),
            CONNECT_PATH,
            Some(CONNECT_INTERFACE),
            method,
            args,
        )
        .await
}

async fn call_systemd(
    connection: &Connection,
    method: &str,
    args: &(impl serde::Serialize + zbus::DynamicType),
) -> zbus::Result<zbus::Message> {
    connection
        .call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            Some(SYSTEMD_MANAGER),
            method,
            args,
        )
        .await
}

pub(crate) fn is_service_absent(error: &zbus::Error) -> bool {
    let Some(name) = bus::error_name(error) else {
        return false;
    };
    let name = name.as_str();
    name.ends_with("ServiceUnknown") || name.ends_with("NameHasNoOwner")
}

fn is_unit_unavailable(error: &zbus::Error) -> bool {
    if is_service_absent(error) {
        return true;
    }
    if bus::error_name(error).is_some_and(|name| {
        let name = name.as_str();
        name.ends_with("NoSuchUnit") || name.ends_with("FileNotFound")
    }) {
        return true;
    }
    bus::error_message(error).is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("no such file")
            || lower.contains("does not exist")
            || lower.contains("not found")
    })
}

pub(crate) fn classify_bus_error(error: &zbus::Error) -> ConnectError {
    if is_service_absent(error) {
        return ConnectError::ServiceUnavailable;
    }
    let detail = bus::error_message(error)
        .filter(|text| !text.trim().is_empty())
        .map_or_else(String::new, ToOwned::to_owned);
    ConnectError::Rejected(detail)
}

pub(crate) fn decode_paired_device(dict: &Properties) -> Option<PairedDevice> {
    let id: String = get(dict, "id")?;
    let name: String = get(dict, "name").unwrap_or_default();
    let kind_raw: String = get(dict, "kind").unwrap_or_default();
    let file_raw: String = get(dict, "file_sharing").unwrap_or_default();
    let clip_raw: String = get(dict, "clipboard").unwrap_or_default();
    let online: bool = get(dict, "online").unwrap_or(false);
    let transport_raw: String = get(dict, "transport").unwrap_or_default();
    Some(PairedDevice {
        id,
        name,
        kind: DeviceKind::parse(&kind_raw).unwrap_or_default(),
        lan_addresses: get(dict, "lan_addresses").unwrap_or_default(),
        tailscale_addresses: get(dict, "tailscale_addresses").unwrap_or_default(),
        last_seen: get(dict, "last_seen").unwrap_or(0),
        online,
        transport: TransportKind::from_wire(online, &transport_raw),
        file_sharing: FileSharePolicy::parse(&file_raw).unwrap_or_default(),
        clipboard: ClipboardPolicy::parse(&clip_raw).unwrap_or_default(),
        allow_streaming: get(dict, "allow_streaming").unwrap_or(false),
        stream_size: Size::Automatic,
        stream_millihertz: None,
        stream_quality: Quality::Automatic,
        stream_qualities: None,
    })
}

pub(crate) fn decode_discovered_device(dict: &Properties) -> Option<DiscoveredDevice> {
    let id: String = get(dict, "id")?;
    let address: String = get(dict, "address")?;
    let kind_raw: String = get(dict, "kind").unwrap_or_default();
    Some(DiscoveredDevice {
        id,
        name: get(dict, "name").unwrap_or_default(),
        kind: DeviceKind::parse(&kind_raw).unwrap_or_default(),
        address,
        port: get(dict, "port").unwrap_or(super::backend::DEFAULT_CONNECT_PORT),
        paired: get(dict, "paired").unwrap_or(false),
    })
}

pub(crate) fn decode_clipboard_state(dict: &Properties) -> ClipboardState {
    let last_sync_peer = get::<String>(dict, "last_sync_peer").filter(|s| !s.is_empty());
    let last_mime = get::<String>(dict, "last_mime").filter(|s| !s.is_empty());
    ClipboardState {
        locked: get(dict, "locked").unwrap_or(false),
        images_enabled: get(dict, "images_enabled").unwrap_or(true),
        max_mib: get(dict, "max_mib").unwrap_or(16),
        last_sync_peer,
        last_sync_at: get(dict, "last_sync_at").unwrap_or(0),
        last_mime,
    }
}

pub(crate) async fn fetch_paired_devices(
    connection: &Connection,
) -> zbus::Result<Vec<PairedDevice>> {
    let (paired_reply, online_reply) = try_join(
        call_connect(connection, "ListPairedDevices", &()),
        call_connect(connection, "ListOnlineDevices", &()),
    )
    .await?;
    let (paired_dicts,): (Vec<Properties>,) = paired_reply.body().deserialize()?;
    let (online_dicts,): (Vec<Properties>,) = online_reply.body().deserialize()?;
    let online_by_id: HashMap<String, PairedDevice> = online_dicts
        .iter()
        .filter_map(decode_paired_device)
        .map(|device| (device.id.clone(), device))
        .collect();
    let mut devices: Vec<PairedDevice> = paired_dicts
        .iter()
        .filter_map(decode_paired_device)
        .map(|mut device| {
            if let Some(online) = online_by_id.get(&device.id) {
                device.online = true;
                device.transport = online.transport;
            }
            device
        })
        .collect();
    devices.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(devices)
}

pub(crate) async fn fetch_discovered_devices(
    connection: &Connection,
) -> zbus::Result<Vec<DiscoveredDevice>> {
    let (dicts,): (Vec<Properties>,) = call_connect(connection, "ListDiscoveredDevices", &())
        .await?
        .body()
        .deserialize()?;
    Ok(dicts.iter().filter_map(decode_discovered_device).collect())
}

pub(crate) async fn fetch_clipboard_state(connection: &Connection) -> zbus::Result<ClipboardState> {
    let (dict,): (Properties,) = call_connect(connection, "ClipboardState", &())
        .await?
        .body()
        .deserialize()?;
    Ok(decode_clipboard_state(&dict))
}

pub(crate) async fn fetch_snapshot(connection: &Connection) -> zbus::Result<ServiceSnapshot> {
    let props_fut = bus::get_all(connection, CONNECT_BUS, CONNECT_PATH, CONNECT_INTERFACE);
    let addrs_fut = call_connect(connection, "LocalAddresses", &());
    let paired_fut = fetch_paired_devices(connection);
    let discovered_fut = fetch_discovered_devices(connection);
    let clip_fut = fetch_clipboard_state(connection);

    let (props_reply, addrs_reply) = try_join(props_fut, addrs_fut).await?;
    let ((paired_devices, discovered_devices), clipboard) =
        try_join(try_join(paired_fut, discovered_fut), clip_fut).await?;

    let (props,): (Properties,) = props_reply.body().deserialize()?;
    let (local_addresses,): (Vec<String>,) = addrs_reply.body().deserialize()?;
    Ok(ServiceSnapshot {
        enabled: get(&props, "Enabled").unwrap_or(false),
        device_id: get(&props, "DeviceId").unwrap_or_default(),
        device_name: get(&props, "DeviceName").unwrap_or_default(),
        local_addresses,
        paired_devices,
        discovered_devices,
        clipboard,
    })
}

pub(crate) async fn refresh_discovery(connection: &Connection) -> zbus::Result<()> {
    call_connect(connection, "RefreshDiscovery", &()).await?;
    Ok(())
}

pub(crate) async fn start_pairing(connection: &Connection) -> zbus::Result<PairingSession> {
    let (session_id, code, expires_at): (String, String, u64) =
        call_connect(connection, "StartPairing", &())
            .await?
            .body()
            .deserialize()?;
    Ok(PairingSession {
        session_id,
        code,
        expires_at,
    })
}

pub(crate) async fn accept_pairing_request(
    connection: &Connection,
    session_id: &str,
) -> zbus::Result<PairingSession> {
    let (session_id, code, expires_at): (String, String, u64) =
        call_connect(connection, "AcceptPairingRequest", &(session_id,))
            .await?
            .body()
            .deserialize()?;
    Ok(PairingSession {
        session_id,
        code,
        expires_at,
    })
}

pub(crate) async fn pair_with_address(
    connection: &Connection,
    address: &str,
    port: u16,
    code: &str,
) -> zbus::Result<PairedDevice> {
    let (dict,): (Properties,) =
        call_connect(connection, "PairWithAddress", &(address, port, code))
            .await?
            .body()
            .deserialize()?;
    decode_paired_device(&dict)
        .ok_or_else(|| zbus::Error::Failure("invalid paired device reply".to_owned()))
}

pub(crate) async fn request_pairing(
    connection: &Connection,
    address: &str,
    port: u16,
) -> zbus::Result<String> {
    let (session_id,): (String,) = call_connect(connection, "RequestPairing", &(address, port))
        .await?
        .body()
        .deserialize()?;
    Ok(session_id)
}

pub(crate) async fn confirm_pairing(
    connection: &Connection,
    session_id: &str,
    code: &str,
) -> zbus::Result<PairedDevice> {
    let (dict,): (Properties,) = call_connect(connection, "ConfirmPairing", &(session_id, code))
        .await?
        .body()
        .deserialize()?;
    decode_paired_device(&dict)
        .ok_or_else(|| zbus::Error::Failure("invalid paired device reply".to_owned()))
}

pub(crate) async fn cancel_pairing(connection: &Connection, session_id: &str) -> zbus::Result<()> {
    call_connect(connection, "CancelPairing", &(session_id,)).await?;
    Ok(())
}

pub(crate) async fn set_device_policy(
    connection: &Connection,
    device_id: &str,
    file_sharing: FileSharePolicy,
    clipboard: ClipboardPolicy,
    allow_streaming: bool,
) -> zbus::Result<PairedDevice> {
    let (dict,): (Properties,) = call_connect(
        connection,
        "SetDevicePolicy",
        &(
            device_id,
            file_sharing.as_str(),
            clipboard.as_str(),
            allow_streaming,
        ),
    )
    .await?
    .body()
    .deserialize()?;
    decode_paired_device(&dict)
        .ok_or_else(|| zbus::Error::Failure("invalid device policy reply".to_owned()))
}

pub(crate) async fn forget_device(connection: &Connection, device_id: &str) -> zbus::Result<bool> {
    let (removed,): (bool,) = call_connect(connection, "ForgetDevice", &(device_id,))
        .await?
        .body()
        .deserialize()?;
    Ok(removed)
}

pub(crate) async fn set_unit_enabled(connection: &Connection, enabled: bool) -> UnitSyncResult {
    let outcome = if enabled {
        enable_and_start_unit(connection).await
    } else {
        stop_and_disable_unit(connection).await
    };
    match outcome {
        Ok(()) => UnitSyncResult::Applied,
        Err(error) if is_unit_unavailable(&error) => {
            tracing::debug!("{CONNECT_UNIT} unavailable on session systemd: {error}");
            UnitSyncResult::Unavailable
        }
        Err(error) => {
            tracing::warn!("cannot update {CONNECT_UNIT}: {error}");
            UnitSyncResult::Failed
        }
    }
}

async fn enable_and_start_unit(connection: &Connection) -> zbus::Result<()> {
    call_systemd(
        connection,
        "EnableUnitFiles",
        &(vec![CONNECT_UNIT], false, false),
    )
    .await?;
    call_systemd(connection, "Reload", &()).await?;
    call_systemd(connection, "StartUnit", &(CONNECT_UNIT, "replace")).await?;
    Ok(())
}

async fn stop_and_disable_unit(connection: &Connection) -> zbus::Result<()> {
    call_systemd(connection, "StopUnit", &(CONNECT_UNIT, "replace")).await?;
    call_systemd(connection, "DisableUnitFiles", &(vec![CONNECT_UNIT], false)).await?;
    call_systemd(connection, "Reload", &()).await?;
    Ok(())
}

pub(crate) fn merge_stored_stream_options(
    devices: &mut [PairedDevice],
    stored: &[meridian_paired::PairedDevice],
) {
    for device in devices {
        if let Some(record) = stored.iter().find(|item| item.id == device.id) {
            device.merge_stream_fields(record);
        }
    }
}

pub(crate) fn apply_stream_option_in_store(
    store: &PairedStore,
    device_id: &str,
    option: StreamOption,
) -> std::io::Result<bool> {
    let Some(mut device) = store.get(device_id) else {
        return Ok(false);
    };
    match option {
        StreamOption::Size(size) => device.stream_size = size,
        StreamOption::Rate(rate) => device.stream_millihertz = rate,
        StreamOption::Quality(quality) => device.stream_quality = quality,
    }
    store.save(&device)?;
    let legacy_pc = meridian_paired::file_of(store.root(), List::Pcs, device_id);
    if let Some(mut pc) = Machine::read(legacy_pc) {
        pc.size = device.stream_size;
        pc.millihertz = device.stream_millihertz;
        pc.quality = device.stream_quality;
        pc.keep()?;
    }
    Ok(true)
}

async fn load_snapshot_with_store(connection: &Connection) -> zbus::Result<ServiceSnapshot> {
    let (snapshot, stored) = join(
        fetch_snapshot(connection),
        meridian_loop::off_thread(|| PairedStore::default_store().list()),
    )
    .await;
    let mut snapshot = snapshot?;
    if let Ok(stored) = stored {
        merge_stored_stream_options(&mut snapshot.paired_devices, &stored);
    }
    Ok(snapshot)
}

async fn load_devices_with_store(connection: &Connection) -> zbus::Result<Vec<PairedDevice>> {
    let (devices, stored) = join(
        fetch_paired_devices(connection),
        meridian_loop::off_thread(|| PairedStore::default_store().list()),
    )
    .await;
    let mut devices = devices?;
    if let Ok(stored) = stored {
        merge_stored_stream_options(&mut devices, &stored);
    }
    Ok(devices)
}

async fn send_local_fallback(emit: &(impl Fn(Message) + ?Sized)) {
    let (host, stored) = join(
        streaming::read_host_addresses(),
        meridian_loop::off_thread(|| PairedStore::default_store().list()),
    )
    .await;
    let (name, local, tailscale) = host;
    emit(Message::HostAddresses {
        name,
        local,
        tailscale,
    });
    if let Ok(stored) = stored {
        let devices = stored.iter().map(PairedDevice::from_stored).collect();
        emit(Message::LocalDevicesLoaded(devices));
    }
}

pub(crate) async fn watch_connect_bus(connection: Connection, sender: Sender<Shown>) {
    watch_connect_bus_with(connection, move |message| {
        sender.send(Shown::Connectivity(message));
    })
    .await;
}

pub(crate) async fn watch_connect_bus_with(connection: Connection, emit: impl Fn(Message)) {
    let Ok((presence, signals)) = try_join(
        bus::presence(&connection, CONNECT_BUS),
        bus::signals_of(&connection, CONNECT_BUS),
    )
    .await
    else {
        send_local_fallback(&emit).await;
        return;
    };
    let mut presence = pin!(presence);
    let mut signals = pin!(signals);
    let mut online = presence.next().await.unwrap_or(false);
    sync_on_presence(&connection, &emit, online).await;
    loop {
        match select(presence.next(), signals.next()).await {
            Either::Left((Some(now_online), _)) => {
                if now_online != online {
                    online = now_online;
                    sync_on_presence(&connection, &emit, online).await;
                }
            }
            Either::Right((Some(signal), _)) if online => {
                handle_connect_signal(&connection, &emit, &signal).await;
            }
            Either::Right((Some(_), _)) => {}
            Either::Left((None, _)) | Either::Right((None, _)) => break,
        }
    }
}

async fn sync_on_presence(
    connection: &Connection,
    emit: &(impl Fn(Message) + ?Sized),
    online: bool,
) {
    if online {
        match load_snapshot_with_store(connection).await {
            Ok(snapshot) => emit(Message::ServiceSnapshot(Box::new(snapshot))),
            Err(error) => {
                tracing::debug!("cannot read {CONNECT_BUS} snapshot: {error}");
                send_local_fallback(emit).await;
            }
        }
    } else {
        emit(Message::ServiceOffline);
        send_local_fallback(emit).await;
    }
}

async fn handle_connect_signal(
    connection: &Connection,
    emit: &(impl Fn(Message) + ?Sized),
    signal: &zbus::Message,
) {
    let header = signal.header();
    let Some(interface) = header.interface().map(zbus::names::InterfaceName::as_str) else {
        return;
    };
    let Some(member) = header.member().map(zbus::names::MemberName::as_str) else {
        return;
    };
    match (interface, member) {
        (CONNECT_INTERFACE, "DevicesChanged") => {
            if let Ok(devices) = load_devices_with_store(connection).await {
                emit(Message::DevicesRefreshed(devices));
            }
        }
        (CONNECT_INTERFACE, "DiscoveryChanged") => {
            if let Ok(discovered) = fetch_discovered_devices(connection).await {
                emit(Message::DiscoveryRefreshed(discovered));
            }
        }
        (CONNECT_INTERFACE, "PairingStateChanged") => {
            if let Some((session_id, state, peer_name)) = body::<(String, String, String)>(signal) {
                emit(Message::PairingStateChanged {
                    session_id,
                    state,
                    peer_name,
                });
            }
        }
        (CONNECT_INTERFACE, "LockStateChanged" | "ClipboardSynced") => {
            if let Ok(clipboard) = fetch_clipboard_state(connection).await {
                emit(Message::ClipboardRefreshed(clipboard));
            }
        }
        (PROPERTIES, "PropertiesChanged") => {
            if let Some((of, _, _)) = body::<(String, Properties, Vec<String>)>(signal)
                && of == CONNECT_INTERFACE
                && let Ok(snapshot) = load_snapshot_with_store(connection).await
            {
                emit(Message::ServiceSnapshot(Box::new(snapshot)));
            }
        }
        _ => {}
    }
}

/// Live adapter wiring `Connectivity` directly to `meridian-config`, systemd,
/// `meridian-paired`, and the `org.hexmoss.meridian.Connect` session bus.
pub struct LiveAdapter {
    sender: Sender<Shown>,
    watch_task: RefCell<Option<meridian_loop::Task>>,
}

impl LiveAdapter {
    pub fn new(sender: &Sender<Shown>) -> Self {
        Self {
            sender: sender.clone(),
            watch_task: RefCell::new(None),
        }
    }
}

impl ConnectAdapter for LiveAdapter {
    fn read_config(&self) -> groups::Connectivity {
        config::get::<groups::Connectivity>()
    }

    fn apply_config(&self, patch: ConfigPatch) {
        config::change::<groups::Connectivity>(move |cfg| patch.apply(cfg));
    }

    fn set_service_enabled(&self, enabled: bool) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let outcome = match bus::session().await {
                Ok(connection) => set_unit_enabled(&connection, enabled).await,
                Err(error) => {
                    tracing::debug!("session bus unavailable for {CONNECT_UNIT}: {error}");
                    UnitSyncResult::Unavailable
                }
            };
            sender.send(Shown::Connectivity(Message::UnitSyncFinished(outcome)));
        });
    }

    fn start_watching(&self) {
        if self.watch_task.borrow().is_some() {
            return;
        }
        let dest_sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok(path) = meridian_loop::off_thread(default_destination).await {
                dest_sender.send(Shown::Connectivity(Message::DefaultDestinationLoaded(path)));
            }
        });
        let sender = self.sender.clone();
        let task = meridian_loop::Task::start(async move {
            match bus::session().await {
                Ok(connection) => watch_connect_bus(connection, sender).await,
                Err(error) => {
                    tracing::debug!("cannot connect to session bus for {CONNECT_BUS}: {error}");
                    send_local_fallback(&|msg| sender.send(Shown::Connectivity(msg))).await;
                }
            }
        });
        *self.watch_task.borrow_mut() = Some(task);
    }

    fn refresh_snapshot(&self) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if enabled
                && let Ok(connection) = bus::session().await
                && settings_bus::name_has_owner(&connection, CONNECT_BUS).await
                && let Ok(snapshot) = load_snapshot_with_store(&connection).await
            {
                sender.send(Shown::Connectivity(Message::ServiceSnapshot(Box::new(
                    snapshot,
                ))));
                return;
            }
            send_local_fallback(&|msg| sender.send(Shown::Connectivity(msg))).await;
        });
    }

    fn refresh_discovery(&self) {
        if !self.read_config().enabled {
            return;
        }
        meridian_loop::spawn(async move {
            if let Ok(connection) = bus::session().await
                && settings_bus::name_has_owner(&connection, CONNECT_BUS).await
                && let Err(error) = refresh_discovery(&connection).await
            {
                tracing::debug!("RefreshDiscovery failed: {error}");
            }
        });
    }

    fn start_pairing(&self) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match owned_connect_bus(enabled).await {
                Ok(connection) => start_pairing(&connection)
                    .await
                    .map_err(|error| classify_bus_error(&error)),
                Err(error) => Err(error),
            };
            sender.send(Shown::Connectivity(Message::PairingStarted(result)));
        });
    }

    fn pair_with_address(&self, address: String, port: u16, code: String) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match owned_connect_bus(enabled).await {
                Ok(connection) => pair_with_address(&connection, &address, port, &code)
                    .await
                    .map_err(|error| classify_bus_error(&error)),
                Err(error) => Err(error),
            };
            sender.send(Shown::Connectivity(Message::PairingCompleted(result)));
        });
    }

    fn request_pairing(&self, address: String, port: u16) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match owned_connect_bus(enabled).await {
                Ok(connection) => request_pairing(&connection, &address, port)
                    .await
                    .map_err(|error| classify_bus_error(&error)),
                Err(error) => Err(error),
            };
            sender.send(Shown::Connectivity(Message::PairingRequested(result)));
        });
    }

    fn accept_pairing_request(&self, session_id: String, peer_name: String) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match owned_connect_bus(enabled).await {
                Ok(connection) => accept_pairing_request(&connection, &session_id)
                    .await
                    .map_err(|error| classify_bus_error(&error)),
                Err(error) => Err(error),
            };
            sender.send(Shown::Connectivity(Message::PairingRequestAccepted {
                peer_name,
                result,
            }));
        });
    }

    fn confirm_pairing(&self, session_id: String, code: String) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = match owned_connect_bus(enabled).await {
                Ok(connection) => confirm_pairing(&connection, &session_id, &code)
                    .await
                    .map_err(|error| classify_bus_error(&error)),
                Err(error) => Err(error),
            };
            sender.send(Shown::Connectivity(Message::PairingCompleted(result)));
        });
    }

    fn cancel_pairing(&self, session_id: String) {
        meridian_loop::spawn(async move {
            if let Ok(connection) = bus::session().await
                && settings_bus::name_has_owner(&connection, CONNECT_BUS).await
                && let Err(error) = cancel_pairing(&connection, &session_id).await
            {
                tracing::debug!("CancelPairing failed: {error}");
            }
        });
    }

    fn set_device_policy(
        &self,
        device_id: String,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    ) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let connection = bus::session().await.ok();
            let result = update_policy_on_bus_or_store(
                connection.as_ref(),
                PairedStore::default_store(),
                enabled,
                &device_id,
                file_sharing,
                clipboard,
                allow_streaming,
            )
            .await;
            sender.send(Shown::Connectivity(Message::DevicePolicyResult(result)));
        });
    }

    fn forget_device(&self, device_id: String) {
        let enabled = self.read_config().enabled;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let connection = bus::session().await.ok();
            let result = forget_on_bus_or_store(
                connection.as_ref(),
                PairedStore::default_store(),
                enabled,
                &device_id,
            )
            .await;
            sender.send(Shown::Connectivity(Message::ForgetDeviceResult(
                result.is_ok(),
            )));
        });
    }

    fn set_device_stream_option(&self, device_id: String, option: StreamOption) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let ok = meridian_loop::off_thread(move || {
                apply_stream_option_in_store(&PairedStore::default_store(), &device_id, option)
            })
            .await
            .is_ok_and(|res| res.is_ok());
            if !ok {
                sender.send(Shown::Toast(tr!("connectivity-could-not-update-device")));
            }
        });
    }
}

async fn owned_connect_bus(enabled: bool) -> Result<Connection, ConnectError> {
    if !enabled {
        return Err(ConnectError::ServiceUnavailable);
    }
    let connection = bus::session()
        .await
        .map_err(|error| classify_bus_error(&error))?;
    if !settings_bus::name_has_owner(&connection, CONNECT_BUS).await {
        return Err(ConnectError::ServiceUnavailable);
    }
    Ok(connection)
}

pub(crate) async fn update_policy_on_bus_or_store(
    connection: Option<&Connection>,
    store: PairedStore,
    enabled: bool,
    device_id: &str,
    file_sharing: FileSharePolicy,
    clipboard: ClipboardPolicy,
    allow_streaming: bool,
) -> Result<PairedDevice, ConnectError> {
    if enabled
        && let Some(connection) = connection
        && settings_bus::name_has_owner(connection, CONNECT_BUS).await
    {
        match set_device_policy(
            connection,
            device_id,
            file_sharing,
            clipboard,
            allow_streaming,
        )
        .await
        {
            Ok(device) => return Ok(device),
            Err(error) if !is_service_absent(&error) => {
                tracing::warn!("SetDevicePolicy failed for {device_id}: {error}");
                return Err(classify_bus_error(&error));
            }
            Err(_) => {}
        }
    }
    let id = device_id.to_owned();
    meridian_loop::off_thread(move || {
        let Some(mut device) = store.get(&id) else {
            return Err(ConnectError::UnknownDevice(id));
        };
        device.file_sharing = file_sharing;
        device.clipboard = clipboard;
        device.allow_streaming = allow_streaming;
        store
            .save(&device)
            .map_err(|error| ConnectError::Store(error.to_string()))?;
        Ok(PairedDevice::from_stored(&device))
    })
    .await
    .map_err(|_| ConnectError::Store("store worker stopped".to_owned()))?
}

pub(crate) async fn forget_on_bus_or_store(
    connection: Option<&Connection>,
    store: PairedStore,
    enabled: bool,
    device_id: &str,
) -> Result<bool, ConnectError> {
    if enabled
        && let Some(connection) = connection
        && settings_bus::name_has_owner(connection, CONNECT_BUS).await
    {
        match forget_device(connection, device_id).await {
            Ok(removed) => return Ok(removed),
            Err(error) if !is_service_absent(&error) => {
                tracing::warn!("ForgetDevice failed for {device_id}: {error}");
                return Err(classify_bus_error(&error));
            }
            Err(_) => {}
        }
    }
    let id = device_id.to_owned();
    meridian_loop::off_thread(move || {
        store
            .forget(&id)
            .map_err(|error| ConnectError::Store(error.to_string()))
    })
    .await
    .map_err(|_| ConnectError::Store("store worker stopped".to_owned()))?
}
