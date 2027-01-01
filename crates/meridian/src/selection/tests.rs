use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
    },
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};

use super::Offered;
use crate::{outputs::tests::headless_state_with, state::State};

const MIME_TYPE_BYTE_LIMIT: usize = 256;
const DEVICES_PER_CLIENT: usize = 16;
const TOTAL_DEVICES: usize = 256;

#[derive(Default)]
struct SelectionClientData {
    cancelled: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for SelectionClientData {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! noop_selection_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for SelectionClientData {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_selection_dispatch!(
    WlSeat,
    WlDataDeviceManager,
    WlDataOffer,
    ZwpPrimarySelectionDeviceManagerV1,
    ZwpPrimarySelectionOfferV1,
    ExtDataControlManagerV1,
    ExtDataControlOfferV1,
);

impl Dispatch<ExtDataControlDeviceV1, ()> for SelectionClientData {
    fn event(
        _: &mut Self,
        _: &ExtDataControlDeviceV1,
        _: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(SelectionClientData, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlSourceV1, ()> for SelectionClientData {
    fn event(
        data: &mut Self,
        _: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, ext_data_control_source_v1::Event::Cancelled) {
            data.cancelled += 1;
        }
    }
}

impl Dispatch<WlDataDevice, ()> for SelectionClientData {
    fn event(
        _: &mut Self,
        _: &WlDataDevice,
        _: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(SelectionClientData, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataSource, ()> for SelectionClientData {
    fn event(
        data: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_data_source::Event::Cancelled) {
            data.cancelled += 1;
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for SelectionClientData {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        _: zwp_primary_selection_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(SelectionClientData, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<ZwpPrimarySelectionSourceV1, ()> for SelectionClientData {
    fn event(
        data: &mut Self,
        _: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, zwp_primary_selection_source_v1::Event::Cancelled) {
            data.cancelled += 1;
        }
    }
}

trait DeviceKind: Sized + Send + 'static {
    type Device;
    type Source;

    fn connect(stream: UnixStream) -> Self;
    fn bind_many(&mut self, count: usize) -> Vec<Self::Device>;
    fn set_empty_selection(&mut self, device: &Self::Device) -> Self::Source;
    fn destroy_device(device: Self::Device);
    fn roundtrip(&mut self, label: &str);
    fn cancelled(&self) -> usize;
    fn tracked_len(state: &State) -> usize;
}

struct DataPeer {
    queue: EventQueue<SelectionClientData>,
    data: SelectionClientData,
    seat: WlSeat,
    manager: WlDataDeviceManager,
}

impl DeviceKind for DataPeer {
    type Device = WlDataDevice;
    type Source = WlDataSource;

    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<SelectionClientData>(&conn).expect("registry");
        let qh = queue.handle();
        let manager = globals
            .bind(&qh, 3..=3, ())
            .expect("wl_data_device_manager");
        let seat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        Self {
            queue,
            data: SelectionClientData::default(),
            seat,
            manager,
        }
    }

    fn bind_many(&mut self, count: usize) -> Vec<Self::Device> {
        let qh = self.queue.handle();
        let devices = (0..count)
            .map(|_| self.manager.get_data_device(&self.seat, &qh, ()))
            .collect();
        self.roundtrip("bind data devices");
        devices
    }

    fn set_empty_selection(&mut self, device: &Self::Device) -> Self::Source {
        let source = self.manager.create_data_source(&self.queue.handle(), ());
        device.set_selection(Some(&source), 0);
        self.roundtrip("set data selection");
        source
    }

    fn destroy_device(device: Self::Device) {
        device.release();
    }

    fn roundtrip(&mut self, label: &str) {
        self.queue.roundtrip(&mut self.data).expect(label);
    }

    fn cancelled(&self) -> usize {
        self.data.cancelled
    }

    fn tracked_len(state: &State) -> usize {
        state.protocols.selections.data_devices.len()
    }
}

struct PrimaryPeer {
    queue: EventQueue<SelectionClientData>,
    data: SelectionClientData,
    seat: WlSeat,
    manager: ZwpPrimarySelectionDeviceManagerV1,
}

impl DeviceKind for PrimaryPeer {
    type Device = ZwpPrimarySelectionDeviceV1;
    type Source = ZwpPrimarySelectionSourceV1;

    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<SelectionClientData>(&conn).expect("registry");
        let qh = queue.handle();
        let manager = globals
            .bind(&qh, 1..=1, ())
            .expect("zwp_primary_selection_device_manager_v1");
        let seat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        Self {
            queue,
            data: SelectionClientData::default(),
            seat,
            manager,
        }
    }

    fn bind_many(&mut self, count: usize) -> Vec<Self::Device> {
        let qh = self.queue.handle();
        let devices = (0..count)
            .map(|_| self.manager.get_device(&self.seat, &qh, ()))
            .collect();
        self.roundtrip("bind primary devices");
        devices
    }

    fn set_empty_selection(&mut self, device: &Self::Device) -> Self::Source {
        let source = self.manager.create_source(&self.queue.handle(), ());
        device.set_selection(Some(&source), 0);
        self.roundtrip("set primary selection");
        source
    }

    fn destroy_device(device: Self::Device) {
        device.destroy();
    }

    fn roundtrip(&mut self, label: &str) {
        self.queue.roundtrip(&mut self.data).expect(label);
    }

    fn cancelled(&self) -> usize {
        self.data.cancelled
    }

    fn tracked_len(state: &State) -> usize {
        state.protocols.selections.primary_devices.len()
    }
}

fn recv_turn<T>(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting on selection test"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn step<T>(step_tx: &mpsc::Sender<T>, go_rx: &mpsc::Receiver<()>, value: T) -> bool {
    step_tx.send(value).is_ok() && go_rx.recv().is_ok()
}

fn drive_device_caps<P: DeviceKind>(
    streams: Vec<UnixStream>,
    step_tx: &mpsc::Sender<usize>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peers: Vec<_> = streams.into_iter().map(P::connect).collect();
    let mut first = peers[0].bind_many(DEVICES_PER_CLIENT + 2);
    let source = peers[0].set_empty_selection(&first[DEVICES_PER_CLIENT]);
    if !step(step_tx, go_rx, peers[0].cancelled()) {
        return;
    }
    P::destroy_device(first.pop().expect("overflow 2"));
    P::destroy_device(first.pop().expect("overflow 1"));
    P::destroy_device(first.pop().expect("active"));
    peers[0].roundtrip("destroy devices");
    let replacement = peers[0].bind_many(1);
    first.extend(replacement);
    if !step(step_tx, go_rx, peers[0].cancelled()) {
        return;
    }
    let mut held = vec![first];
    for peer in &mut peers[1..16] {
        held.push(peer.bind_many(DEVICES_PER_CLIENT));
    }
    let overflow = peers[16].bind_many(1);
    if !step(step_tx, go_rx, 0) {
        return;
    }
    P::destroy_device(held[15].pop().expect("active"));
    peers[15].roundtrip("free global slot");
    let recovered = peers[16].bind_many(1);
    let _ = step(step_tx, go_rx, 0);
    drop((recovered, overflow, source, held, peers));
}

fn assert_device_caps<P: DeviceKind>() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let streams: Vec<_> = (0..17)
        .map(|_| {
            let (server_end, client_end) = UnixStream::pair().expect("socket pair");
            state.add_client(server_end);
            client_end
        })
        .collect();
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_device_caps::<P>(streams, &step_tx, &go_rx));

    let cancelled = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(P::tracked_len(&state), DEVICES_PER_CLIENT);
    assert_eq!(cancelled, 1);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(P::tracked_len(&state), DEVICES_PER_CLIENT);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(P::tracked_len(&state), TOTAL_DEVICES);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(P::tracked_len(&state), TOTAL_DEVICES);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn offered_rejects_oversized_mime_types_while_keeping_valid_ones() {
    let offered = Offered::default();
    let at_limit = format!("text/{}", "a".repeat(MIME_TYPE_BYTE_LIMIT - 5));
    let over_limit = format!("text/{}", "a".repeat(MIME_TYPE_BYTE_LIMIT - 4));
    assert_eq!(at_limit.len(), MIME_TYPE_BYTE_LIMIT);
    assert_eq!(over_limit.len(), MIME_TYPE_BYTE_LIMIT + 1);

    assert!(offered.add(over_limit));
    assert!(offered.add(at_limit.clone()));
    assert!(offered.add("text/plain".to_owned()));

    let (types, used) = offered.use_up();
    assert!(!used);
    assert_eq!(types.as_ref(), &[at_limit, "text/plain".to_owned()]);
    assert!(!offered.add("text/html".to_owned()));
}

#[test]
fn data_devices_are_capped_per_client_and_globally() {
    assert_device_caps::<DataPeer>();
}

#[test]
fn primary_devices_are_capped_per_client_and_globally() {
    assert_device_caps::<PrimaryPeer>();
}

struct ExtControlPeer {
    queue: EventQueue<SelectionClientData>,
    data: SelectionClientData,
    seat: WlSeat,
    manager: ExtDataControlManagerV1,
}

impl DeviceKind for ExtControlPeer {
    type Device = ExtDataControlDeviceV1;
    type Source = ExtDataControlSourceV1;

    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connect");
        let (globals, mut queue) = registry_queue_init::<SelectionClientData>(&conn).expect("init");
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("seat");
        let manager: ExtDataControlManagerV1 =
            globals.bind(&qh, 1..=1, ()).expect("ext data control");
        let mut data = SelectionClientData::default();
        queue.roundtrip(&mut data).expect("bind");
        Self {
            queue,
            data,
            seat,
            manager,
        }
    }

    fn bind_many(&mut self, count: usize) -> Vec<Self::Device> {
        let qh = self.queue.handle();
        let devices: Vec<_> = (0..count)
            .map(|_| self.manager.get_data_device(&self.seat, &qh, ()))
            .collect();
        self.roundtrip("bind control devices");
        devices
    }

    fn set_empty_selection(&mut self, device: &Self::Device) -> Self::Source {
        let source = self.manager.create_data_source(&self.queue.handle(), ());
        device.set_selection(Some(&source));
        self.roundtrip("set control selection");
        source
    }

    fn destroy_device(device: Self::Device) {
        device.destroy();
    }

    fn roundtrip(&mut self, label: &str) {
        self.queue.roundtrip(&mut self.data).expect(label);
    }

    fn cancelled(&self) -> usize {
        self.data.cancelled
    }

    fn tracked_len(state: &State) -> usize {
        state.protocols.selections.controls.len()
    }
}

#[test]
fn control_devices_are_capped_per_client_and_globally() {
    assert_device_caps::<ExtControlPeer>();
}
