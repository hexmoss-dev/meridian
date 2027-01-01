mod discovery;
mod handle;
mod net;
mod pairing;
mod session;
mod transfers;

use std::{
    collections::HashMap,
    io,
    net::{Ipv6Addr, SocketAddr, SocketAddrV6},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError, atomic::Ordering},
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender, TrySendError};
use meridian_config::groups::Connectivity;
use meridian_paired::{
    ClipboardPolicy, DeviceKind, FileSharePolicy, PairedDevice, PairedStore, device_id_for_key,
    parse_device_id,
};

pub use self::handle::{ServiceHandle, ThreadedService};
use self::{
    discovery::PeerBackoff,
    net::{
        InFlightDial, PeerBucket, PendingHandshakes, dial_tcp, ensure_session,
        resolve_socket_addr_async, start_network_tasks,
    },
    pairing::{
        ActivePairing, OutboundPairRequest, PendingPairRequest, accept_pairing_request_inner,
        cancel_pairing_inner, confirm_pairing_inner, pair_with_address_inner,
        request_pairing_inner, start_pairing_inner,
    },
    session::{ActiveSession, push_clipboard_inner},
    transfers::{
        IncomingTransfer, OutgoingTransfer, accept_transfer_inner, cancel_transfer_inner,
        deny_transfer_inner, send_files_inner, send_link_inner,
    },
};
use crate::{
    clipboard::{ClipboardConfig, ClipboardEngine, ClipboardReject},
    crypto::{CryptoError, DEFAULT_PORT, PairHello},
    identity::{Identity, IdentityError, KEY_BYTES, detect_device_kind, effective_device_name},
    mdns::DiscoveryCache,
    transfer::{
        TransferError, TransferRecord, TransferRegistry, TransferState, resolve_receive_dir,
    },
};

/// Maximum simultaneous authenticated peer sessions.
const MAX_ACTIVE_SESSIONS: usize = 32;
/// Minimum interval between progress-only `TransferUpdated` events per transfer.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("connectivity service is disabled")]
    Disabled,
    #[error("service loop has stopped")]
    Stopped,
    #[error("device {0} is not paired")]
    NotPaired(String),
    #[error("device {0} is unreachable")]
    Unreachable(String),
    #[error("unknown pairing session {0}")]
    UnknownPairingSession(String),
    #[error("unknown transfer {0}")]
    UnknownTransfer(String),
    #[error("transfer {0} is not awaiting approval")]
    TransferNotPending(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("identity error: {0}")]
    Identity(#[from] IdentityError),
    #[error("cryptographic error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("transfer error: {0}")]
    Transfer(#[from] TransferError),
    #[error("clipboard error: {0}")]
    Clipboard(#[from] ClipboardReject),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Lan,
    Tailscale,
}

impl TransportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lan => "lan",
            Self::Tailscale => "tailscale",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlinePeer {
    pub device: PairedDevice,
    pub address: String,
    pub port: u16,
    pub transport: TransportKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingSessionInfo {
    pub session_id: String,
    pub code: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone)]
pub enum ServiceEvent {
    EnabledChanged(bool),
    DevicesChanged,
    DiscoveryChanged,
    PairingStateChanged {
        session_id: String,
        state: String,
        peer_name: String,
    },
    TransferUpdated(TransferRecord),
    TransfersCleared(Vec<String>),
    ClipboardReceived {
        peer_id: String,
        mime_type: String,
        bytes: Vec<u8>,
        sha256_hex: String,
    },
    ClipboardSent {
        peer_id: String,
        mime_type: String,
        size_bytes: u64,
    },
    LockStateChanged(bool),
}

/// Construction options for both production daemons (`[::]:47992` dual-stack
/// with IPv4 fallback) and isolated localhost loopback tests (`127.0.0.1:0` or `[::1]:0`).
#[derive(Debug, Clone)]
pub struct ServiceOptions {
    pub store: PairedStore,
    pub config: Connectivity,
    pub device_kind: DeviceKind,
    pub bind_addr: SocketAddr,
    pub enable_mdns: bool,
    pub enable_tailscale_probe: bool,
}

impl ServiceOptions {
    pub fn production(config: Connectivity) -> Self {
        Self {
            store: PairedStore::default_store(),
            config,
            device_kind: detect_device_kind(),
            bind_addr: SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, DEFAULT_PORT, 0, 0)),
            enable_mdns: true,
            enable_tailscale_probe: true,
        }
    }
}

