use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_pointer::WlPointer, wl_registry::WlRegistry, wl_seat::WlSeat},
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::ZwpRelativePointerV1,
};

use crate::outputs::tests::headless_state_with;

#[derive(Default)]
struct RelativeClient;

impl Dispatch<WlRegistry, GlobalListContents> for RelativeClient {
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

macro_rules! noop_relative_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for RelativeClient {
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

noop_relative_dispatch!(
    WlSeat,
    WlPointer,
    ZwpRelativePointerManagerV1,
    ZwpRelativePointerV1,
);

#[test]
fn relative_pointers_cap_per_client_bindings() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (done_tx, done_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<RelativeClient>(&conn).expect("init");
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("seat");
        let pointer = seat.get_pointer(&qh, ());
        let mgr: ZwpRelativePointerManagerV1 =
            globals.bind(&qh, 1..=1, ()).expect("relative pointer");
        let _relatives: Vec<_> = (0..20)
            .map(|_| mgr.get_relative_pointer(&pointer, &qh, ()))
            .collect();
        queue.roundtrip(&mut RelativeClient).expect("roundtrip");
        let _ = done_tx.send(());
        let _ = go_rx.recv();
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if done_rx.try_recv().is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "timed out");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }

    assert_eq!(state.seat.relative_pointers.len(), 16);

    let _ = go_tx.send(());
    worker.join().expect("worker");
}
