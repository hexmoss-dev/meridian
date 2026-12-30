//! Session D-Bus service for `meridian-connect` at
//! `org.hexmoss.meridian.Connect` (`/org/hexmoss/meridian/Connect`).

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use meridian_paired::{ClipboardPolicy, FileSharePolicy, PairedDevice, parse_device_id};
use zbus::{Connection, OwnedVariant, Variant, fdo, message::Header, object_server::SignalEmitter};

use crate::{
    clipboard::{MIME_PNG, MIME_TEXT_UTF8},
    mdns::DiscoveredPeer,
    service::{OnlinePeer, ServiceError, ServiceEvent, ServiceHandle},
    transfer::TransferRecord,
};

pub const BUS_NAME: &str = "org.hexmoss.meridian.Connect";
pub const OBJECT_PATH: &str = "/org/hexmoss/meridian/Connect";
pub const INTERFACE_NAME: &str = "org.hexmoss.meridian.Connect";

/// Caps address string length accepted from bus callers.
const MAX_ADDRESS_LEN: usize = 256;
/// Caps pairing code input length accepted from bus callers.
const MAX_CODE_LEN: usize = 32;
/// Caps session or transfer identifier length accepted from bus callers.
const MAX_ID_LEN: usize = 128;
/// Caps file/folder paths accepted in one `SendFiles` call.
const MAX_PATHS_PER_CALL: usize = 1024;
/// Caps byte length of one filesystem path argument.
const MAX_PATH_LEN: usize = 4096;
/// Caps URL and snippet length accepted in `SendLink`.
const MAX_LINK_LEN: usize = 16 * 1024;
/// Caps MIME type string length accepted in `PushClipboard`.
const MAX_MIME_LEN: usize = 128;
/// Hard ceiling on clipboard payloads passed over D-Bus (64 MiB).
const MAX_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;

pub type Dict = HashMap<String, OwnedVariant>;

/// D-Bus object implementing `org.hexmoss.meridian.Connect`.
pub struct ConnectInterface {
    service: ServiceHandle,
}

impl ConnectInterface {
    pub fn new(service: ServiceHandle) -> Self {
        Self { service }
    }

    fn paired_dict_with_online(&self, device: &PairedDevice) -> Dict {
        let online = self
            .service
            .list_online_devices()
            .into_iter()
            .find(|peer| peer.device.id == device.id);
        paired_device_dict(device, online.as_ref())
    }

    /// Registers `org.hexmoss.meridian.Connect` on `connection` at
    /// `/org/hexmoss/meridian/Connect`.
    ///
    /// # Errors
    /// When the object cannot be registered on the bus.
    pub async fn register(connection: &Connection, service: ServiceHandle) -> zbus::Result<()> {
        connection
            .object_server()
            .at(OBJECT_PATH, Self::new(service))
            .await?;
        Ok(())
    }
}

/// Emits the corresponding D-Bus signal or property change for a [`ServiceEvent`].
pub async fn emit_event(connection: &Connection, event: &ServiceEvent) {
    let Ok(iface_ref) = connection
        .object_server()
        .interface::<_, ConnectInterface>(OBJECT_PATH)
        .await
    else {
        return;
    };
    let emitter = iface_ref.signal_emitter();
    let iface = iface_ref.get().await;
    dispatch_dbus_event(&iface, emitter, event).await;
}

