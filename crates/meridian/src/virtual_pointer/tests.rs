use super::*;

#[test]
fn empty_and_degenerate_bounds_clamp_without_panicking() {
    let empty = Rectangle::default();
    assert_eq!(
        clamp_to_bounds(empty, (15.0, -4.0).into()),
        (0.0, 0.0).into()
    );

    let zero_width = Rectangle::new((10.0, 20.0).into(), (0.0, 100.0).into());
    assert_eq!(
        clamp_to_bounds(zero_width, (50.0, 200.0).into()),
        (10.0, 119.0).into()
    );

    let unit = Rectangle::new((-5.0, 3.0).into(), (1.0, 1.0).into());
    assert_eq!(
        clamp_to_bounds(unit, (100.0, -100.0).into()),
        (-5.0, 3.0).into()
    );

    let normal = Rectangle::new((-1920.0, 0.0).into(), (3840.0, 1080.0).into());
    assert_eq!(
        clamp_to_bounds(normal, (5000.0, -10.0).into()),
        (1919.0, 0.0).into()
    );
}

#[test]
fn motion_absolute_clamps_to_span() {
    use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};

    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::wl_registry::WlRegistry,
    };
    use wayland_protocols_wlr::virtual_pointer::v1::client::{
        zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
        zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    };

    use crate::outputs::tests::headless_state_with;

    struct VpClient;
    impl Dispatch<WlRegistry, GlobalListContents> for VpClient {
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
    impl Dispatch<ZwlrVirtualPointerManagerV1, ()> for VpClient {
        fn event(
            _: &mut Self,
            _: &ZwlrVirtualPointerManagerV1,
            _: wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ZwlrVirtualPointerV1, ()> for VpClient {
        fn event(
            _: &mut Self,
            _: &ZwlrVirtualPointerV1,
            _: wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (done_tx, done_rx) = mpsc::channel::<()>();

    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<VpClient>(&conn).expect("registry");
        let qh = queue.handle();
        let manager: ZwlrVirtualPointerManagerV1 =
            globals.bind(&qh, 1..=2, ()).expect("virtual pointer mgr");
        let pointer = manager.create_virtual_pointer(None, &qh, ());
        pointer.motion_absolute(1, 1000, 1000, 1000, 1000);
        pointer.motion_absolute(2, 2000, 2000, 1000, 1000);
        let mut client = VpClient;
        queue.roundtrip(&mut client).expect("roundtrip");
        let _ = done_tx.send(());
    });

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if done_rx.try_recv().is_ok() {
            break;
        }
    }
    handle.join().expect("vp client");

    assert!(
        state.shell.pointer.x < 800.0 && state.shell.pointer.y < 600.0,
        "MotionAbsolute must clamp strictly inside the output span: {:?}",
        state.shell.pointer
    );
}
