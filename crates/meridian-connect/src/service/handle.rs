use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use async_channel::{Receiver, Sender};
use meridian_config::groups::Connectivity;
use meridian_paired::{ClipboardPolicy, FileSharePolicy, PairedDevice};

use super::{
    Command, OnlinePeer, PairingSessionInfo, ServiceError, ServiceEvent, ServiceInner,
    ServiceOptions, session::list_online_peers, start_on_current_loop,
};
use crate::{clipboard::ClipboardStatus, mdns::DiscoveredPeer, transfer::TransferRecord};

/// Bounded event subscriber channel capacity.
const EVENT_CHANNEL_CAPACITY: usize = 128;

/// Thread-safe handle to a running `meridian-connect` service instance.
#[derive(Clone)]
pub struct ServiceHandle {
    pub(super) inner: Arc<Mutex<ServiceInner>>,
    pub(super) commands: Sender<Command>,
}

/// Running service guard on a dedicated `meridian_loop::Loop` thread.
pub struct ThreadedService {
    handle: ServiceHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ThreadedService {
    /// Starts an isolated `meridian-connect` service on its own event-loop thread.
    ///
    /// # Errors
    /// When the identity key cannot be loaded or an enabled listener fails to bind.
    pub fn spawn(options: ServiceOptions) -> Result<Self, ServiceError> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("meridian-connect-node".to_owned())
            .spawn(move || {
                let mut main_loop = match meridian_loop::Loop::new() {
                    Ok(main_loop) => main_loop,
                    Err(error) => {
                        let _ = ready_tx.send(Err(ServiceError::Io(error)));
                        return;
                    }
                };
                match start_on_current_loop(options, true) {
                    Ok(handle) => {
                        let _ = ready_tx.send(Ok(handle));
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                }
                let _ = main_loop.run();
            })?;
        let handle = ready_rx.recv().map_err(|_| ServiceError::Stopped)??;
        Ok(Self {
            handle,
            thread: Some(thread),
        })
    }

    pub fn handle(&self) -> &ServiceHandle {
        &self.handle
    }
}

impl Drop for ThreadedService {
    fn drop(&mut self) {
        let _ = self.handle.commands.try_send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl ServiceHandle {
    pub fn subscribe(&self) -> Receiver<ServiceEvent> {
        let (tx, rx) = async_channel::bounded(EVENT_CHANNEL_CAPACITY);
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.subscribers.push(tx);
        rx
    }

    pub fn device_id(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .identity
            .device_id()
            .to_owned()
    }

    pub fn device_name(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .effective_name()
    }

    pub fn enabled(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .config
            .enabled
    }

    pub fn listen_port(&self) -> u16 {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .listen_port
    }

    pub fn is_locked(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clipboard
            .is_locked()
    }

    pub fn set_locked(&self, locked: bool) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.clipboard.set_locked(locked) {
            guard.emit(&ServiceEvent::LockStateChanged(locked));
        }
    }

    pub fn list_paired_devices(&self) -> Vec<PairedDevice> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut devices: Vec<PairedDevice> = guard.paired_cache.values().cloned().collect();
        devices.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        devices
    }

    pub fn list_discovered_devices(&self) -> Vec<DiscoveredPeer> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .discovery
            .peers(Instant::now())
    }