struct ServiceInner {
    identity: Identity,
    store: PairedStore,
    paired_cache: HashMap<String, PairedDevice>,
    config: Connectivity,
    device_kind: DeviceKind,
    bind_addr: SocketAddr,
    enable_mdns: bool,
    enable_tailscale_probe: bool,
    listen_port: u16,
    listener_stop: Option<Sender<()>>,
    mdns_stop: Option<Sender<()>>,
    mdns_refresh: Option<Sender<()>>,
    reconnect_stop: Option<Sender<()>>,
    reconnect_wake: Option<Sender<()>>,
    pending_handshakes: PendingHandshakes,
    next_session_id: u64,
    next_dial_token: u64,
    sessions: HashMap<String, ActiveSession>,
    in_flight_dials: HashMap<String, InFlightDial>,
    auto_dialing: HashMap<String, u64>,
    reconnect_backoff: HashMap<String, PeerBackoff>,
    known_ports: HashMap<String, u16>,
    discovery: DiscoveryCache,
    active_pairing: Option<ActivePairing>,
    pending_pair_request: Option<PendingPairRequest>,
    outbound_pair_requests: HashMap<String, OutboundPairRequest>,
    pair_request_cooldowns: HashMap<PeerBucket, Instant>,
    transfers: TransferRegistry,
    last_progress_emit: HashMap<String, Instant>,
    incoming_transfers: HashMap<String, IncomingTransfer>,
    outgoing_transfers: HashMap<String, OutgoingTransfer>,
    clipboard: ClipboardEngine,
    subscribers: Vec<Sender<ServiceEvent>>,
}

impl ServiceInner {
    fn effective_name(&self) -> String {
        effective_device_name(&self.config.device_name)
    }

    fn receive_dir(&self) -> PathBuf {
        resolve_receive_dir(&self.config.receive_dir)
    }

    fn paired_by_key(&self, key: &[u8; KEY_BYTES]) -> Option<PairedDevice> {
        let id = device_id_for_key(key);
        self.paired_cache.get(&id).cloned()
    }

    fn emit(&mut self, event: &ServiceEvent) {
        self.subscribers
            .retain(|tx| !matches!(tx.try_send(event.clone()), Err(TrySendError::Closed(_))));
    }

    fn insert_transfer_record(&mut self, record: TransferRecord) {
        let evicted = self.transfers.insert(record.clone());
        if !evicted.is_empty() {
            for id in &evicted {
                self.last_progress_emit.remove(id);
            }
            self.emit(&ServiceEvent::TransfersCleared(evicted));
        }
        self.emit(&ServiceEvent::TransferUpdated(record));
    }

    fn emit_transfer_progress(&mut self, record: &TransferRecord, force: bool) {
        let now = Instant::now();
        if record.state.is_finished() {
            self.last_progress_emit.remove(&record.id);
            self.emit(&ServiceEvent::TransferUpdated(record.clone()));
            return;
        }
        let due = force
            || self
                .last_progress_emit
                .get(&record.id)
                .is_none_or(|last| now.duration_since(*last) >= PROGRESS_EMIT_INTERVAL);
        if due {
            self.last_progress_emit.insert(record.id.clone(), now);
            self.emit(&ServiceEvent::TransferUpdated(record.clone()));
        }
    }

    fn local_pair_hello(&self) -> PairHello {
        PairHello {
            name: self.effective_name(),
            kind: self.device_kind,
            listen_port: self.listen_port,
        }
    }

    fn abort_peer_transfers(&mut self, peer_id: &str, reason: &str) {
        let failed_in: Vec<String> = self
            .incoming_transfers
            .iter()
            .filter(|(_, transfer)| transfer.peer_id == peer_id)
            .map(|(id, _)| id.clone())
            .collect();
        let failed_out: Vec<String> = self
            .outgoing_transfers
            .iter()
            .filter(|(_, transfer)| transfer.peer_id == peer_id)
            .map(|(id, _)| id.clone())
            .collect();
        self.fail_transfer_ids(&failed_in, &failed_out, reason);
    }

    fn fail_transfer_ids(
        &mut self,
        incoming_ids: &[String],
        outgoing_ids: &[String],
        reason: &str,
    ) {
        for id in incoming_ids {
            self.incoming_transfers.remove(id);
            if let Some(record) =
                self.transfers
                    .set_state(id, TransferState::Failed, Some(reason.to_owned()))
            {
                self.emit_transfer_progress(&record, true);
            }
        }
        for id in outgoing_ids {
            if let Some(out) = self.outgoing_transfers.remove(id) {
                out.cancel.store(true, Ordering::Relaxed);
            }
            if let Some(record) =
                self.transfers
                    .set_state(id, TransferState::Failed, Some(reason.to_owned()))
            {
                self.emit_transfer_progress(&record, true);
            }
        }
    }