async fn dispatch_dbus_event(
    iface: &ConnectInterface,
    emitter: &SignalEmitter<'_>,
    event: &ServiceEvent,
) {
    match event {
        ServiceEvent::EnabledChanged(_) => {
            let _ = iface.enabled_changed(emitter).await;
            let _ = iface.listen_port_changed(emitter).await;
        }
        ServiceEvent::DevicesChanged => {
            let _ = ConnectInterface::devices_changed(emitter).await;
        }
        ServiceEvent::DiscoveryChanged => {
            let _ = ConnectInterface::discovery_changed(emitter).await;
        }
        ServiceEvent::PairingStateChanged {
            session_id,
            state,
            peer_name,
        } => {
            let _ = ConnectInterface::pairing_state_changed(emitter, session_id, state, peer_name)
                .await;
        }
        ServiceEvent::TransferUpdated(record) => {
            let _ = ConnectInterface::transfer_updated(emitter, &record.id, record.state.as_str())
                .await;
        }
        ServiceEvent::TransfersCleared(_) => {}
        ServiceEvent::ClipboardReceived {
            peer_id,
            mime_type,
            bytes,
            ..
        } => {
            let _ =
                ConnectInterface::clipboard_synced(emitter, peer_id, mime_type, bytes.len() as u64)
                    .await;
        }
        ServiceEvent::ClipboardSent {
            peer_id,
            mime_type,
            size_bytes,
        } => {
            let _ =
                ConnectInterface::clipboard_synced(emitter, peer_id, mime_type, *size_bytes).await;
        }
        ServiceEvent::LockStateChanged(locked) => {
            let _ = iface.locked_changed(emitter).await;
            let _ = ConnectInterface::lock_state_changed(emitter, *locked).await;
        }
    }
}

#[zbus::interface(name = "org.hexmoss.meridian.Connect")]
impl ConnectInterface {
    #[zbus(property)]
    fn enabled(&self) -> bool {
        self.service.enabled()
    }

    #[zbus(property)]
    fn device_id(&self) -> String {
        self.service.device_id()
    }

    #[zbus(property)]
    fn device_name(&self) -> String {
        self.service.device_name()
    }

    #[zbus(property)]
    fn listen_port(&self) -> u16 {
        self.service.listen_port()
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.service.is_locked()
    }

