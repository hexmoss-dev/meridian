//! Connectivity settings: live `meridian-config` + `org.hexmoss.meridian.Connect`
//! wiring for device pairing, per-device capabilities, File Sharing, Clipboard,
//! Shelf, and optional Streaming as level-2 subpages.

pub mod backend;
pub mod client;
mod dialogs;
mod views;

use std::{path::PathBuf, rc::Rc};

use meridian_locale::tr;
use meridian_paired::{ClipboardPolicy, FileSharePolicy, Size};
use meridian_toolkit::{Sender, View, files};

use self::{
    backend::{
        ClipboardState, ConfigPatch, ConnectAdapter, ConnectError, ConnectivityState,
        DEFAULT_CONNECT_PORT, DiscoveredDevice, PairedDevice, PairingSession, ServiceSnapshot,
        StreamOption, TransportKind, UnitSyncResult, clean_device_name,
        clipboard_policy_from_index, clipboard_size_choices, file_policy_from_index,
    },
    client::LiveAdapter,
    dialogs::{PairByAddressForm, PairingModal},
};
use crate::{
    streaming::{self, Streaming},
    window::{Message as Shown, Page, Preload, SubpageView, Ui},
};

pub const SUBPAGE_FILE_SHARING: &str = "file-sharing";
pub const SUBPAGE_CLIPBOARD: &str = "clipboard";
pub const SUBPAGE_SHELF: &str = "shelf";
pub const SUBPAGE_STREAMING: &str = "streaming";
pub(super) const DEVICE_SUBPAGE_PREFIX: &str = "device:";
pub(super) const DEVICE_NAME_FIELD: &str = "connectivity-device-name";

#[derive(Clone, Debug)]
pub enum Message {
    HostAddresses {
        name: String,
        local: Vec<String>,
        tailscale: Option<String>,
    },
    LocalDevicesLoaded(Vec<PairedDevice>),
    DefaultDestinationLoaded(PathBuf),
    ServiceSnapshot(Box<ServiceSnapshot>),
    ServiceOffline,
    DevicesRefreshed(Vec<PairedDevice>),
    DiscoveryRefreshed(Vec<DiscoveredDevice>),
    ClipboardRefreshed(ClipboardState),
    UnitSyncFinished(UnitSyncResult),
    PanelRead(Option<streaming::Panel>),
    SetEnabled(bool),
    SetDeviceName(String),
    RefreshDiscovery,
    ChooseDestination,
    DestinationChosen(PathBuf),
    ResetDestination,
    SetClipboardTextOnly(bool),
    SetClipboardMaxSize(usize),
    SetShelfAutoShow(bool),
    SetShelfTopHover(bool),
    SetShelfDwellMs(u32),
    SetDeviceFileSharing(String, usize),
    SetDeviceClipboard(String, usize),
    SetDeviceStreaming(String, bool),
    DevicePolicyResult(Result<PairedDevice, ConnectError>),
    SetDeviceStreamSize(String, usize),
    SetDeviceStreamRate(String, usize),
    SetDeviceStreamQuality(String, usize),
    ForgetDevice(String),
    ForgetDeviceResult(bool),
    StartPairing,
    PairingStarted(Result<PairingSession, ConnectError>),
    OpenPairByAddress,
    RequestPairPeer {
        name: String,
        address: String,
        port: u16,
    },
    PairAddressInput(String),
    PairPortInput(String),
    PairCodeInput(String),
    RequestAddressCode,
    PairingRequested(Result<String, ConnectError>),
    SubmitPairByAddress,
    PairingCompleted(Result<PairedDevice, ConnectError>),
    AcceptIncomingPairing,
    PairingRequestAccepted {
        peer_name: String,
        result: Result<PairingSession, ConnectError>,
    },
    PairingStateChanged {
        session_id: String,
        state: String,
        peer_name: String,
    },
    ClosePairing,
}