    fn allocate_dial_token(&mut self) -> u64 {
        let token = self.next_dial_token;
        self.next_dial_token = self.next_dial_token.wrapping_add(1).max(1);
        token
    }

    fn wake_reconnect(&self) {
        if let Some(wake) = &self.reconnect_wake {
            let _ = wake.try_send(());
        }
    }

    fn stop_network_tasks(&mut self) {
        for stop in [
            self.listener_stop.take(),
            self.mdns_stop.take(),
            self.reconnect_stop.take(),
        ]
        .into_iter()
        .flatten()
        {
            stop.close();
        }
        self.mdns_refresh = None;
        self.reconnect_wake = None;
        self.listen_port = 0;

        for (_, session) in self.sessions.drain() {
            session.stop.close();
        }
        self.in_flight_dials.clear();
        self.auto_dialing.clear();
        self.reconnect_backoff.clear();
        let all_in: Vec<String> = self.incoming_transfers.keys().cloned().collect();
        let all_out: Vec<String> = self.outgoing_transfers.keys().cloned().collect();
        self.fail_transfer_ids(&all_in, &all_out, "connectivity disabled");
        self.discovery.clear();
        self.active_pairing = None;
        self.pending_pair_request = None;
        self.outbound_pair_requests.clear();
        self.pair_request_cooldowns.clear();
    }
}

enum Command {
    ApplyConfig(Connectivity, Sender<Result<(), ServiceError>>),
    StartPairing(Sender<Result<PairingSessionInfo, ServiceError>>),
    AcceptPairingRequest {
        session_id: String,
        reply: Sender<Result<PairingSessionInfo, ServiceError>>,
    },
    PairWithAddress {
        address: String,
        port: u16,
        code: String,
        reply: Sender<Result<PairedDevice, ServiceError>>,
    },
    RequestPairing {
        address: String,
        port: u16,
        reply: Sender<Result<String, ServiceError>>,
    },
    ConfirmPairing {
        session_id: String,
        code: String,
        reply: Sender<Result<PairedDevice, ServiceError>>,
    },
    CancelPairing {
        session_id: String,
        reply: Sender<Result<(), ServiceError>>,
    },
    SetDevicePolicy {
        device_id: String,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
        reply: Sender<Result<PairedDevice, ServiceError>>,
    },
    ForgetDevice {
        device_id: String,
        reply: Sender<Result<bool, ServiceError>>,
    },
    SendFiles {
        device_id: String,
        paths: Vec<PathBuf>,
        reply: Sender<Result<String, ServiceError>>,
    },
    SendLink {
        device_id: String,
        url: Option<String>,
        text: Option<String>,
        reply: Sender<Result<String, ServiceError>>,
    },
    AcceptTransfer {
        transfer_id: String,
        reply: Sender<Result<(), ServiceError>>,
    },
    DenyTransfer {
        transfer_id: String,
        reply: Sender<Result<(), ServiceError>>,
    },
    CancelTransfer {
        transfer_id: String,
        reply: Sender<Result<(), ServiceError>>,
    },
    PushClipboard {
        offered_mimes: Vec<String>,
        secret_hint: Option<Vec<u8>>,
        mime_type: String,
        bytes: Vec<u8>,
        reply: Sender<Result<u32, ServiceError>>,
    },
    ConnectPeer {
        device_id: String,
        reply: Sender<Result<(), ServiceError>>,
    },
    RefreshDiscovery,
    Shutdown,
}

/// Starts `meridian-connect` on the calling thread's active `meridian_loop::Loop`.
///
/// # Errors
/// When the identity cannot be loaded or an enabled listener cannot bind.
pub fn start_on_current_loop(
    options: ServiceOptions,
    quit_on_shutdown: bool,
) -> Result<ServiceHandle, ServiceError> {
    let enabled = options.config.enabled;
    let inner = Arc::new(Mutex::new(build_service_inner(options)?));
    if enabled {
        start_network_tasks(&inner)?;
    }

    let (commands, rx) = async_channel::bounded::<Command>(128);
    let runner_inner = Arc::clone(&inner);
    meridian_loop::spawn(async move {
        run_command_loop(runner_inner, rx, quit_on_shutdown).await;
    });

    Ok(ServiceHandle { inner, commands })
}

