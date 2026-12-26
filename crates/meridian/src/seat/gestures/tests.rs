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
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1,
    zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1,
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};

use crate::outputs::tests::headless_state_with;

#[derive(Default)]
struct GestureClient;

impl Dispatch<WlRegistry, GlobalListContents> for GestureClient {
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

macro_rules! noop_gesture_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for GestureClient {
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

noop_gesture_dispatch!(
    WlSeat,
    WlPointer,
    ZwpPointerGesturesV1,
    ZwpPointerGestureSwipeV1,
    ZwpPointerGesturePinchV1,
    ZwpPointerGestureHoldV1,
);

#[test]
fn gestures_cap_per_client_bindings() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (done_tx, done_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<GestureClient>(&conn).expect("init");
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("seat");
        let pointer = seat.get_pointer(&qh, ());
        let mgr: ZwpPointerGesturesV1 = globals.bind(&qh, 1..=3, ()).expect("gestures");
        let _swipes: Vec<_> = (0..20)
            .map(|_| mgr.get_swipe_gesture(&pointer, &qh, ()))
            .collect();
        let _pinches: Vec<_> = (0..20)
            .map(|_| mgr.get_pinch_gesture(&pointer, &qh, ()))
            .collect();
        let _holds: Vec<_> = (0..20)
            .map(|_| mgr.get_hold_gesture(&pointer, &qh, ()))
            .collect();
        queue.roundtrip(&mut GestureClient).expect("roundtrip");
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

    assert_eq!(state.seat.gestures.swipes.len(), 16);
    assert_eq!(state.seat.gestures.pinches.len(), 16);
    assert_eq!(state.seat.gestures.holds.len(), 16);

    let _ = go_tx.send(());
    worker.join().expect("worker");
}
