use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

use meridian_config::{Store, Writer, groups};
use meridian_locale::tr;
use meridian_loop::bus::owned;
use meridian_pages::Availability;
use meridian_paired::{
    ClipboardPolicy, DeviceKind, FileSharePolicy, List, Machine, PairedStore, Quality, Size,
    device_id_for_key,
};
use meridian_toolkit::{
    App, Body, Context, Page as ToolkitPage, Sender, Widget, testing::AppDriver,
};
use zbus::{OwnedVariant, object_server::SignalEmitter};

use super::{
    Connectivity, Message, SUBPAGE_CLIPBOARD, SUBPAGE_FILE_SHARING, SUBPAGE_SHELF,
    backend::{
        ClipboardState, ConfigPatch, ConnectAdapter, ConnectError, ConnectivityState,
        DEFAULT_CONNECT_PORT, DiscoveredDevice, PairedDevice, PairingSession, ServiceSnapshot,
        StreamOption, TransportKind, UnitSyncResult, clipboard_size_choices, display_path,
        normalize_code, parse_port,
    },
    client::{
        CONNECT_BUS, CONNECT_PATH, accept_pairing_request, apply_stream_option_in_store,
        cancel_pairing, confirm_pairing, fetch_snapshot, forget_device, forget_on_bus_or_store,
        pair_with_address, refresh_discovery, request_pairing, set_device_policy, set_unit_enabled,
        update_policy_on_bus_or_store, watch_connect_bus_with,
    },
    views::device_kind_icon,
};
use crate::{
    streaming::Panel,
    window::{Message as Shown, Page, Ui},
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordedCall {
    Config(ConfigPatch),
    ServiceEnabled(bool),
    StartWatching,
    RefreshSnapshot,
    RefreshDiscovery,
    PairWithAddress(String, u16, String),
    RequestPairing(String, u16),
    AcceptPairingRequest(String, String),
    ConfirmPairing(String, String),
    CancelPairing(String),
    SetDevicePolicy(String, FileSharePolicy, ClipboardPolicy, bool),
    ForgetDevice(String),
    SetDeviceStreamOption(String, StreamOption),
}

struct MockAdapter {
    config: RefCell<groups::Connectivity>,
    calls: RefCell<Vec<RecordedCall>>,
}

impl MockAdapter {
    fn new(config: groups::Connectivity) -> Rc<Self> {
        Rc::new(Self {
            config: RefCell::new(config),
            calls: RefCell::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.borrow().clone()
    }

    fn clear_calls(&self) {
        self.calls.borrow_mut().clear();
    }
}

impl ConnectAdapter for MockAdapter {
    fn read_config(&self) -> groups::Connectivity {
        self.config.borrow().clone()
    }

    fn apply_config(&self, patch: ConfigPatch) {
        patch.apply(&mut self.config.borrow_mut());
        self.calls.borrow_mut().push(RecordedCall::Config(patch));
    }

    fn set_service_enabled(&self, enabled: bool) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::ServiceEnabled(enabled));
    }

    fn start_watching(&self) {
        self.calls.borrow_mut().push(RecordedCall::StartWatching);
    }

    fn refresh_snapshot(&self) {
        self.calls.borrow_mut().push(RecordedCall::RefreshSnapshot);
    }

    fn refresh_discovery(&self) {
        self.calls.borrow_mut().push(RecordedCall::RefreshDiscovery);
    }

    fn pair_with_address(&self, address: String, port: u16, code: String) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::PairWithAddress(address, port, code));
    }

    fn request_pairing(&self, address: String, port: u16) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::RequestPairing(address, port));
    }

    fn accept_pairing_request(&self, session_id: String, peer_name: String) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::AcceptPairingRequest(session_id, peer_name));
    }

    fn confirm_pairing(&self, session_id: String, code: String) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::ConfirmPairing(session_id, code));
    }

    fn cancel_pairing(&self, session_id: String) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::CancelPairing(session_id));
    }

    fn set_device_policy(
        &self,
        device_id: String,
        file_sharing: FileSharePolicy,
        clipboard: ClipboardPolicy,
        allow_streaming: bool,
    ) {
        self.calls.borrow_mut().push(RecordedCall::SetDevicePolicy(
            device_id,
            file_sharing,
            clipboard,
            allow_streaming,
        ));
    }

    fn forget_device(&self, device_id: String) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::ForgetDevice(device_id));
    }

    fn set_device_stream_option(&self, device_id: String, option: StreamOption) {
        self.calls
            .borrow_mut()
            .push(RecordedCall::SetDeviceStreamOption(device_id, option));
    }
}

struct ConnectivityHarness {
    page: Connectivity,
    ui: Ui,
    subpage: Option<String>,
    toasts: Vec<String>,
}

impl ConnectivityHarness {
    fn new(
        adapter: Rc<MockAdapter>,
        state: ConnectivityState,
        streaming_available: bool,
        sender: &Sender<Shown>,
    ) -> Self {
        let mut ui = Ui::default();
        ui.set_availability(Availability {
            streaming: streaming_available,
            bluetooth: true,
            wifi: true,
        });
        let panel = streaming_available.then_some(Panel {
            width: 1920,
            height: 1080,
            millihertz: 120_000,
        });
        let adapter: Rc<dyn ConnectAdapter> = adapter;
        Self {
            page: Connectivity::with_adapter(sender, adapter, state, None, panel),
            ui,
            subpage: None,
            toasts: Vec::new(),
        }
    }
}