fn build_service_inner(options: ServiceOptions) -> Result<ServiceInner, ServiceError> {
    let identity = Identity::load(&options.store)?;
    let paired_cache: HashMap<String, PairedDevice> = options
        .store
        .list()
        .into_iter()
        .map(|device| (device.id.clone(), device))
        .collect();
    let clipboard_config = ClipboardConfig {
        images_enabled: options.config.clipboard_images,
        max_mib: options.config.clipboard_max_mib,
    };
    let clipboard = ClipboardEngine::new(identity.device_id().to_owned(), clipboard_config);
    Ok(ServiceInner {
        identity,
        store: options.store,
        paired_cache,
        config: options.config,
        device_kind: options.device_kind,
        bind_addr: options.bind_addr,
        enable_mdns: options.enable_mdns,
        enable_tailscale_probe: options.enable_tailscale_probe,
        listen_port: 0,
        listener_stop: None,
        mdns_stop: None,
        mdns_refresh: None,
        reconnect_stop: None,
        reconnect_wake: None,
        pending_handshakes: PendingHandshakes::default(),
        next_session_id: 1,
        next_dial_token: 1,
        sessions: HashMap::new(),
        in_flight_dials: HashMap::new(),
        auto_dialing: HashMap::new(),
        reconnect_backoff: HashMap::new(),
        known_ports: HashMap::new(),
        discovery: DiscoveryCache::default(),
        active_pairing: None,
        pending_pair_request: None,
        outbound_pair_requests: HashMap::new(),
        pair_request_cooldowns: HashMap::new(),
        transfers: TransferRegistry::default(),
        last_progress_emit: HashMap::new(),
        incoming_transfers: HashMap::new(),
        outgoing_transfers: HashMap::new(),
        clipboard,
        subscribers: Vec::new(),
    })
}

async fn run_command_loop(
    inner: Arc<Mutex<ServiceInner>>,
    rx: Receiver<Command>,
    quit_on_shutdown: bool,
) {
    while let Ok(command) = rx.recv().await {
        if dispatch_command(&inner, command).await {
            if quit_on_shutdown {
                meridian_loop::quit();
            }
            break;
        }
    }
}

fn spawn_reply<T, Fut>(reply: Sender<Result<T, ServiceError>>, fut: Fut)
where
    T: 'static,
    Fut: std::future::Future<Output = Result<T, ServiceError>> + 'static,
{
    meridian_loop::spawn(async move {
        let _ = reply.send(fut.await).await;
    });
}

async fn dispatch_command(inner: &Arc<Mutex<ServiceInner>>, command: Command) -> bool {
    match command {
        Command::ApplyConfig(config, reply) => {
            let _ = reply.send(apply_config_inner(inner, config)).await;
        }
        Command::StartPairing(reply) => {
            let _ = reply.send(start_pairing_inner(inner)).await;
        }
        Command::AcceptPairingRequest { session_id, reply } => {
            let _ = reply
                .send(accept_pairing_request_inner(inner, &session_id))
                .await;
        }
        Command::CancelPairing { session_id, reply } => {
            cancel_pairing_inner(inner, &session_id);
            let _ = reply.send(Ok(())).await;
        }
        Command::RefreshDiscovery => trigger_mdns_refresh(inner),
        Command::Shutdown => {
            inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stop_network_tasks();
            return true;
        }
        other => dispatch_async_command(inner, other),
    }
    false
}

fn dispatch_async_command(inner: &Arc<Mutex<ServiceInner>>, command: Command) {
    let bg = Arc::clone(inner);
    match command {
        Command::PairWithAddress {
            address,
            port,
            code,
            reply,
        } => spawn_reply(reply, async move {
            pair_with_address_inner(&bg, &address, port, &code).await
        }),
        Command::RequestPairing {
            address,
            port,
            reply,
        } => spawn_reply(reply, async move {
            request_pairing_inner(&bg, address, port).await
        }),
        Command::ConfirmPairing {
            session_id,
            code,
            reply,
        } => spawn_reply(reply, async move {
            confirm_pairing_inner(&bg, &session_id, &code).await
        }),
        Command::SetDevicePolicy {
            device_id,
            file_sharing,
            clipboard,
            allow_streaming,
            reply,
        } => spawn_reply(reply, async move {
            set_device_policy_inner(&bg, &device_id, file_sharing, clipboard, allow_streaming).await
        }),
        Command::ForgetDevice { device_id, reply } => {
            spawn_reply(
                reply,
                async move { forget_device_inner(&bg, &device_id).await },
            );
        }
        other => dispatch_transfer_command(inner, other),
    }
}

