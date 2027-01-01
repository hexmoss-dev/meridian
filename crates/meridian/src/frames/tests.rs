use std::{
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use calloop::EventLoop;
use meridian_protocols::frames::client::{
    meridian_frames_v1::{self, MeridianFramesV1},
    meridian_output_frames_v1::{self, MeridianOutputFramesV1},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};

use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

struct FrameClient {
    stopped: Arc<AtomicBool>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for FrameClient {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianFramesV1, ()> for FrameClient {
    fn event(
        _state: &mut Self,
        _proxy: &MeridianFramesV1,
        _event: meridian_frames_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianOutputFramesV1, ()> for FrameClient {
    fn event(
        state: &mut Self,
        _proxy: &MeridianOutputFramesV1,
        event: meridian_output_frames_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, meridian_output_frames_v1::Event::Stopped) {
            state.stopped.store(true, Ordering::Release);
        }
    }
}

#[test]
fn take_session_rolls_back_when_give_frames_fails() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.backend.recover_gpu(true).expect("software vulkan");
    let monitor = state.shell.outputs[0].clone();

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let stopped = Arc::new(AtomicBool::new(false));
    let client_stopped = Arc::clone(&stopped);
    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<FrameClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let manager: MeridianFramesV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("bind meridian_frames_v1");
        let _taker = manager.take_session(1280, 720, 60_000, 120, &qh, ());
        conn.flush().expect("flush take_session");
        let mut client = FrameClient {
            stopped: client_stopped,
        };
        while !client.stopped.load(Ordering::Acquire) {
            queue.blocking_dispatch(&mut client).expect("dispatch");
        }
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while !stopped.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "timed out waiting for Stopped");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    client_thread.join().expect("client thread");

    assert!(state.runtime.stream_session.is_none());
    assert!(state.shell.stream_display.is_none());
    assert!(state.enabled(&monitor));
    assert!(
        state
            .protocols
            .heads
            .iter()
            .all(|head| head.output.name() != "STREAM-1")
    );
}