impl App for ConnectivityHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        match message {
            Shown::PushSubpage(id) => {
                self.subpage = Some(id);
                self.page.subpage_changed(&self.ui, self.subpage.as_deref());
            }
            Shown::PopSubpage => {
                self.subpage = None;
                self.page.subpage_changed(&self.ui, None);
            }
            Shown::Toast(text) => self.toasts.push(text),
            Shown::Both(messages) => {
                for msg in messages.iter() {
                    self.update(msg.clone());
                }
            }
            other => self.page.update(&self.ui, &other),
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        let page = match self.subpage.as_deref() {
            Some(id) => match self.page.subpage(&self.ui, id) {
                Some(sub) => ToolkitPage::scrolled(sub.content)
                    .title(sub.title)
                    .back(Shown::PopSubpage),
                None => ToolkitPage::scrolled(self.page.view(&self.ui)),
            },
            None => ToolkitPage::scrolled(self.page.view(&self.ui)),
        };
        let mut body = Body::page(page);
        if let Some(dialog) = self.page.dialog(&self.ui) {
            body = body.over([dialog.key("dialog")]);
        }
        body
    }
}

fn sample_device(id: &str, name: &str) -> PairedDevice {
    PairedDevice {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: DeviceKind::Tablet,
        lan_addresses: vec!["192.168.1.50".to_owned()],
        tailscale_addresses: vec!["100.64.0.20".to_owned()],
        last_seen: 1_700_000_000,
        online: true,
        transport: TransportKind::Lan,
        file_sharing: FileSharePolicy::Ask,
        clipboard: ClipboardPolicy::Off,
        allow_streaming: false,
        stream_size: Size::Automatic,
        stream_millihertz: None,
        stream_quality: Quality::Automatic,
        stream_qualities: Some(true),
    }
}

fn sample_state(config: groups::Connectivity) -> ConnectivityState {
    let mut state = ConnectivityState::from_config(config);
    state.host_name = "workstation".to_owned();
    state.addresses = vec!["192.168.1.42".to_owned(), "100.64.0.10".to_owned()];
    state.devices = vec![sample_device("tablet-1", "Tablet")];
    state.discovered = vec![DiscoveredDevice {
        id: "laptop-9".to_owned(),
        name: "Laptop".to_owned(),
        kind: DeviceKind::Laptop,
        address: "192.168.1.88".to_owned(),
        port: DEFAULT_CONNECT_PORT,
        paired: false,
    }];
    state
}

#[test]
fn defaults_and_helpers_match_connectivity_spec() {
    let state = ConnectivityState::from_config(groups::Connectivity::default());
    assert!(!state.config.enabled);
    assert!(state.receive_dir_path().ends_with("Meridian"));
    assert!(state.config.clipboard_images);
    assert_eq!(state.config.clipboard_max_mib, 16);
    assert!(state.config.shelf_auto_show);
    assert!(state.config.shelf_hover_edge);
    assert_eq!(state.config.shelf_dwell_ms, 250);

    let home = meridian_dirs::home();
    assert_eq!(display_path(&home), "~");
    assert_eq!(
        display_path(&home.join("Downloads/Meridian")),
        "~/Downloads/Meridian"
    );
    assert_eq!(
        display_path(&PathBuf::from("/var/tmp/shared")),
        "/var/tmp/shared"
    );
    assert_eq!(parse_port(""), Some(DEFAULT_CONNECT_PORT));
    assert_eq!(parse_port("48000"), Some(48000));
    assert_eq!(parse_port("0"), None);
    assert_eq!(normalize_code("482 917"), "482917");
    assert_eq!(clipboard_size_choices(16), vec![4, 8, 16, 32, 64]);
    assert_eq!(clipboard_size_choices(24), vec![4, 8, 16, 24, 32, 64]);
}

#[test]
fn transport_kind_classifies_lan_tailscale_and_offline_addresses() {
    assert_eq!(TransportKind::classify(""), TransportKind::Offline);
    assert_eq!(TransportKind::classify("   "), TransportKind::Offline);
    assert_eq!(
        TransportKind::classify("100.64.0.10"),
        TransportKind::Tailscale
    );
    assert_eq!(
        TransportKind::classify("fd7a:115c:a1e0::1"),
        TransportKind::Tailscale
    );
    assert_eq!(
        TransportKind::classify("laptop.tail1234.ts.net"),
        TransportKind::Tailscale
    );
    assert_eq!(TransportKind::classify("192.168.1.42"), TransportKind::Lan);
    assert_eq!(
        TransportKind::from_wire(false, "tailscale"),
        TransportKind::Offline
    );
    assert_eq!(
        TransportKind::from_wire(true, "tailscale"),
        TransportKind::Tailscale
    );
}

#[test]
fn config_patches_persist_all_connectivity_fields_through_meridian_config_writer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let writer = Writer::start().expect("start writer");
    let patches = [
        ConfigPatch::Enabled(true),
        ConfigPatch::DeviceName("Studio Desk".to_owned()),
        ConfigPatch::ReceiveDir("/tmp/incoming".to_owned()),
        ConfigPatch::ClipboardImages(false),
        ConfigPatch::ClipboardMaxMib(32),
        ConfigPatch::ShelfHoverEdge(false),
        ConfigPatch::ShelfAutoShow(false),
        ConfigPatch::ShelfDwellMs(600),
    ];
    for patch in patches {
        writer.update(
            store.clone(),
            move |cfg: &mut groups::Connectivity| patch.apply(cfg),
            |result| {
                result.expect("write connectivity config");
            },
        );
    }
    drop(writer);
    let loaded = Store::at(dir.path()).get::<groups::Connectivity>();
    assert!(loaded.enabled);
    assert_eq!(loaded.device_name, "Studio Desk");
    assert_eq!(loaded.receive_dir, "/tmp/incoming");
    assert!(!loaded.clipboard_images);
    assert_eq!(loaded.clipboard_max_mib, 32);
    assert!(!loaded.shelf_hover_edge);
    assert!(!loaded.shelf_auto_show);
    assert_eq!(loaded.shelf_dwell_ms, 600);
}