pub struct Connectivity {
    sender: Sender<Shown>,
    adapter: Rc<dyn ConnectAdapter>,
    pub(super) state: ConnectivityState,
    pub(super) streaming: Option<Streaming>,
    panel: Option<streaming::Panel>,
    panel_requested: bool,
    pairing_modal: Option<PairingModal>,
    active_subpage: Option<String>,
    watch_started: bool,
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let streaming = (preload.streaming().is_some() || preload.streaming_pending())
        .then(|| Streaming::new(sender, preload));
    let panel = streaming.as_ref().and_then(Streaming::panel);
    let adapter: Rc<dyn ConnectAdapter> = Rc::new(LiveAdapter::new(sender));
    let state = ConnectivityState::from_config(adapter.read_config());
    Box::new(Connectivity::with_adapter(
        sender, adapter, state, streaming, panel,
    ))
}

impl Connectivity {
    pub(crate) fn with_adapter(
        sender: &Sender<Shown>,
        adapter: Rc<dyn ConnectAdapter>,
        state: ConnectivityState,
        streaming: Option<Streaming>,
        panel: Option<streaming::Panel>,
    ) -> Self {
        Self {
            sender: sender.clone(),
            adapter,
            state,
            streaming,
            panel,
            panel_requested: panel.is_some(),
            pairing_modal: None,
            active_subpage: None,
            watch_started: false,
        }
    }

    pub(super) fn effective_panel(&self) -> Option<streaming::Panel> {
        self.panel
            .or_else(|| self.streaming.as_ref().and_then(Streaming::panel))
    }

    fn ensure_streaming(&mut self) -> &mut Streaming {
        let sender = self.sender.clone();
        self.streaming
            .get_or_insert_with(|| Streaming::start(&sender))
    }