    async fn local_addresses(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<String>> {
        require_unsandboxed(connection, &header).await?;
        let mut addresses: Vec<String> = meridian_desktop::system::local_ipv4_addresses()
            .unwrap_or_default()
            .into_iter()
            .map(|(_, ip)| ip.to_string())
            .collect();
        if let Some(tailnet) = meridian_tailscale::read().await
            && tailnet.running()
        {
            for addr in tailnet.addresses {
                if !addresses.contains(&addr) {
                    addresses.push(addr);
                }
            }
        }
        Ok(addresses)
    }

    async fn list_paired_devices(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<Dict>> {
        require_unsandboxed(connection, &header).await?;
        let online: HashMap<String, OnlinePeer> = self
            .service
            .list_online_devices()
            .into_iter()
            .map(|peer| (peer.device.id.clone(), peer))
            .collect();
        Ok(self
            .service
            .list_paired_devices()
            .into_iter()
            .map(|device| paired_device_dict(&device, online.get(&device.id)))
            .collect())
    }

    async fn list_discovered_devices(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<Dict>> {
        require_unsandboxed(connection, &header).await?;
        let paired_ids: HashSet<String> = self
            .service
            .list_paired_devices()
            .into_iter()
            .map(|device| device.id)
            .collect();
        Ok(self
            .service
            .list_discovered_devices()
            .into_iter()
            .map(|peer| discovered_peer_dict(&peer, paired_ids.contains(&peer.id)))
            .collect())
    }

    async fn list_online_devices(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<Dict>> {
        require_unsandboxed(connection, &header).await?;
        Ok(self
            .service
            .list_online_devices()
            .into_iter()
            .map(|peer| paired_device_dict(&peer.device, Some(&peer)))
            .collect())
    }

    async fn list_transfers(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<Dict>> {
        require_unsandboxed(connection, &header).await?;
        Ok(self
            .service
            .list_transfers()
            .into_iter()
            .map(|record| transfer_record_dict(&record))
            .collect())
    }

    async fn clipboard_state(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Dict> {
        require_unsandboxed(connection, &header).await?;
        let status = self.service.clipboard_status();
        let mut dict = Dict::new();
        dict.insert("locked".to_owned(), owned(status.locked));
        dict.insert("images_enabled".to_owned(), owned(status.images_enabled));
        dict.insert("max_mib".to_owned(), owned(status.max_mib));
        dict.insert(
            "last_sync_peer".to_owned(),
            owned(status.last_sync_peer.unwrap_or_default()),
        );
        dict.insert("last_sync_at".to_owned(), owned(status.last_sync_at));
        dict.insert(
            "last_mime".to_owned(),
            owned(status.last_mime.unwrap_or_default()),
        );
        Ok(dict)
    }

    async fn refresh_discovery(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        self.service.refresh_discovery();
        Ok(())
    }

    async fn start_pairing(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(String, String, u64)> {
        require_unsandboxed(connection, &header).await?;
        let info = self.service.start_pairing().await.map_err(map_error)?;
        Ok((info.session_id, info.code, info.expires_at))
    }

    async fn accept_pairing_request(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        session_id: String,
    ) -> fdo::Result<(String, String, u64)> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("session_id", &session_id, 1, MAX_ID_LEN)?;
        let info = self
            .service
            .accept_pairing_request(session_id)
            .await
            .map_err(map_error)?;
        Ok((info.session_id, info.code, info.expires_at))
    }

    async fn pair_with_address(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        address: String,
        port: u16,
        code: String,
    ) -> fdo::Result<Dict> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("address", &address, 1, MAX_ADDRESS_LEN)?;
        validate_bounded_str("code", &code, 6, MAX_CODE_LEN)?;
        let device = self
            .service
            .pair_with_address(address, port, code)
            .await
            .map_err(map_error)?;
        Ok(self.paired_dict_with_online(&device))
    }

    async fn request_pairing(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        address: String,
        port: u16,
    ) -> fdo::Result<String> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("address", &address, 1, MAX_ADDRESS_LEN)?;
        self.service
            .request_pairing(address, port)
            .await
            .map_err(map_error)
    }

    async fn confirm_pairing(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        session_id: String,
        code: String,
    ) -> fdo::Result<Dict> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("session_id", &session_id, 1, MAX_ID_LEN)?;
        validate_bounded_str("code", &code, 6, MAX_CODE_LEN)?;
        let device = self
            .service
            .confirm_pairing(session_id, code)
            .await
            .map_err(map_error)?;
        Ok(self.paired_dict_with_online(&device))
    }

    async fn cancel_pairing(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        session_id: String,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("session_id", &session_id, 0, MAX_ID_LEN)?;
        self.service
            .cancel_pairing(session_id)
            .await
            .map_err(map_error)
    }

    async fn set_device_policy(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        device_id: String,
        file_sharing: String,
        clipboard: String,
        allow_streaming: bool,
    ) -> fdo::Result<Dict> {
        require_unsandboxed(connection, &header).await?;
        validate_device_id_arg(&device_id)?;
        let file_policy = FileSharePolicy::parse(&file_sharing)
            .map_err(|error| fdo::Error::InvalidArgs(error.to_string()))?;
        let clip_policy = ClipboardPolicy::parse(&clipboard)
            .map_err(|error| fdo::Error::InvalidArgs(error.to_string()))?;
        let device = self
            .service
            .set_device_policy(&device_id, file_policy, clip_policy, allow_streaming)
            .await
            .map_err(map_error)?;
        Ok(paired_device_dict(&device, None))
    }

    async fn forget_device(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        device_id: String,
    ) -> fdo::Result<bool> {
        require_unsandboxed(connection, &header).await?;
        validate_device_id_arg(&device_id)?;
        self.service
            .forget_device(&device_id)
            .await
            .map_err(map_error)
    }

    async fn connect_device(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        device_id: String,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        validate_device_id_arg(&device_id)?;
        self.service
            .connect_peer(device_id)
            .await
            .map_err(map_error)
    }

    async fn send_files(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        device_id: String,
        paths: Vec<String>,
    ) -> fdo::Result<String> {
        require_unsandboxed(connection, &header).await?;
        validate_device_id_arg(&device_id)?;
        if paths.is_empty() || paths.len() > MAX_PATHS_PER_CALL {
            return Err(fdo::Error::InvalidArgs(format!(
                "paths must contain 1..={MAX_PATHS_PER_CALL} entries"
            )));
        }
        let mut parsed = Vec::with_capacity(paths.len());
        for raw in paths {
            if raw.is_empty() || raw.len() > MAX_PATH_LEN || raw.bytes().any(|b| b == 0) {
                return Err(fdo::Error::InvalidArgs("invalid file path".to_owned()));
            }
            let path = PathBuf::from(raw);
            if !path.is_absolute() {
                return Err(fdo::Error::InvalidArgs(
                    "file paths must be absolute".to_owned(),
                ));
            }
            parsed.push(path);
        }
        self.service
            .send_files(device_id, parsed)
            .await
            .map_err(map_error)
    }

    async fn send_link(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        device_id: String,
        url: String,
        text: String,
    ) -> fdo::Result<String> {
        require_unsandboxed(connection, &header).await?;
        validate_device_id_arg(&device_id)?;
        if url.len() > MAX_LINK_LEN || text.len() > MAX_LINK_LEN {
            return Err(fdo::Error::InvalidArgs(
                "link payload exceeds size limit".to_owned(),
            ));
        }
        let url_opt = (!url.trim().is_empty()).then_some(url);
        let text_opt = (!text.trim().is_empty()).then_some(text);
        self.service
            .send_link(device_id, url_opt, text_opt)
            .await
            .map_err(map_error)
    }

    async fn accept_transfer(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        transfer_id: String,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("transfer_id", &transfer_id, 1, MAX_ID_LEN)?;
        self.service
            .accept_transfer(transfer_id)
            .await
            .map_err(map_error)
    }

    async fn deny_transfer(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        transfer_id: String,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("transfer_id", &transfer_id, 1, MAX_ID_LEN)?;
        self.service
            .deny_transfer(transfer_id)
            .await
            .map_err(map_error)
    }

    async fn cancel_transfer(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        transfer_id: String,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("transfer_id", &transfer_id, 1, MAX_ID_LEN)?;
        self.service
            .cancel_transfer(transfer_id)
            .await
            .map_err(map_error)
    }

    async fn clear_finished_transfers(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        require_unsandboxed(connection, &header).await?;
        Ok(u32::try_from(self.service.clear_finished_transfers()).unwrap_or(u32::MAX))
    }

    async fn push_clipboard(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        mime_type: String,
        payload: Vec<u8>,
    ) -> fdo::Result<u32> {
        require_unsandboxed(connection, &header).await?;
        validate_bounded_str("mime_type", &mime_type, 1, MAX_MIME_LEN)?;
        if payload.is_empty() || payload.len() > MAX_CLIPBOARD_BYTES {
            return Err(fdo::Error::InvalidArgs(
                "clipboard payload out of bounds".to_owned(),
            ));
        }
        let offered = match mime_type.as_str() {
            MIME_PNG => vec![MIME_PNG.to_owned()],
            _ => vec![MIME_TEXT_UTF8.to_owned(), mime_type.clone()],
        };
        self.service
            .push_clipboard(offered, None, mime_type, payload)
            .await
            .map_err(map_error)
    }

    async fn set_locked(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        locked: bool,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header).await?;
        self.service.set_locked(locked);
        Ok(())
    }

    #[zbus(signal)]
    async fn devices_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn discovery_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn pairing_state_changed(
        emitter: &SignalEmitter<'_>,
        session_id: &str,
        state: &str,
        peer_name: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn transfer_updated(
        emitter: &SignalEmitter<'_>,
        transfer_id: &str,
        state: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn clipboard_synced(
        emitter: &SignalEmitter<'_>,
        peer_id: &str,
        mime_type: &str,
        size_bytes: u64,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn lock_state_changed(emitter: &SignalEmitter<'_>, locked: bool) -> zbus::Result<()>;
}

async fn require_unsandboxed(connection: &Connection, header: &Header<'_>) -> fdo::Result<()> {
    let pid = meridian_loop::bus::caller_pid(connection, header).await?;
    let sandboxed = meridian_loop::off_thread(move || meridian_desktop::access::sandboxed(pid))
        .await
        .unwrap_or(true);
    if sandboxed {
        return Err(fdo::Error::AccessDenied(
            "sandboxed callers are not permitted".to_owned(),
        ));
    }
    Ok(())
}

fn validate_device_id_arg(device_id: &str) -> fdo::Result<()> {
    if parse_device_id(device_id).is_none() {
        return Err(fdo::Error::InvalidArgs("invalid device_id".to_owned()));
    }
    Ok(())
}

fn validate_bounded_str(field: &str, value: &str, min: usize, max: usize) -> fdo::Result<()> {
    if value.len() < min || value.len() > max || value.chars().any(char::is_control) {
        return Err(fdo::Error::InvalidArgs(format!(
            "{field} must be {min}..={max} printable bytes"
        )));
    }
    Ok(())
}

fn map_error(error: ServiceError) -> fdo::Error {
    match error {
        ServiceError::InvalidArgument(msg) => fdo::Error::InvalidArgs(msg),
        other => fdo::Error::Failed(other.to_string()),
    }
}

fn owned<T: Into<Variant<'static>>>(value: T) -> OwnedVariant {
    OwnedVariant::try_from(value.into()).expect("variant without file descriptor is owned")
}

fn paired_device_dict(device: &PairedDevice, online: Option<&OnlinePeer>) -> Dict {
    let mut dict = Dict::new();
    dict.insert("id".to_owned(), owned(device.id.clone()));
    dict.insert("name".to_owned(), owned(device.name.clone()));
    dict.insert("kind".to_owned(), owned(device.kind.as_str()));
    dict.insert(
        "lan_addresses".to_owned(),
        owned(device.lan_addresses.clone()),
    );
    dict.insert(
        "tailscale_addresses".to_owned(),
        owned(device.tailscale_addresses.clone()),
    );
    dict.insert("last_seen".to_owned(), owned(device.last_seen));
    dict.insert(
        "file_sharing".to_owned(),
        owned(device.file_sharing.as_str()),
    );
    dict.insert("clipboard".to_owned(), owned(device.clipboard.as_str()));
    dict.insert("allow_streaming".to_owned(), owned(device.allow_streaming));
    dict.insert("online".to_owned(), owned(online.is_some()));
    dict.insert(
        "transport".to_owned(),
        owned(online.map_or("", |peer| peer.transport.as_str())),
    );
    dict
}

fn discovered_peer_dict(peer: &DiscoveredPeer, paired: bool) -> Dict {
    let mut dict = Dict::new();
    dict.insert("id".to_owned(), owned(peer.id.clone()));
    dict.insert("name".to_owned(), owned(peer.name.clone()));
    dict.insert("kind".to_owned(), owned(peer.kind.as_str()));
    dict.insert("address".to_owned(), owned(peer.address.to_string()));
    dict.insert("port".to_owned(), owned(peer.port));
    dict.insert("paired".to_owned(), owned(paired));
    dict
}

fn transfer_record_dict(record: &TransferRecord) -> Dict {
    let mut dict = Dict::new();
    dict.insert("id".to_owned(), owned(record.id.clone()));
    dict.insert("peer_id".to_owned(), owned(record.peer_id.clone()));
    dict.insert("peer_name".to_owned(), owned(record.peer_name.clone()));
    dict.insert("direction".to_owned(), owned(record.direction.as_str()));
    dict.insert("kind".to_owned(), owned(record.kind.as_str()));
    dict.insert("title".to_owned(), owned(record.title.clone()));
    dict.insert("state".to_owned(), owned(record.state.as_str()));
    dict.insert("bytes_done".to_owned(), owned(record.bytes_done));
    dict.insert("bytes_total".to_owned(), owned(record.bytes_total));
    dict.insert("files_done".to_owned(), owned(record.files_done));
    dict.insert("files_total".to_owned(), owned(record.files_total));
    dict.insert("speed_bps".to_owned(), owned(record.speed_bps));
    dict.insert("eta_secs".to_owned(), owned(record.eta_secs.unwrap_or(0)));
    dict.insert(
        "saved_paths".to_owned(),
        owned(
            record
                .saved_paths
                .iter()
                .filter_map(|path| path.to_str().map(ToOwned::to_owned))
                .collect::<Vec<String>>(),
        ),
    );
    dict.insert(
        "link_url".to_owned(),
        owned(record.link_url.clone().unwrap_or_default()),
    );
    dict.insert(
        "link_text".to_owned(),
        owned(record.link_text.clone().unwrap_or_default()),
    );
    dict.insert(
        "error".to_owned(),
        owned(record.error.clone().unwrap_or_default()),
    );
    dict.insert("created_at".to_owned(), owned(record.created_at));
    dict.insert("updated_at".to_owned(), owned(record.updated_at));
    dict
}