#[test]
fn connectivity_hides_streaming_controls_when_stream_package_is_absent() {
    let adapter = MockAdapter::new(groups::Connectivity::default());
    let without_stream = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(
            Rc::clone(&adapter),
            sample_state(adapter.read_config()),
            false,
            &sender,
        )
    });
    assert!(without_stream.shows("Enable Connectivity"));
    assert!(without_stream.shows("workstation"));
    assert!(without_stream.shows("192.168.1.42 · 100.64.0.10"));
    assert!(without_stream.shows("Paired Devices"));
    assert!(without_stream.shows("Tablet"));
    assert!(without_stream.shows("File Sharing"));
    assert!(without_stream.shows("Clipboard"));
    assert!(without_stream.shows("Shelf"));
    assert!(!without_stream.shows("Streaming"));

    let with_stream = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(
            Rc::clone(&adapter),
            sample_state(adapter.read_config()),
            true,
            &sender,
        )
    });
    assert!(with_stream.shows("Streaming"));
}

#[test]
fn connectivity_subpages_write_config_patches_through_adapter() {
    let adapter = MockAdapter::new(groups::Connectivity::default());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(
            Rc::clone(&adapter),
            sample_state(adapter.read_config()),
            true,
            &sender,
        )
    });

    app.send(Shown::Connectivity(Message::SetEnabled(true)));
    app.send(Shown::Connectivity(Message::SetDeviceName(
        "My Workstation".to_owned(),
    )));
    assert!(app.with(|h| h.page.state.config.enabled));
    assert!(app.shows("Discoverable on local network"));
    assert!(app.shows("Nearby Devices"));
    assert!(app.shows("Laptop"));
    assert_eq!(
        adapter.calls(),
        vec![
            RecordedCall::Config(ConfigPatch::Enabled(true)),
            RecordedCall::ServiceEnabled(true),
            RecordedCall::Config(ConfigPatch::DeviceName("My Workstation".to_owned())),
        ]
    );
    adapter.clear_calls();

    app.send(Shown::Connectivity(Message::RefreshDiscovery));
    assert_eq!(adapter.calls(), vec![RecordedCall::RefreshDiscovery]);
    adapter.clear_calls();

    app.send(Shown::PushSubpage(SUBPAGE_FILE_SHARING.to_owned()));
    assert!(app.shows("Destination Folder"));
    app.send(Shown::Connectivity(Message::DestinationChosen(
        PathBuf::from("/tmp/meridian-incoming"),
    )));
    assert!(app.shows("/tmp/meridian-incoming"));
    app.send(Shown::Connectivity(Message::ResetDestination));
    assert!(!app.with(|h| h.page.state.has_custom_receive_dir()));
    assert_eq!(
        adapter.calls(),
        vec![
            RecordedCall::Config(ConfigPatch::ReceiveDir("/tmp/meridian-incoming".to_owned())),
            RecordedCall::Config(ConfigPatch::ReceiveDir(String::new())),
        ]
    );
    adapter.clear_calls();

    app.send(Shown::PushSubpage(SUBPAGE_CLIPBOARD.to_owned()));
    assert!(app.shows("Clipboard Sync"));
    assert!(app.shows("Text Only"));
    assert!(app.shows("Maximum Size"));
    app.send(Shown::Connectivity(Message::ClipboardRefreshed(
        ClipboardState {
            locked: true,
            images_enabled: true,
            max_mib: 16,
            last_sync_peer: None,
            last_sync_at: 0,
            last_mime: None,
        },
    )));
    assert!(app.shows("Paused while screen is locked"));
    app.send(Shown::Connectivity(Message::SetClipboardTextOnly(true)));
    app.send(Shown::Connectivity(Message::SetClipboardMaxSize(3)));
    assert_eq!(
        adapter.calls(),
        vec![
            RecordedCall::Config(ConfigPatch::ClipboardImages(false)),
            RecordedCall::Config(ConfigPatch::ClipboardMaxMib(32)),
        ]
    );
    adapter.clear_calls();

    app.send(Shown::PushSubpage(SUBPAGE_SHELF.to_owned()));
    assert!(app.shows("Auto-Show on Receive"));
    assert!(app.shows("Top-Edge Hover"));
    assert!(app.shows("Hover Delay"));
    app.send(Shown::Connectivity(Message::SetShelfAutoShow(false)));
    app.send(Shown::Connectivity(Message::SetShelfTopHover(false)));
    app.send(Shown::Connectivity(Message::SetShelfDwellMs(500)));
    assert_eq!(
        adapter.calls(),
        vec![
            RecordedCall::Config(ConfigPatch::ShelfAutoShow(false)),
            RecordedCall::Config(ConfigPatch::ShelfHoverEdge(false)),
            RecordedCall::Config(ConfigPatch::ShelfDwellMs(500)),
        ]
    );
}

