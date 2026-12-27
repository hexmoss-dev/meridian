use super::*;

#[test]
fn offsets_not_yet_taken_add_up_and_regions_follow_the_newest() {
    let mut current = SurfaceAttributes {
        buffer_delta: Some((3, 4).into()),
        ..SurfaceAttributes::default()
    };
    SurfaceAttributes {
        buffer_delta: Some((1, -1).into()),
        buffer_scale: 2,
        input_region: Some(RegionAttributes::default()),
        ..SurfaceAttributes::default()
    }
    .merge_into(&mut current);
    assert_eq!(current.buffer_delta, Some((4, 3).into()));
    assert_eq!(current.buffer_scale, 2);
    assert_eq!(current.input_region, Some(RegionAttributes::default()));
    SurfaceAttributes::default().merge_into(&mut current);
    assert_eq!(current.buffer_delta, Some((4, 3).into()));
    assert_eq!(current.input_region, None);
}

#[test]
fn damage_gathered_without_a_buffer_stays_bounded() {
    let mut pending = SurfaceAttributes::default();
    let mut current = SurfaceAttributes::default();
    for at in 0..10_000 {
        pending.add_damage(Damage::Buffer(Rectangle::new(
            (at, 0).into(),
            (1, 1).into(),
        )));
        pending.commit().merge_into(&mut current);
        assert!(current.damage.len() <= MAX_DAMAGE, "{at}");
    }
    for _ in 0..10_000 {
        pending.add_damage(Damage::Surface(Rectangle::new(
            (0, 0).into(),
            (1, 1).into(),
        )));
    }
    assert!(pending.damage.len() <= MAX_DAMAGE);
}

#[derive(Default)]
struct FrameClient {
    done: usize,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for FrameClient
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_compositor::WlCompositor, ()>
    for FrameClient
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_compositor::WlCompositor,
        _: wayland_client::protocol::wl_compositor::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_surface::WlSurface, ()> for FrameClient {
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_surface::WlSurface,
        _: wayland_client::protocol::wl_surface::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_callback::WlCallback, ()>
    for FrameClient
{
    fn event(
        client: &mut Self,
        _: &wayland_client::protocol::wl_callback::WlCallback,
        event: wayland_client::protocol::wl_callback::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if matches!(
            event,
            wayland_client::protocol::wl_callback::Event::Done { .. }
        ) {
            client.done += 1;
        }
    }
}

#[test]
fn frame_callbacks_stay_bounded_across_unmapped_commits() {
    use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};

    use wayland_client::{
        Connection, globals::registry_queue_init, protocol::wl_compositor::WlCompositor,
    };

    use crate::outputs::tests::headless_state_with;

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (done_tx, done_rx) = mpsc::channel::<usize>();

    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<FrameClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = FrameClient::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let surface = compositor.create_surface(&qh, ());
        for _ in 0..400 {
            let _cb = surface.frame(&qh, ());
            surface.commit();
        }
        queue.roundtrip(&mut client).expect("roundtrip");
        let _ = done_tx.send(client.done);
    });

    let mut completed = None;
    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if let Ok(done) = done_rx.try_recv() {
            completed = Some(done);
            break;
        }
    }
    handle.join().expect("frame client");

    let completed = completed.expect("client completed roundtrip");
    assert!(
        completed >= 400 - 256,
        "excess frame callbacks on unmapped commits must be completed and bounded, got {completed} done"
    );
}