    fn ensure_panel(&mut self) {
        if self.panel_requested {
            return;
        }
        if let Some(panel) = self.streaming.as_ref().and_then(Streaming::panel) {
            self.panel = Some(panel);
            self.panel_requested = true;
            return;
        }
        self.panel_requested = true;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let panel = meridian_loop::off_thread(streaming::read_panel)
                .await
                .ok()
                .flatten();
            sender.send(Shown::Connectivity(Message::PanelRead(panel)));
        });
    }

    fn apply_config_patch(&mut self, patch: ConfigPatch) {
        patch.apply(&mut self.state.config);
        self.adapter.apply_config(patch);
    }

    fn choose_destination(&self) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let chosen = files::open(files::Asked::new(tr!("choose-a-folder")).folder(true)).await;
            if let Some(path) = chosen.ok().and_then(|paths| paths.into_iter().next()) {
                sender.send(Shown::Connectivity(Message::DestinationChosen(path)));
            }
        });
    }

    fn apply_device_policy(
        &mut self,
        id: &str,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    ) {
        if self
            .state
            .set_device_policy(id, file_sharing, clipboard, allow_streaming)
        {
            self.adapter
                .set_device_policy(id.to_owned(), file_sharing, clipboard, allow_streaming);
        }
    }

    fn apply_stream_option(&mut self, id: &str, option: StreamOption) {
        if self.state.set_device_stream_option(id, option) {
            self.adapter.set_device_stream_option(id.to_owned(), option);
        }
    }

    fn close_pairing_modal(&mut self, cancel_remote: bool) {
        if let Some(modal) = self.pairing_modal.take()
            && cancel_remote
            && let Some(session_id) = modal.active_session_id()
        {
            self.adapter.cancel_pairing(session_id.to_owned());
        }
    }

    fn update_config_message(&mut self, message: &Message) -> bool {
        match message {
            &Message::SetEnabled(enabled) => {
                self.apply_config_patch(ConfigPatch::Enabled(enabled));
                if !enabled {
                    self.close_pairing_modal(true);
                    self.state.discovered.clear();
                }
                self.adapter.set_service_enabled(enabled);
            }
            Message::SetDeviceName(name) => self.set_device_name(name),
            Message::ChooseDestination => self.choose_destination(),
            Message::DestinationChosen(path) => {
                let value = path.to_string_lossy().into_owned();
                self.apply_config_patch(ConfigPatch::ReceiveDir(value));
            }
            Message::ResetDestination => {
                self.apply_config_patch(ConfigPatch::ReceiveDir(String::new()));
            }
            &Message::SetClipboardTextOnly(text_only) => {
                self.apply_config_patch(ConfigPatch::ClipboardImages(!text_only));
            }
            &Message::SetClipboardMaxSize(at) => {
                let offered = clipboard_size_choices(self.state.config.clipboard_max_mib);
                if let Some(&size) = offered.get(at) {
                    self.apply_config_patch(ConfigPatch::ClipboardMaxMib(size));
                }
            }
            &Message::SetShelfAutoShow(on) => {
                self.apply_config_patch(ConfigPatch::ShelfAutoShow(on));
            }
            &Message::SetShelfTopHover(on) => {
                self.apply_config_patch(ConfigPatch::ShelfHoverEdge(on));
            }
            &Message::SetShelfDwellMs(ms) => {
                self.apply_config_patch(ConfigPatch::ShelfDwellMs(ms));
            }
            _ => return false,
        }
        true
    }

    fn set_device_name(&mut self, raw: &str) {
        let cleaned = clean_device_name(raw);
        let stored = if cleaned == self.state.host_name {
            String::new()
        } else {
            cleaned
        };
        self.apply_config_patch(ConfigPatch::DeviceName(stored));
    }

    fn update_device_policy_message(&mut self, message: &Message) -> bool {
        match message {
            Message::SetDeviceFileSharing(id, at) => {
                if let Some(dev) = self.state.device(id).cloned() {
                    self.apply_device_policy(
                        id,
                        file_policy_from_index(*at),
                        dev.clipboard,
                        dev.allow_streaming,
                    );
                }
            }
            Message::SetDeviceClipboard(id, at) => {
                if let Some(dev) = self.state.device(id).cloned() {
                    self.apply_device_policy(
                        id,
                        dev.file_sharing,
                        clipboard_policy_from_index(*at),
                        dev.allow_streaming,
                    );
                }
            }
            Message::SetDeviceStreaming(id, allow) => {
                if let Some(dev) = self.state.device(id).cloned() {
                    self.apply_device_policy(id, dev.file_sharing, dev.clipboard, *allow);
                }
            }
            Message::DevicePolicyResult(Ok(device)) => {
                self.state.apply_policy_reply(device.clone());
            }
            Message::DevicePolicyResult(Err(_)) => {
                self.sender
                    .send(Shown::Toast(tr!("connectivity-could-not-update-device")));
                self.adapter.refresh_snapshot();
            }
            _ => return false,
        }
        true
    }

    fn update_device_stream_or_forget(&mut self, message: &Message) -> bool {
        match message {
            Message::SetDeviceStreamSize(id, at) => {
                let size = Size::ALL.get(*at).copied().unwrap_or_default();
                self.apply_stream_option(id, StreamOption::Size(size));
            }
            Message::SetDeviceStreamRate(id, at) => {
                let panel_hz = self.effective_panel().map_or(60_000, |p| p.millihertz);
                let rate = at
                    .checked_sub(1)
                    .and_then(|idx| streaming::rates(panel_hz).get(idx).copied());
                self.apply_stream_option(id, StreamOption::Rate(rate));
            }
            Message::SetDeviceStreamQuality(id, at) => {
                let quality = streaming::QUALITIES.get(*at).copied().unwrap_or_default();
                self.apply_stream_option(id, StreamOption::Quality(quality));
            }
            Message::ForgetDevice(id) => {
                if self.state.forget_device(id) {
                    self.adapter.forget_device(id.clone());
                }
            }
            Message::ForgetDeviceResult(false) => {
                self.sender
                    .send(Shown::Toast(tr!("connectivity-could-not-forget-device")));
                self.adapter.refresh_snapshot();
            }
            Message::ForgetDeviceResult(true) => {}
            _ => return false,
        }
        true
    }

    fn update_pairing_form_message(&mut self, message: &Message) -> bool {
        match message {
            Message::OpenPairByAddress => {
                self.pairing_modal = Some(PairingModal::PairByAddress(PairByAddressForm::empty()));
            }
            Message::RequestPairPeer {
                name,
                address,
                port,
            } => {
                let form = PairByAddressForm::for_peer(name.clone(), address.clone(), *port);
                self.pairing_modal = Some(PairingModal::PairByAddress(form));
                self.adapter.request_pairing(address.clone(), *port);
            }
            Message::PairAddressInput(text) => self.edit_pair_form(|f| f.address.clone_from(text)),
            Message::PairPortInput(text) => self.edit_pair_form(|f| f.port.clone_from(text)),
            Message::PairCodeInput(text) => self.edit_pair_form(|f| f.code.clone_from(text)),
            Message::RequestAddressCode => self.request_address_code(),
            Message::PairingRequested(result) => self.handle_pairing_requested(result),
            Message::SubmitPairByAddress => self.submit_pair_by_address(),
            Message::PairingCompleted(result) => self.handle_pairing_completed(result),
            _ => return false,
        }
        true
    }

    fn edit_pair_form(&mut self, edit: impl FnOnce(&mut PairByAddressForm)) {
        if let Some(PairingModal::PairByAddress(form)) = &mut self.pairing_modal {
            edit(form);
            form.error = None;
        }
    }

    fn update_pairing_session_message(&mut self, message: &Message) -> bool {
        match message {
            Message::StartPairing => {
                self.pairing_modal = Some(PairingModal::Starting);
                self.adapter.start_pairing();
            }
            Message::PairingStarted(Ok(session)) => {
                self.pairing_modal = Some(PairingModal::ShowCode {
                    session_id: session.session_id.clone(),
                    code: session.code.clone(),
                    expires_at: session.expires_at,
                    peer_name: None,
                    failed: false,
                });
            }
            Message::PairingStarted(Err(error)) => {
                self.pairing_modal = Some(PairingModal::Failed(error.user_message()));
            }
            Message::AcceptIncomingPairing => self.accept_incoming_pairing(),
            Message::PairingRequestAccepted { peer_name, result } => {
                self.handle_pairing_request_accepted(peer_name, result);
            }
            Message::PairingStateChanged {
                session_id,
                state,
                peer_name,
            } => self.handle_pairing_state_changed(session_id, state, peer_name),
            Message::ClosePairing => self.close_pairing_modal(true),
            _ => return false,
        }
        true
    }

    fn request_address_code(&mut self) {
        let Some(PairingModal::PairByAddress(form)) = &mut self.pairing_modal else {
            return;
        };
        if !form.can_request_code() {
            return;
        }
        let port = form.parsed_port().unwrap_or(DEFAULT_CONNECT_PORT);
        let address = form.address.trim().to_owned();
        form.busy = true;
        form.error = None;
        self.adapter.request_pairing(address, port);
    }

    fn handle_pairing_requested(&mut self, result: &Result<String, ConnectError>) {
        let Some(PairingModal::PairByAddress(form)) = &mut self.pairing_modal else {
            return;
        };
        form.busy = false;
        match result {
            Ok(session_id) => {
                form.session_id = Some(session_id.clone());
                form.error = None;
            }
            Err(error) => {
                form.error = Some(error.user_message());
            }
        }
    }

    fn submit_pair_by_address(&mut self) {
        let Some(PairingModal::PairByAddress(form)) = &mut self.pairing_modal else {
            return;
        };
        if !form.can_submit() {
            return;
        }
        let code = form.normalized_code();
        form.busy = true;
        form.error = None;
        if let Some(session_id) = form.session_id.clone() {
            self.adapter.confirm_pairing(session_id, code);
        } else {
            let address = form.address.trim().to_owned();
            let port = form.parsed_port().unwrap_or(DEFAULT_CONNECT_PORT);
            self.adapter.pair_with_address(address, port, code);
        }
    }

    fn handle_pairing_completed(&mut self, result: &Result<PairedDevice, ConnectError>) {
        match result {
            Ok(device) => {
                self.pairing_modal = None;
                self.state.upsert_device(device.clone());
                self.sender.send(Shown::Toast(tr!(
                    "connectivity-device-paired",
                    device = &device.name
                )));
            }
            Err(error) => {
                if let Some(PairingModal::PairByAddress(form)) = &mut self.pairing_modal {
                    form.busy = false;
                    form.error = Some(error.user_message());
                }
            }
        }
    }

    fn accept_incoming_pairing(&mut self) {
        let Some(PairingModal::IncomingRequest {
            session_id,
            peer_name,
            accepting,
        }) = &mut self.pairing_modal
        else {
            return;
        };
        if *accepting {
            return;
        }
        *accepting = true;
        self.adapter
            .accept_pairing_request(session_id.clone(), peer_name.clone());
    }

    fn handle_pairing_request_accepted(
        &mut self,
        peer_name: &str,
        result: &Result<PairingSession, ConnectError>,
    ) {
        match result {
            Ok(session) => {
                self.pairing_modal = Some(PairingModal::ShowCode {
                    session_id: session.session_id.clone(),
                    code: session.code.clone(),
                    expires_at: session.expires_at,
                    peer_name: (!peer_name.is_empty()).then(|| peer_name.to_owned()),
                    failed: false,
                });
            }
            Err(error) => {
                self.pairing_modal = Some(PairingModal::Failed(error.user_message()));
            }
        }
    }

    fn handle_pairing_state_changed(&mut self, session_id: &str, state: &str, peer_name: &str) {
        match state {
            "requested" => {
                self.pairing_modal = Some(PairingModal::IncomingRequest {
                    session_id: session_id.to_owned(),
                    peer_name: peer_name.to_owned(),
                    accepting: false,
                });
            }
            "paired" => self.finish_paired_session(session_id, peer_name),
            "failed" => {
                if let Some(PairingModal::ShowCode {
                    session_id: active,
                    failed,
                    ..
                }) = &mut self.pairing_modal
                    && active == session_id
                {
                    *failed = true;
                }
            }
            "canceled" => {
                let matches = self
                    .pairing_modal
                    .as_ref()
                    .and_then(PairingModal::active_session_id)
                    .is_some_and(|active| session_id.is_empty() || active == session_id);
                if matches {
                    self.pairing_modal = None;
                }
            }
            _ => {}
        }
    }

    fn finish_paired_session(&mut self, session_id: &str, peer_name: &str) {
        let matches = self
            .pairing_modal
            .as_ref()
            .and_then(PairingModal::active_session_id)
            .is_some_and(|active| active == session_id);
        if !matches {
            return;
        }
        self.pairing_modal = None;
        if !peer_name.is_empty() {
            self.sender.send(Shown::Toast(tr!(
                "connectivity-device-paired",
                device = peer_name
            )));
        }
    }

    fn update_service_message(&mut self, message: &Message) {
        match message {
            Message::HostAddresses {
                name,
                local,
                tailscale,
            } => {
                self.state
                    .set_fallback_addresses(name.clone(), local.clone(), tailscale.clone());
            }
            Message::LocalDevicesLoaded(devices) => {
                if !self.state.service_online {
                    self.state.devices.clone_from(devices);
                }
            }
            Message::DefaultDestinationLoaded(path) => {
                self.state.set_default_receive_dir(path.clone());
            }
            Message::ServiceSnapshot(snapshot) => self.state.apply_snapshot((**snapshot).clone()),
            Message::ServiceOffline => {
                self.state.service_online = false;
                self.state.discovered.clear();
                for device in &mut self.state.devices {
                    device.online = false;
                    device.transport = TransportKind::Offline;
                }
            }
            Message::DevicesRefreshed(devices) => self.state.devices.clone_from(devices),
            Message::DiscoveryRefreshed(discovered) => {
                self.state.discovered.clone_from(discovered);
            }
            Message::ClipboardRefreshed(clipboard) => self.state.clipboard = clipboard.clone(),
            Message::UnitSyncFinished(UnitSyncResult::Failed) => {
                self.sender
                    .send(Shown::Toast(tr!("connectivity-could-not-change-service")));
            }
            &Message::PanelRead(panel) => self.panel = panel,
            Message::RefreshDiscovery => self.adapter.refresh_discovery(),
            _ => {}
        }
    }

    fn update_connectivity(&mut self, message: &Message) {
        if self.update_config_message(message)
            || self.update_device_policy_message(message)
            || self.update_device_stream_or_forget(message)
            || self.update_pairing_form_message(message)
            || self.update_pairing_session_message(message)
        {
            return;
        }
        self.update_service_message(message);
    }
}