#[test]
fn connectivity_device_subpage_updates_policies_stream_options_and_forgets() {
    let adapter = MockAdapter::new(groups::Connectivity::default());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(
            Rc::clone(&adapter),
            sample_state(adapter.read_config()),
            true,
            &sender,
        )
    });

    app.press("Tablet");
    assert!(app.shows("File Sharing"));
    assert!(app.shows("Clipboard Direction"));
    assert!(app.shows("Allow Streaming to This Computer"));
    assert!(app.shows("Size"));
    assert!(app.shows("Refresh Rate"));
    assert!(app.shows("Quality"));
    app.send(Shown::Connectivity(Message::SetDeviceFileSharing(
        "tablet-1".to_owned(),
        1,
    )));
    app.send(Shown::Connectivity(Message::SetDeviceClipboard(
        "tablet-1".to_owned(),
        3,
    )));
    app.send(Shown::Connectivity(Message::SetDeviceStreaming(
        "tablet-1".to_owned(),
        true,
    )));
    app.send(Shown::Connectivity(Message::SetDeviceStreamSize(
        "tablet-1".to_owned(),
        3,
    )));
    app.send(Shown::Connectivity(Message::SetDeviceStreamRate(
        "tablet-1".to_owned(),
        1,
    )));
    app.send(Shown::Connectivity(Message::SetDeviceStreamQuality(
        "tablet-1".to_owned(),
        2,
    )));
    assert_eq!(
        adapter.calls(),
        vec![
            RecordedCall::SetDevicePolicy(
                "tablet-1".to_owned(),
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Off,
                false,
            ),
            RecordedCall::SetDevicePolicy(
                "tablet-1".to_owned(),
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Both,
                false,
            ),
            RecordedCall::SetDevicePolicy(
                "tablet-1".to_owned(),
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Both,
                true,
            ),
            RecordedCall::SetDeviceStreamOption(
                "tablet-1".to_owned(),
                StreamOption::Size(Size::Half),
            ),
            RecordedCall::SetDeviceStreamOption(
                "tablet-1".to_owned(),
                StreamOption::Rate(Some(120_000)),
            ),
            RecordedCall::SetDeviceStreamOption(
                "tablet-1".to_owned(),
                StreamOption::Quality(Quality::Faster),
            ),
        ]
    );
    adapter.clear_calls();

    app.press("Forget Device");
    assert!(app.with(|h| h.subpage.is_none() && h.page.state.devices.is_empty()));
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::ForgetDevice("tablet-1".to_owned())]
    );
}

#[test]
fn incoming_pairing_request_shows_method_reply_code_and_cancels_on_escape() {
    let cfg = groups::Connectivity {
        enabled: true,
        ..Default::default()
    };
    let adapter = MockAdapter::new(cfg.clone());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(Rc::clone(&adapter), sample_state(cfg), false, &sender)
    });

    // Paired Devices header exposes only Connect Manually (no standalone Pair a Device button).
    assert!(
        !app.shows(&tr!("pair-a-device-2")),
        "standalone Pair a Device header button must be removed"
    );

    app.send(Shown::Connectivity(Message::PairingStateChanged {
        session_id: "incoming-1".to_owned(),
        state: "requested".to_owned(),
        peer_name: "Pixel".to_owned(),
    }));
    assert!(app.shows(&tr!("connectivity-incoming-pair-request", device = "Pixel")));
    app.press("Accept");
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::AcceptPairingRequest(
            "incoming-1".to_owned(),
            "Pixel".to_owned()
        )]
    );
    app.send(Shown::Connectivity(Message::PairingRequestAccepted {
        peer_name: "Pixel".to_owned(),
        result: Ok(PairingSession {
            session_id: "incoming-1".to_owned(),
            code: "903154".to_owned(),
            expires_at: 10_000,
        }),
    }));
    assert!(app.shows("903 154"));
    assert!(app.shows(&tr!("connectivity-enter-code-on-peer", device = "Pixel")));
    assert!(!app.shows(&tr!("connectivity-enter-code-from-peer", device = "Pixel")));

    adapter.clear_calls();
    app.send(Shown::Escape);
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::CancelPairing("incoming-1".to_owned())]
    );
    assert!(!app.shows("903 154"));

    // Paired state closes an active dialog and emits a toast.
    app.send(Shown::Connectivity(Message::PairingRequestAccepted {
        peer_name: "Pixel".to_owned(),
        result: Ok(PairingSession {
            session_id: "incoming-2".to_owned(),
            code: "482917".to_owned(),
            expires_at: 10_000,
        }),
    }));
    assert!(app.shows("482 917"));
    app.send(Shown::Connectivity(Message::PairingStateChanged {
        session_id: "incoming-2".to_owned(),
        state: "paired".to_owned(),
        peer_name: "Pixel".to_owned(),
    }));
    assert!(!app.shows("482 917"));
    assert_eq!(
        app.with(|h| h.toasts.clone()),
        vec![tr!("connectivity-device-paired", device = "Pixel")]
    );
}