    pub fn list_online_devices(&self) -> Vec<OnlinePeer> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        list_online_peers(&guard.sessions, &guard.paired_cache)
    }

    pub fn list_transfers(&self) -> Vec<TransferRecord> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .transfers
            .list()
    }

    pub fn transfer(&self, id: &str) -> Option<TransferRecord> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .transfers
            .get(id)
    }

    pub fn clipboard_status(&self) -> ClipboardStatus {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clipboard
            .status()
    }

    pub fn clear_finished_transfers(&self) -> usize {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = guard.transfers.clear_finished();
        let count = removed.len();
        if !removed.is_empty() {
            for id in &removed {
                guard.last_progress_emit.remove(id);
            }
            guard.emit(&ServiceEvent::TransfersCleared(removed));
        }
        count
    }

    /// Updates per-device sharing capabilities in the trust store off-thread.
    ///
    /// # Errors
    /// When `device_id` is invalid, unknown, or cannot be saved.
    pub async fn set_device_policy(
        &self,
        device_id: &str,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    ) -> Result<PairedDevice, ServiceError> {
        self.ask(|reply| Command::SetDevicePolicy {
            device_id: device_id.to_owned(),
            file_sharing,
            clipboard,
            allow_streaming,
            reply,
        })
        .await
    }

    /// Unpairs `device_id`, tears down its live TCP session, aborts active
    /// transfers, and removes its trust file off-thread.
    ///
    /// # Errors
    /// When the device ID is invalid or removing the trust file fails.
    pub async fn forget_device(&self, device_id: &str) -> Result<bool, ServiceError> {
        self.ask(|reply| Command::ForgetDevice {
            device_id: device_id.to_owned(),
            reply,
        })
        .await
    }

    /// Applies updated `Connectivity` configuration, opening or closing the
    /// TCP listener and mDNS socket whenever `enabled` changes.
    ///
    /// # Errors
    /// When the service has stopped or binding the listener fails.
    pub async fn apply_config(&self, config: Connectivity) -> Result<(), ServiceError> {
        self.ask(|reply| Command::ApplyConfig(config, reply)).await
    }

    /// Opens a fresh 6-digit SPAKE2 pairing window on this device.
    ///
    /// # Errors
    /// When connectivity is disabled or CSPRNG fails.
    pub async fn start_pairing(&self) -> Result<PairingSessionInfo, ServiceError> {
        self.ask(Command::StartPairing).await
    }

    /// Approves a pending remote pairing request prompt, generating and
    /// arming a fresh 6-digit SPAKE2 pairing code for the local UI.
    ///
    /// # Errors
    /// When disabled, locked, or `session_id` does not match a pending request.
    pub async fn accept_pairing_request(
        &self,
        session_id: String,
    ) -> Result<PairingSessionInfo, ServiceError> {
        self.ask(|reply| Command::AcceptPairingRequest { session_id, reply })
            .await
    }

    /// Connects to `address:port` and completes 6-digit SPAKE2 pairing.
    ///
    /// # Errors
    /// When disabled, unreachable, or the code is rejected.
    pub async fn pair_with_address(
        &self,
        address: String,
        port: u16,
        code: String,
    ) -> Result<PairedDevice, ServiceError> {
        self.ask(|reply| Command::PairWithAddress {
            address,
            port,
            code,
            reply,
        })
        .await
    }

    /// Sends an unauthenticated pairing prompt request to `address:port` so
    /// the peer can display an approval prompt to its local user.
    ///
    /// # Errors
    /// When disabled, unreachable, or the request fails.
    pub async fn request_pairing(
        &self,
        address: String,
        port: u16,
    ) -> Result<String, ServiceError> {
        self.ask(|reply| Command::RequestPairing {
            address,
            port,
            reply,
        })
        .await
    }

    /// Completes an outbound pairing session with the 6-digit code shown on
    /// the peer.
    ///
    /// # Errors
    /// When the session is unknown or the code is rejected.
    pub async fn confirm_pairing(
        &self,
        session_id: String,
        code: String,
    ) -> Result<PairedDevice, ServiceError> {
        self.ask(|reply| Command::ConfirmPairing {
            session_id,
            code,
            reply,
        })
        .await
    }

    /// Cancels an active local, pending, or outbound pairing session.
    ///
    /// # Errors
    /// When the service has stopped.
    pub async fn cancel_pairing(&self, session_id: String) -> Result<(), ServiceError> {
        self.ask(|reply| Command::CancelPairing { session_id, reply })
            .await
    }

    /// Initiates a single-file, multi-file, or recursive folder transfer.
    ///
    /// # Errors
    /// When disabled, peer is unpaired/unreachable, or source validation fails.
    pub async fn send_files(
        &self,
        device_id: String,
        paths: Vec<PathBuf>,
    ) -> Result<String, ServiceError> {
        self.ask(|reply| Command::SendFiles {
            device_id,
            paths,
            reply,
        })
        .await
    }

    /// Sends a validated URL or text snippet to a paired peer.
    ///
    /// # Errors
    /// When disabled, peer is unpaired/unreachable, or the payload is invalid.
    pub async fn send_link(
        &self,
        device_id: String,
        url: Option<String>,
        text: Option<String>,
    ) -> Result<String, ServiceError> {
        self.ask(|reply| Command::SendLink {
            device_id,
            url,
            text,
            reply,
        })
        .await
    }

    /// Accepts a pending incoming transfer awaiting approval.
    ///
    /// # Errors
    /// When the transfer is unknown or not awaiting approval.
    pub async fn accept_transfer(&self, transfer_id: String) -> Result<(), ServiceError> {
        self.ask(|reply| Command::AcceptTransfer { transfer_id, reply })
            .await
    }

    /// Denies a pending incoming transfer awaiting approval.
    ///
    /// # Errors
    /// When the transfer is unknown or not awaiting approval.
    pub async fn deny_transfer(&self, transfer_id: String) -> Result<(), ServiceError> {
        self.ask(|reply| Command::DenyTransfer { transfer_id, reply })
            .await
    }

    /// Cancels an active incoming or outgoing transfer.
    ///
    /// # Errors
    /// When the transfer is unknown.
    pub async fn cancel_transfer(&self, transfer_id: String) -> Result<(), ServiceError> {
        self.ask(|reply| Command::CancelTransfer { transfer_id, reply })
            .await
    }

    /// Pushes a local clipboard offer to eligible online paired peers,
    /// returning the number of peers synced.
    ///
    /// # Errors
    /// When disabled, locked, secret-marked, unsupported, or oversized.
    pub async fn push_clipboard(
        &self,
        offered_mimes: Vec<String>,
        secret_hint: Option<Vec<u8>>,
        mime_type: String,
        bytes: Vec<u8>,
    ) -> Result<u32, ServiceError> {
        self.ask(|reply| Command::PushClipboard {
            offered_mimes,
            secret_hint,
            mime_type,
            bytes,
            reply,
        })
        .await
    }

    /// Opens an authenticated session to `device_id` if not already online.
    ///
    /// # Errors
    /// When disabled, unpaired, or unreachable.
    pub async fn connect_peer(&self, device_id: String) -> Result<(), ServiceError> {
        self.ask(|reply| Command::ConnectPeer { device_id, reply })
            .await
    }

    pub fn refresh_discovery(&self) {
        let _ = self.commands.try_send(Command::RefreshDiscovery);
    }

    pub fn shutdown(&self) {
        let _ = self.commands.try_send(Command::Shutdown);
    }

    async fn ask<T>(
        &self,
        build: impl FnOnce(Sender<Result<T, ServiceError>>) -> Command,
    ) -> Result<T, ServiceError> {
        let (tx, rx) = async_channel::bounded(1);
        self.commands
            .send(build(tx))
            .await
            .map_err(|_| ServiceError::Stopped)?;
        rx.recv().await.map_err(|_| ServiceError::Stopped)?
    }
}