impl Page for Connectivity {
    fn update(&mut self, ui: &Ui, message: &Shown) {
        match message {
            Shown::Connectivity(message) => self.update_connectivity(message),
            Shown::Refresh => self.state.config = self.adapter.read_config(),
            Shown::Streaming(streaming::Message::Ready(initial)) => {
                self.panel = initial.panel.or(self.panel);
                if let Some(streaming) = self.streaming.as_mut() {
                    streaming.update(ui, message);
                } else {
                    self.streaming = Some(Streaming::from_initial(&self.sender, initial, false));
                }
            }
            Shown::Streaming(_) => {
                if ui.availability().streaming || self.streaming.is_some() {
                    self.ensure_streaming().update(ui, message);
                }
            }
            Shown::Escape => {
                if self.pairing_modal.is_some() {
                    self.close_pairing_modal(true);
                } else if let Some(streaming) = self.streaming.as_mut() {
                    streaming.update(ui, message);
                }
            }
            _ => {}
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        self.landing_view(ui)
    }

    fn subpage(&self, ui: &Ui, id: &str) -> Option<SubpageView> {
        match id {
            SUBPAGE_FILE_SHARING => Some(self.file_sharing_subpage()),
            SUBPAGE_CLIPBOARD => Some(self.clipboard_subpage()),
            SUBPAGE_SHELF => Some(self.shelf_subpage()),
            SUBPAGE_STREAMING => self
                .streaming
                .as_ref()
                .map(|streaming| SubpageView::new(tr!("streaming"), streaming.view(ui))),
            other => other
                .strip_prefix(DEVICE_SUBPAGE_PREFIX)
                .and_then(|device_id| self.device_subpage(ui, device_id)),
        }
    }

    fn subpage_changed(&mut self, ui: &Ui, id: Option<&str>) {
        let was_streaming = self.active_subpage.as_deref() == Some(SUBPAGE_STREAMING);
        let is_streaming = id == Some(SUBPAGE_STREAMING);
        self.active_subpage = id.map(ToOwned::to_owned);
        if id.is_some_and(|sub| sub.starts_with(DEVICE_SUBPAGE_PREFIX))
            && ui.availability().streaming
        {
            self.ensure_panel();
        }
        if is_streaming && ui.availability().streaming {
            let streaming = self.ensure_streaming();
            if !was_streaming {
                streaming.showing(true);
            }
        } else if was_streaming
            && !is_streaming
            && let Some(streaming) = self.streaming.as_mut()
        {
            streaming.showing(false);
        }
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        if let Some(modal) = &self.pairing_modal {
            return Some(dialogs::view(ui, modal, &self.state));
        }
        self.streaming
            .as_ref()
            .and_then(|streaming| streaming.dialog(ui))
    }

    fn showing(&mut self, shown: bool) {
        if shown {
            self.state.config = self.adapter.read_config();
            if self.watch_started {
                self.adapter.refresh_snapshot();
            } else {
                self.watch_started = true;
                self.adapter.start_watching();
            }
        }
        let streaming_active = shown && self.active_subpage.as_deref() == Some(SUBPAGE_STREAMING);
        if let Some(streaming) = self.streaming.as_mut()
            && (streaming_active || !shown)
        {
            streaming.showing(streaming_active);
        }
    }
}

#[cfg(test)]
mod tests;