#[test]
fn failed_code_clears_session_so_user_can_request_fresh_code_and_icons_match_kind() {
    assert_eq!(
        device_kind_icon(DeviceKind::Desktop),
        "video-display-symbolic"
    );
    assert_eq!(device_kind_icon(DeviceKind::Laptop), "computer-symbolic");
    assert_eq!(device_kind_icon(DeviceKind::Tablet), "tablet-symbolic");
    assert_eq!(device_kind_icon(DeviceKind::Phone), "phone-symbolic");

    let cfg = groups::Connectivity {
        enabled: true,
        ..Default::default()
    };
    let adapter = MockAdapter::new(cfg.clone());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(Rc::clone(&adapter), sample_state(cfg), false, &sender)
    });

    app.press("Pair");
    app.send(Shown::Connectivity(Message::PairingRequested(Ok(
        "out-1".to_owned()
    ))));
    app.send(Shown::Connectivity(Message::PairCodeInput(
        "000000".to_owned(),
    )));
    app.send(Shown::Connectivity(Message::SubmitPairByAddress));
    adapter.clear_calls();

    app.send(Shown::Connectivity(Message::PairingCompleted(Err(
        ConnectError::Rejected("wrong pairing code".to_owned()),
    ))));
    assert!(app.shows("wrong pairing code"));
    assert!(app.shows(&tr!("connectivity-request-code")));

    app.press(&tr!("connectivity-request-code"));
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::RequestPairing(
            "192.168.1.88".to_owned(),
            DEFAULT_CONNECT_PORT
        )]
    );
}

#[test]
fn nearby_and_address_pairing_flows_call_request_confirm_and_direct_pair() {
    let cfg = groups::Connectivity {
        enabled: true,
        ..Default::default()
    };
    let adapter = MockAdapter::new(cfg.clone());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(Rc::clone(&adapter), sample_state(cfg), false, &sender)
    });

    app.press("Pair");
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::RequestPairing(
            "192.168.1.88".to_owned(),
            DEFAULT_CONNECT_PORT
        )]
    );
    app.send(Shown::Connectivity(Message::PairingRequested(Ok(
        "out-1".to_owned()
    ))));
    app.send(Shown::Connectivity(Message::PairCodeInput(
        "123 456".to_owned(),
    )));
    adapter.clear_calls();
    app.send(Shown::Connectivity(Message::SubmitPairByAddress));
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::ConfirmPairing(
            "out-1".to_owned(),
            "123456".to_owned()
        )]
    );
    app.send(Shown::Connectivity(Message::PairingCompleted(Ok(
        sample_device("laptop-9", "Laptop"),
    ))));
    assert!(app.with(|h| h.page.state.device("laptop-9").is_some()));
    adapter.clear_calls();

    app.send(Shown::Connectivity(Message::OpenPairByAddress));
    app.send(Shown::Connectivity(Message::PairAddressInput(
        "100.64.0.99".to_owned(),
    )));
    app.send(Shown::Connectivity(Message::PairPortInput(
        "48001".to_owned(),
    )));
    app.send(Shown::Connectivity(Message::PairCodeInput(
        "654321".to_owned(),
    )));
    app.send(Shown::Connectivity(Message::SubmitPairByAddress));
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::PairWithAddress(
            "100.64.0.99".to_owned(),
            48001,
            "654321".to_owned()
        )]
    );
}

#[test]
fn unit_sync_unavailable_falls_back_quietly_while_failure_shows_toast() {
    let adapter = MockAdapter::new(groups::Connectivity::default());
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(
            Rc::clone(&adapter),
            sample_state(adapter.read_config()),
            false,
            &sender,
        )
    });
    app.send(Shown::Connectivity(Message::UnitSyncFinished(
        UnitSyncResult::Unavailable,
    )));
    assert!(app.with(|h| h.toasts.is_empty()));

    app.send(Shown::Connectivity(Message::UnitSyncFinished(
        UnitSyncResult::Failed,
    )));
    assert_eq!(app.with(|h| h.toasts.len()), 1);

    app.send(Shown::Connectivity(Message::PairingRequestAccepted {
        peer_name: "Pixel".to_owned(),
        result: Err(ConnectError::ServiceUnavailable),
    }));
    assert!(app.shows(&tr!("connectivity-service-not-running")));

    adapter.clear_calls();
    app.send(Shown::Connectivity(Message::DevicePolicyResult(Err(
        ConnectError::UnknownDevice("tablet-1".to_owned()),
    ))));
    app.send(Shown::Connectivity(Message::ForgetDeviceResult(false)));
    assert_eq!(app.with(|h| h.toasts.len()), 3);
    assert_eq!(
        adapter.calls(),
        vec![RecordedCall::RefreshSnapshot, RecordedCall::RefreshSnapshot]
    );
}

#[test]
fn policy_reply_preserves_live_transport_and_stream_options_and_default_dir_caches() {
    let adapter = MockAdapter::new(groups::Connectivity::default());
    let mut state = sample_state(adapter.read_config());
    state.devices[0].online = true;
    state.devices[0].transport = TransportKind::Tailscale;
    state.devices[0].stream_size = Size::Half;
    state.devices[0].stream_millihertz = Some(90_000);
    state.devices[0].stream_quality = Quality::Sharper;
    state.devices[0].stream_qualities = None;
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| {
        ConnectivityHarness::new(Rc::clone(&adapter), state, true, &sender)
    });

    // Cached off-thread default receive dir updates without touching config.receive_dir.
    app.send(Shown::Connectivity(Message::DefaultDestinationLoaded(
        PathBuf::from("/tmp/localized-downloads/Meridian"),
    )));
    assert_eq!(
        app.with(|h| h.page.state.receive_dir_path()),
        PathBuf::from("/tmp/localized-downloads/Meridian")
    );

    // D-Bus SetDevicePolicy reply omits online/transport and stream fields.
    let mut reply = sample_device("tablet-1", "Tablet");
    reply.online = false;
    reply.transport = TransportKind::Offline;
    reply.file_sharing = FileSharePolicy::AutoAccept;
    reply.clipboard = ClipboardPolicy::Both;
    reply.allow_streaming = true;
    reply.stream_size = Size::Automatic;
    reply.stream_millihertz = None;
    reply.stream_quality = Quality::Automatic;
    reply.stream_qualities = None;
    app.send(Shown::Connectivity(Message::DevicePolicyResult(Ok(reply))));

    app.with(|h| {
        let dev = h.page.state.device("tablet-1").expect("device retained");
        assert!(dev.online);
        assert_eq!(dev.transport, TransportKind::Tailscale);
        assert_eq!(dev.file_sharing, FileSharePolicy::AutoAccept);
        assert_eq!(dev.clipboard, ClipboardPolicy::Both);
        assert!(dev.allow_streaming);
        assert_eq!(dev.stream_size, Size::Half);
        assert_eq!(dev.stream_millihertz, Some(90_000));
        assert_eq!(dev.stream_quality, Quality::Sharper);
    });
}

