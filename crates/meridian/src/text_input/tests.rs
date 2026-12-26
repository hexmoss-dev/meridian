use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::text_input::{
    zv1::client::{
        zwp_text_input_manager_v1::ZwpTextInputManagerV1, zwp_text_input_v1::ZwpTextInputV1,
    },
    zv3::client::{
        zwp_text_input_manager_v3::ZwpTextInputManagerV3, zwp_text_input_v3::ZwpTextInputV3,
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2, zwp_input_method_v2::ZwpInputMethodV2,
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};

use crate::{outputs::tests::headless_state_with, state::State};

#[derive(Default)]
struct TestClient;

impl Dispatch<WlRegistry, GlobalListContents> for TestClient {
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

macro_rules! noop_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for TestClient {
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

noop_dispatch!(
    WlCompositor,
    WlSeat,
    WlSurface,
    ZwpTextInputManagerV1,
    ZwpTextInputV1,
    ZwpTextInputManagerV3,
    ZwpTextInputV3,
    ZwpInputMethodManagerV2,
    ZwpInputMethodV2,
    ZwpInputPopupSurfaceV2,
);

fn recv_turn<T>(
    state: &mut State,
    event_loop: &mut calloop::EventLoop<'static, State>,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting on text_input test"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

#[test]
fn text_input_fields_actions_and_popups_are_bounded() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let mut streams = Vec::new();
    for _ in 0..3 {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        streams.push(client_end);
    }
    let [v3_sock, v1_sock, ime_sock]: [UnixStream; 3] = streams.try_into().expect("3 sockets");

    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let v3_conn = Connection::from_socket(v3_sock).expect("connect v3");
        let (v3_globals, mut v3_queue) =
            registry_queue_init::<TestClient>(&v3_conn).expect("init v3");
        let qh = v3_queue.handle();
        let seat: WlSeat = v3_globals.bind(&qh, 1..=9, ()).expect("seat");
        let mgr_v3: ZwpTextInputManagerV3 = v3_globals.bind(&qh, 1..=1, ()).expect("ti v3");
        let v3_fields: Vec<_> = (0..35)
            .map(|_| mgr_v3.get_text_input(&seat, &qh, ()))
            .collect();
        v3_queue.roundtrip(&mut TestClient).expect("v3 bind");

        let v1_conn = Connection::from_socket(v1_sock).expect("connect v1");
        let (v1_globals, mut v1_queue) =
            registry_queue_init::<TestClient>(&v1_conn).expect("init v1");
        let qh1 = v1_queue.handle();
        let mgr_v1: ZwpTextInputManagerV1 = v1_globals.bind(&qh1, 1..=1, ()).expect("ti v1");
        let _v1_fields: Vec<_> = (0..35)
            .map(|_| mgr_v1.create_text_input(&qh1, ()))
            .collect();
        v1_queue.roundtrip(&mut TestClient).expect("v1 bind");

        let ime_conn = Connection::from_socket(ime_sock).expect("connect ime");
        let (ime_globals, mut ime_queue) =
            registry_queue_init::<TestClient>(&ime_conn).expect("init ime");
        let qhi = ime_queue.handle();
        let ime_comp: WlCompositor = ime_globals.bind(&qhi, 1..=6, ()).expect("comp");
        let ime_seat: WlSeat = ime_globals.bind(&qhi, 1..=9, ()).expect("seat");
        let ime_mgr: ZwpInputMethodManagerV2 = ime_globals.bind(&qhi, 1..=1, ()).expect("ime");
        let method = ime_mgr.get_input_method(&ime_seat, &qhi, ());
        let mut popups = Vec::new();
        for _ in 0..20 {
            let surface = ime_comp.create_surface(&qhi, ());
            let popup = method.get_input_popup_surface(&surface, &qhi, ());
            popups.push((surface, popup));
        }
        ime_queue.roundtrip(&mut TestClient).expect("ime popups");

        let _ = step_tx.send(true);
        let _ = go_rx.recv();

        let actions: Vec<u8> = (1_u32..=65).flat_map(u32::to_ne_bytes).collect();
        v3_fields[0].set_available_actions(actions);
        let rejected = v3_queue.roundtrip(&mut TestClient).is_err();
        let _ = step_tx.send(rejected);
        let _ = go_rx.recv();
        drop((popups, method, v3_fields));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.shell.text_input.fields.len(),
        64,
        "v3 (32) + v1 (32) text_input fields must be capped at 32 per client"
    );
    assert_eq!(
        state
            .shell
            .text_input
            .method
            .as_ref()
            .expect("input method")
            .popups
            .len(),
        16,
        "input method popups must be capped at 16"
    );
    go_tx.send(()).expect("continue");

    let actions_rejected = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(
        actions_rejected,
        "SetAvailableActions past 64 entries must be rejected with InvalidAction"
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