fn dispatch_transfer_command(inner: &Arc<Mutex<ServiceInner>>, command: Command) {
    let bg = Arc::clone(inner);
    match command {
        Command::SendFiles {
            device_id,
            paths,
            reply,
        } => spawn_reply(reply, async move {
            send_files_inner(&bg, &device_id, paths).await
        }),
        Command::SendLink {
            device_id,
            url,
            text,
            reply,
        } => spawn_reply(reply, async move {
            send_link_inner(&bg, &device_id, url, text).await
        }),
        Command::AcceptTransfer { transfer_id, reply } => spawn_reply(reply, async move {
            accept_transfer_inner(&bg, &transfer_id).await
        }),
        Command::DenyTransfer { transfer_id, reply } => spawn_reply(reply, async move {
            deny_transfer_inner(&bg, &transfer_id).await
        }),
        Command::CancelTransfer { transfer_id, reply } => spawn_reply(reply, async move {
            cancel_transfer_inner(&bg, &transfer_id).await
        }),
        other => dispatch_session_command(inner, other),
    }
}

fn dispatch_session_command(inner: &Arc<Mutex<ServiceInner>>, command: Command) {
    let bg = Arc::clone(inner);
    match command {
        Command::PushClipboard {
            offered_mimes,
            secret_hint,
            mime_type,
            bytes,
            reply,
        } => spawn_reply(reply, async move {
            push_clipboard_inner(&bg, offered_mimes, secret_hint, mime_type, bytes).await
        }),
        Command::ConnectPeer { device_id, reply } => spawn_reply(reply, async move {
            ensure_session(&bg, &device_id).await.map(|_| ())
        }),
        _ => {}
    }
}

async fn set_device_policy_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
    file_sharing: FileSharePolicy,
    clipboard: ClipboardPolicy,
    allow_streaming: bool,
) -> Result<PairedDevice, ServiceError> {
    if parse_device_id(device_id).is_none() {
        return Err(ServiceError::InvalidArgument(
            "invalid device id".to_owned(),
        ));
    }
    let (store, mut device) = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(device) = guard.paired_cache.get(device_id).cloned() else {
            return Err(ServiceError::NotPaired(device_id.to_owned()));
        };
        (guard.store.clone(), device)
    };
    device.file_sharing = file_sharing;
    device.clipboard = clipboard;
    device.allow_streaming = allow_streaming;
    let to_save = device.clone();
    meridian_loop::off_thread(move || store.save(&to_save))
        .await
        .map_err(|_| ServiceError::Stopped)??;
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.paired_cache.insert(device.id.clone(), device.clone());
    guard.emit(&ServiceEvent::DevicesChanged);
    Ok(device)
}

async fn forget_device_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
) -> Result<bool, ServiceError> {
    if parse_device_id(device_id).is_none() {
        return Err(ServiceError::InvalidArgument(
            "invalid device id".to_owned(),
        ));
    }
    let store = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.paired_cache.remove(device_id);
        if let Some(session) = guard.sessions.remove(device_id) {
            session.stop.close();
        }
        guard.abort_peer_transfers(device_id, "device unpaired");
        guard.known_ports.remove(device_id);
        guard.reconnect_backoff.remove(device_id);
        guard.store.clone()
    };
    let id = device_id.to_owned();
    let removed = meridian_loop::off_thread(move || store.forget(&id))
        .await
        .map_err(|_| ServiceError::Stopped)??;
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.emit(&ServiceEvent::DevicesChanged);
    Ok(removed)
}

fn trigger_mdns_refresh(inner: &Arc<Mutex<ServiceInner>>) {
    let refresh = inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .mdns_refresh
        .clone();
    if let Some(refresh) = refresh {
        let _ = refresh.try_send(());
    }
}

fn apply_config_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    next: Connectivity,
) -> Result<(), ServiceError> {
    let (was_enabled, want_enabled) = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let was_enabled = guard.config.enabled;
        guard.clipboard.set_config(ClipboardConfig {
            images_enabled: next.clipboard_images,
            max_mib: next.clipboard_max_mib,
        });
        if was_enabled == next.enabled {
            guard.config = next;
            return Ok(());
        }
        (was_enabled, next.enabled)
    };
    if !was_enabled && want_enabled {
        start_network_tasks(inner)?;
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.config = next;
        guard.emit(&ServiceEvent::EnabledChanged(true));
    } else if was_enabled && !want_enabled {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.config = next;
        guard.stop_network_tasks();
        guard.emit(&ServiceEvent::EnabledChanged(false));
        guard.emit(&ServiceEvent::DevicesChanged);
        guard.emit(&ServiceEvent::DiscoveryChanged);
    }
    Ok(())
}