#[test]
fn disabled_or_unowned_bus_falls_back_directly_to_paired_store_without_activating() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let store_dir = tempfile::tempdir().expect("store dir");
    let store = PairedStore::in_directory(store_dir.path().to_path_buf());
    let key = [0xcd_u8; 32];
    let id = device_id_for_key(&key);
    store
        .upsert_paired(
            key,
            "Desk",
            DeviceKind::Desktop,
            Some("192.168.1.33"),
            1_700_000_000,
        )
        .expect("seed device");
    let log = Arc::new(Mutex::new(FakeConnectLog::default()));
    let service_log = Arc::clone(&log);

    zbus::block_on(async {
        let client = zbus::connection::Builder::address(bus.address())
            .build()
            .await
            .expect("client");

        // 1. Service unowned on bus -> policy update writes directly to PairedStore.
        let updated = update_policy_on_bus_or_store(
            Some(&client),
            store.clone(),
            true,
            &id,
            FileSharePolicy::AutoAccept,
            ClipboardPolicy::Send,
            true,
        )
        .await
        .expect("offline store update");
        assert_eq!(updated.file_sharing, FileSharePolicy::AutoAccept);
        assert_eq!(updated.clipboard, ClipboardPolicy::Send);
        assert!(updated.allow_streaming);

        // 2. Service present on bus, but connectivity.enabled == false -> skip bus, write store.
        let _server = zbus::connection::Builder::address(bus.address())
            .serve_at(CONNECT_PATH, FakeConnectService { log: service_log })
            .name(CONNECT_BUS)
            .build()
            .await
            .expect("fake connect server");
        let forgotten = forget_on_bus_or_store(Some(&client), store.clone(), false, &id)
            .await
            .expect("disabled store forget");
        assert!(forgotten);
    });

    assert!(store.get(&id).is_none());
    let recorded = log.lock().expect("lock");
    assert!(recorded.last_policy.is_none());
    assert_eq!(recorded.forgotten, Vec::<String>::new());
}

#[test]
fn apply_stream_option_updates_both_paired_store_and_legacy_pc_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PairedStore::in_directory(dir.path().to_path_buf());
    let key = [0xab_u8; 32];
    let id = device_id_for_key(&key);
    store
        .upsert_paired(
            key,
            "Desk",
            DeviceKind::Desktop,
            Some("192.168.1.20"),
            1_700_000_000,
        )
        .expect("upsert paired");
    let pc_file = meridian_paired::file_of(store.root(), List::Pcs, &id);
    Machine::new(pc_file.clone(), "Desk", "192.168.1.20")
        .keep()
        .expect("write legacy pc");

    assert!(
        apply_stream_option_in_store(&store, &id, StreamOption::Size(Size::Half))
            .expect("apply size")
    );
    assert!(
        apply_stream_option_in_store(&store, &id, StreamOption::Rate(Some(90_000)))
            .expect("apply rate")
    );
    assert!(
        apply_stream_option_in_store(&store, &id, StreamOption::Quality(Quality::Sharper))
            .expect("apply quality")
    );

    let updated = store.get(&id).expect("updated paired device");
    assert_eq!(updated.stream_size, Size::Half);
    assert_eq!(updated.stream_millihertz, Some(90_000));
    assert_eq!(updated.stream_quality, Quality::Sharper);

    let legacy = Machine::read(pc_file).expect("legacy pc file");
    assert_eq!(legacy.size, Size::Half);
    assert_eq!(legacy.millihertz, Some(90_000));
    assert_eq!(legacy.quality, Quality::Sharper);
}

#[derive(Default)]
struct FakeConnectLog {
    queries: usize,
    refreshed: usize,
    paired_addrs: Vec<(String, u16, String)>,
    requested_addrs: Vec<(String, u16)>,
    confirmed_sessions: Vec<(String, String)>,
    canceled: Vec<String>,
    forgotten: Vec<String>,
    last_policy: Option<(String, String, String, bool)>,
}

struct FakeConnectService {
    log: Arc<Mutex<FakeConnectLog>>,
}

type Dict = HashMap<String, OwnedVariant>;

fn fake_device_dict(id: &str, name: &str, online: bool, transport: &str) -> Dict {
    HashMap::from([
        ("id".to_owned(), owned(id)),
        ("name".to_owned(), owned(name)),
        ("kind".to_owned(), owned("laptop")),
        (
            "lan_addresses".to_owned(),
            owned(vec!["192.168.1.70".to_owned()]),
        ),
        (
            "tailscale_addresses".to_owned(),
            owned(vec!["100.64.0.70".to_owned()]),
        ),
        ("last_seen".to_owned(), owned(1_700_000_123_u64)),
        ("file_sharing".to_owned(), owned("ask")),
        ("clipboard".to_owned(), owned("both")),
        ("allow_streaming".to_owned(), owned(true)),
        ("online".to_owned(), owned(online)),
        ("transport".to_owned(), owned(transport)),
    ])
}

