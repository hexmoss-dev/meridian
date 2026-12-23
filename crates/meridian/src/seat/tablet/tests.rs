use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_v2::{self, ZwpTabletV2},
};

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
};

const VENDOR: u32 = 0x1234;
const PRODUCT: u32 = 0x5678;

#[derive(Default)]
struct TabletClient {
    id: Option<(u32, u32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for TabletClient {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletManagerV2, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &ZwpTabletManagerV2,
        _: zwp_tablet_manager_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(TabletClient, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
    ]);
}

impl Dispatch<ZwpTabletV2, ()> for TabletClient {
    fn event(
        client: &mut Self,
        _: &ZwpTabletV2,
        event: zwp_tablet_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_tablet_v2::Event::Id { vid, pid } = event {
            client.id = Some((vid, pid));
        }
    }
}

#[test]
fn tablet_id_event_sends_vendor_before_product() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_tablet(&Tablet {
        name: "Pen Tablet".to_owned(),
        usb_id: Some(UsbId {
            vendor: VENDOR,
            product: PRODUCT,
        }),
        syspath: None,
    });

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (id_tx, id_rx) = mpsc::channel();
    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<TabletClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("bind wl_seat");
        let manager: ZwpTabletManagerV2 =
            globals.bind(&qh, 1..=1, ()).expect("bind tablet manager");
        let _tablet_seat = manager.get_tablet_seat(&seat, &qh, ());
        let mut client = TabletClient::default();
        queue.roundtrip(&mut client).expect("tablet roundtrip");
        id_tx.send(client.id).expect("send tablet id");
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let received = loop {
        if let Ok(received) = id_rx.try_recv() {
            break received;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for zwp_tablet_v2.id"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    client_thread.join().expect("client thread");

    assert_eq!(received, Some((VENDOR, PRODUCT)));
}