#[zbus::interface(name = "org.hexmoss.meridian.Connect")]
impl FakeConnectService {
    #[zbus(property)]
    fn enabled(&self) -> bool {
        self.log.lock().expect("lock").queries += 1;
        true
    }

    #[zbus(property)]
    fn device_id(&self) -> String {
        self.log.lock().expect("lock").queries += 1;
        "a".repeat(64)
    }

    #[zbus(property)]
    fn device_name(&self) -> String {
        self.log.lock().expect("lock").queries += 1;
        "Studio".to_owned()
    }

    fn local_addresses(&self) -> Vec<String> {
        self.log.lock().expect("lock").queries += 1;
        vec!["192.168.1.10".to_owned(), "100.64.0.5".to_owned()]
    }

    fn list_paired_devices(&self) -> Vec<Dict> {
        self.log.lock().expect("lock").queries += 1;
        vec![fake_device_dict(&"b".repeat(64), "ThinkPad", false, "")]
    }

    fn list_online_devices(&self) -> Vec<Dict> {
        self.log.lock().expect("lock").queries += 1;
        vec![fake_device_dict(
            &"b".repeat(64),
            "ThinkPad",
            true,
            "tailscale",
        )]
    }

    fn list_discovered_devices(&self) -> Vec<Dict> {
        self.log.lock().expect("lock").queries += 1;
        vec![HashMap::from([
            ("id".to_owned(), owned("c".repeat(64))),
            ("name".to_owned(), owned("Tablet")),
            ("kind".to_owned(), owned("tablet")),
            ("address".to_owned(), owned("192.168.1.91")),
            ("port".to_owned(), owned(47_992_u16)),
            ("paired".to_owned(), owned(false)),
        ])]
    }

    fn clipboard_state(&self) -> Dict {
        self.log.lock().expect("lock").queries += 1;
        HashMap::from([
            ("locked".to_owned(), owned(false)),
            ("images_enabled".to_owned(), owned(true)),
            ("max_mib".to_owned(), owned(16_u32)),
            ("last_sync_peer".to_owned(), owned("ThinkPad")),
            ("last_sync_at".to_owned(), owned(1_700_000_200_u64)),
            ("last_mime".to_owned(), owned("text/plain;charset=utf-8")),
        ])
    }

    fn refresh_discovery(&self) {
        self.log.lock().expect("lock").refreshed += 1;
    }

    fn accept_pairing_request(&self, session_id: &str) -> (String, String, u64) {
        self.log.lock().expect("lock").queries += 1;
        (session_id.to_owned(), "135791".to_owned(), 6000)
    }

    fn pair_with_address(&self, address: &str, port: u16, code: &str) -> Dict {
        self.log.lock().expect("lock").paired_addrs.push((
            address.to_owned(),
            port,
            code.to_owned(),
        ));
        fake_device_dict(&"d".repeat(64), "Remote", true, "tailscale")
    }

    fn request_pairing(&self, address: &str, port: u16) -> String {
        self.log
            .lock()
            .expect("lock")
            .requested_addrs
            .push((address.to_owned(), port));
        "s-req".to_owned()
    }

    fn confirm_pairing(&self, session_id: &str, code: &str) -> Dict {
        self.log
            .lock()
            .expect("lock")
            .confirmed_sessions
            .push((session_id.to_owned(), code.to_owned()));
        fake_device_dict(&"e".repeat(64), "Confirmed", true, "lan")
    }

    fn cancel_pairing(&self, session_id: &str) {
        self.log
            .lock()
            .expect("lock")
            .canceled
            .push(session_id.to_owned());
    }

    fn set_device_policy(
        &self,
        device_id: &str,
        file_sharing: &str,
        clipboard: &str,
        allow_streaming: bool,
    ) -> Dict {
        self.log.lock().expect("lock").last_policy = Some((
            device_id.to_owned(),
            file_sharing.to_owned(),
            clipboard.to_owned(),
            allow_streaming,
        ));
        let mut dict = fake_device_dict(device_id, "ThinkPad", true, "tailscale");
        dict.insert("file_sharing".to_owned(), owned(file_sharing));
        dict.insert("clipboard".to_owned(), owned(clipboard));
        dict.insert("allow_streaming".to_owned(), owned(allow_streaming));
        dict
    }

    fn forget_device(&self, device_id: &str) -> bool {
        self.log
            .lock()
            .expect("lock")
            .forgotten
            .push(device_id.to_owned());
        true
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
}

#[test]
fn live_dbus_watcher_delivers_snapshot_and_devices_discovery_pairing_signals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let log = Arc::new(Mutex::new(FakeConnectLog::default()));
    let (tx, rx) = async_channel::unbounded::<Message>();

    let mut main_loop = meridian_loop::Loop::new().expect("main loop");
    let bus_address = bus.address().to_owned();
    let result = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let result_out = Arc::clone(&result);

    meridian_loop::spawn(async move {
        let server = zbus::connection::Builder::address(bus_address.as_str())
            .serve_at(CONNECT_PATH, FakeConnectService { log })
            .name(CONNECT_BUS)
            .build()
            .await
            .expect("fake connect server");
        let client = zbus::connection::Builder::address(bus_address.as_str())
            .build()
            .await
            .expect("client connection");

        let watcher = meridian_loop::Task::start(async move {
            watch_connect_bus_with(client, move |msg| {
                let _ = tx.try_send(msg);
            })
            .await;
        });

        let first = meridian_loop::within(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("snapshot timeout")
            .expect("snapshot message");
        assert!(matches!(first, Message::ServiceSnapshot(_)));
        result_out.lock().expect("lock").push("snapshot");

        let iface = server
            .object_server()
            .interface::<_, FakeConnectService>(CONNECT_PATH)
            .await
            .expect("interface");
        let emitter = iface.signal_emitter();
        FakeConnectService::devices_changed(emitter)
            .await
            .expect("emit DevicesChanged");
        FakeConnectService::discovery_changed(emitter)
            .await
            .expect("emit DiscoveryChanged");
        FakeConnectService::pairing_state_changed(emitter, "sig-1", "requested", "Laptop")
            .await
            .expect("emit PairingStateChanged");

        let mut seen = Vec::new();
        for _ in 0..3 {
            let msg = meridian_loop::within(std::time::Duration::from_secs(5), rx.recv())
                .await
                .expect("signal timeout")
                .expect("signal message");
            match msg {
                Message::DevicesRefreshed(devs) => {
                    assert_eq!(devs.len(), 1);
                    seen.push("devices");
                }
                Message::DiscoveryRefreshed(disc) => {
                    assert_eq!(disc.len(), 1);
                    seen.push("discovery");
                }
                Message::PairingStateChanged {
                    session_id,
                    state,
                    peer_name,
                } => {
                    assert_eq!(session_id, "sig-1");
                    assert_eq!(state, "requested");
                    assert_eq!(peer_name, "Laptop");
                    seen.push("pairing");
                }
                other => panic!("unexpected message: {other:?}"),
            }
        }
        seen.sort_unstable();
        result_out.lock().expect("lock").extend(seen);
        drop(watcher);
        meridian_loop::quit();
    });

    main_loop.run().expect("run loop");
    assert_eq!(
        *result.lock().expect("lock"),
        vec!["snapshot", "devices", "discovery", "pairing"]
    );
}

#[test]
fn live_dbus_client_roundtrips_all_connect_methods_and_systemd_unavailable_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let log = Arc::new(Mutex::new(FakeConnectLog::default()));
    let service_log = Arc::clone(&log);

    zbus::block_on(async {
        let _server = zbus::connection::Builder::address(bus.address())
            .serve_at(CONNECT_PATH, FakeConnectService { log: service_log })
            .name(CONNECT_BUS)
            .build()
            .await
            .expect("fake connect server");
        let client = zbus::connection::Builder::address(bus.address())
            .build()
            .await
            .expect("client connection");

        let snapshot: ServiceSnapshot = fetch_snapshot(&client).await.expect("fetch snapshot");
        assert!(snapshot.enabled);
        assert_eq!(snapshot.device_id, "a".repeat(64));
        assert_eq!(snapshot.device_name, "Studio");
        assert_eq!(
            snapshot.local_addresses,
            vec!["192.168.1.10".to_owned(), "100.64.0.5".to_owned()]
        );
        assert_eq!(snapshot.paired_devices.len(), 1);
        assert!(snapshot.paired_devices[0].online);
        assert_eq!(
            snapshot.paired_devices[0].transport,
            TransportKind::Tailscale
        );
        assert_eq!(snapshot.discovered_devices.len(), 1);
        assert_eq!(
            snapshot.clipboard.last_sync_peer.as_deref(),
            Some("ThinkPad")
        );

        refresh_discovery(&client).await.expect("refresh discovery");

        let accepted = accept_pairing_request(&client, "inc-7")
            .await
            .expect("accept pairing request");
        assert_eq!(accepted.session_id, "inc-7");
        assert_eq!(accepted.code, "135791");

        let paired = pair_with_address(&client, "100.64.0.99", 47_992, "123456")
            .await
            .expect("pair with address");
        assert_eq!(paired.name, "Remote");

        let req_id = request_pairing(&client, "192.168.1.91", 47_992)
            .await
            .expect("request pairing");
        assert_eq!(req_id, "s-req");

        let confirmed = confirm_pairing(&client, &req_id, "654321")
            .await
            .expect("confirm pairing");
        assert_eq!(confirmed.name, "Confirmed");

        cancel_pairing(&client, "s-start")
            .await
            .expect("cancel pairing");

        let updated = set_device_policy(
            &client,
            &"b".repeat(64),
            FileSharePolicy::AutoAccept,
            ClipboardPolicy::Receive,
            false,
        )
        .await
        .expect("set device policy");
        assert_eq!(updated.file_sharing, FileSharePolicy::AutoAccept);
        assert_eq!(updated.clipboard, ClipboardPolicy::Receive);
        assert!(!updated.allow_streaming);

        assert!(
            forget_device(&client, &"b".repeat(64))
                .await
                .expect("forget")
        );
        assert_eq!(
            set_unit_enabled(&client, true).await,
            UnitSyncResult::Unavailable
        );
    });

    let recorded = log.lock().expect("lock");
    assert_eq!(recorded.refreshed, 1);
    assert_eq!(recorded.canceled, vec!["s-start".to_owned()]);
    assert_eq!(recorded.forgotten, vec!["b".repeat(64)]);
    assert_eq!(
        recorded.last_policy,
        Some((
            "b".repeat(64),
            "auto-accept".to_owned(),
            "receive".to_owned(),
            false,
        ))
    );
}
