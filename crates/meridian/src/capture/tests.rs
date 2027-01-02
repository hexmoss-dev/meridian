use std::{
    cell::Cell,
    fs::File,
    io::Write,
    os::{
        fd::AsFd,
        unix::{fs::FileExt, net::UnixStream},
    },
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer as ClientBuffer,
        wl_compositor::WlCompositor,
        wl_output::{self, WlOutput},
        wl_pointer::WlPointer,
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    ext::{
        foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
            ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
        },
        image_capture_source::v1::client::{
            ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
            ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
        },
        image_copy_capture::v1::client::{
            ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1,
            ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
            ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
            ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
        },
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    },
};

use super::*;
use crate::{
    Config,
    backend::{Seen, gpu::Frames},
    config::{BackendKind, SettingsSource},
    render::{glass::Panes, target::Target as RenderTarget},
    renderer, scene,
};

fn projected_buffer_rect(
    rect: Rectangle<i32, Physical>,
    buffer_size: Size<i32, Physical>,
    transform: Transform,
) -> Rectangle<i32, BufferCoords> {
    let shown = transform.transform_size(buffer_size);
    let matrix = scene::projection(shown, transform).to_cols_array();
    let project = |x: i32, y: i32| -> (i32, i32) {
        let (x, y) = (x as f32, y as f32);
        let clip_x = matrix[0] * x + matrix[3] * y + matrix[6];
        let clip_y = matrix[1] * x + matrix[4] * y + matrix[7];
        let buf_x = (f32::midpoint(clip_x, 1.0) * buffer_size.w as f32).round() as i32;
        let buf_y = (f32::midpoint(clip_y, 1.0) * buffer_size.h as f32).round() as i32;
        (buf_x, buf_y)
    };
    let (x0, y0) = project(rect.loc.x, rect.loc.y);
    let (x1, y1) = project(rect.loc.x + rect.size.w, rect.loc.y + rect.size.h);
    let left = x0.min(x1);
    let top = y0.min(y1);
    Rectangle::new(
        (left, top).into(),
        (x0.max(x1) - left, y0.max(y1) - top).into(),
    )
}

#[test]
fn rotated_capture_damage_matches_projection_across_all_transforms() {
    let buffer_size = Size::from((1800, 2880));
    let top_left = Rectangle::new((0, 0).into(), (100, 50).into());
    assert_eq!(
        buffer_damage(&[top_left], buffer_size, Transform::_270),
        vec![Rectangle::new((1750, 0).into(), (50, 100).into())]
    );

    let sample = Rectangle::new((12, 34).into(), (100, 50).into());
    for transform in Transform::ALL {
        let expected = projected_buffer_rect(sample, buffer_size, transform);
        assert_eq!(
            buffer_damage(&[sample], buffer_size, transform),
            vec![expected],
            "damage mismatch for {transform:?}"
        );
    }
}

fn headless_state(size: (i32, i32)) -> (EventLoop<'static, State>, State, Output) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = false;
    config.desktop.look.wallpaper.primary = [0.0, 0.0, 1.0, 1.0];
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    let output = state.shell.outputs[0].clone();
    (event_loop, state, output)
}

#[derive(Default)]
struct CaptureTestClient {
    outputs: Vec<WlOutput>,
    toplevels: Vec<(ExtForeignToplevelHandleV1, String)>,
    configured: usize,
    sessions_done: usize,
    sessions_stopped: usize,
    frames_ready: usize,
    failed_reasons: Vec<ext_image_copy_capture_frame_v1::FailureReason>,
}

impl Dispatch<WlRegistry, GlobalListContents> for CaptureTestClient {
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

macro_rules! noop_client_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for CaptureTestClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_client_dispatch!(
    WlCompositor,
    WlSurface,
    WlSeat,
    WlPointer,
    WlShm,
    WlShmPool,
    ClientBuffer,
    XdgToplevel,
    ExtOutputImageCaptureSourceManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1,
    ExtImageCaptureSourceV1,
    ExtImageCopyCaptureManagerV1,
    ExtImageCopyCaptureCursorSessionV1,
);

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for CaptureTestClient {
    fn event(
        client: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => client.frames_ready += 1,
            ext_image_copy_capture_frame_v1::Event::Failed {
                reason: wayland_client::WEnum::Value(reason),
            } => client.failed_reasons.push(reason),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for CaptureTestClient {
    fn event(
        client: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::Done => client.sessions_done += 1,
            ext_image_copy_capture_session_v1::Event::Stopped => client.sessions_stopped += 1,
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for CaptureTestClient {
    fn event(
        client: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_output::Event::Done) && !client.outputs.contains(output) {
            client.outputs.push(output.clone());
        }
    }
}

impl Dispatch<XdgWmBase, ()> for CaptureTestClient {
    fn event(
        _: &mut Self,
        wm_base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for CaptureTestClient {
    fn event(
        client: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            client.configured += 1;
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for CaptureTestClient {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelListV1,
        _: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(CaptureTestClient, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for CaptureTestClient {
    fn event(
        client: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::AppId { app_id } = event {
            client.toplevels.push((handle.clone(), app_id));
        }
    }
}

fn turn_until(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    mut done: impl FnMut(&State) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(state) {
        assert!(Instant::now() < deadline, "timed out waiting on state");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn read_shm_bgra(file: &File, width: usize, height: usize) -> Vec<u8> {
    let mut bytes = vec![0; width * height * 4];
    file.read_exact_at(&mut bytes, 0).expect("read shm buffer");
    bytes
}

fn non_blue_pixels_around(bgra: &[u8], width: usize, height: usize, cx: i32, cy: i32) -> usize {
    let width_i32 = i32::try_from(width).expect("width fits i32");
    let height_i32 = i32::try_from(height).expect("height fits i32");
    let mut count = 0;
    for y in (cy - 16).max(0)..(cy + 32).min(height_i32) {
        for x in (cx - 16).max(0)..(cx + 32).min(width_i32) {
            let idx = (y as usize * width + x as usize) * 4;
            let [b, g, r, _] = [bgra[idx], bgra[idx + 1], bgra[idx + 2], bgra[idx + 3]];
            if r > 20 || g > 20 || b < 235 {
                count += 1;
            }
        }
    }
    count
}

fn spawn_shm_capture_buffer(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    side: i32,
) -> (File, WlBuffer, mpsc::Sender<()>, thread::JoinHandle<()>) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (file_tx, file_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<CaptureTestClient>(&conn).expect("registry");
        let qh = queue.handle();
        let mut data = CaptureTestClient::default();
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let _: WlOutput = globals.registry().bind(global.name, 4, &qh, ());
            }
        }
        queue.roundtrip(&mut data).expect("outputs");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let sources: ExtOutputImageCaptureSourceManagerV1 =
            globals.bind(&qh, 1..=1, ()).expect("output capture source");
        let manager: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("image copy capture manager");
        let source = sources.create_source(&data.outputs[0], &qh, ());
        let session = manager.create_session(&source, Options::empty(), &qh, ());
        queue.roundtrip(&mut data).expect("session");

        let mut file = tempfile::tempfile().expect("shm file");
        let byte_len = side * side * 4;
        file.write_all(&vec![
            0;
            usize::try_from(byte_len)
                .expect("non-negative byte length")
        ])
        .expect("zero shm");
        let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
        let buffer = pool.create_buffer(0, side, side, side * 4, wl_shm::Format::Argb8888, &qh, ());
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.capture();
        conn.flush().expect("flush");
        file_tx.send(file).expect("send shm file");
        let _ = stop_rx.recv();
        drop((frame, buffer, pool, session, source, manager, sources, shm));
    });

    turn_until(state, event_loop, |state| {
        !state.protocols.captures.sessions.is_empty()
    });
    state.protocols.captures.sessions[0].changed = false;
    turn_until(state, event_loop, |state| {
        !state.protocols.captures.waiting.borrow().is_empty()
    });
    let shm_file = file_rx.recv().expect("shm file");
    let buffer = state.protocols.captures.waiting.borrow()[0]
        .1
        .buffer
        .clone();
    (shm_file, buffer, stop_tx, client)
}

fn buffer_capture(
    buffer: &WlBuffer,
    seen: &Rc<Seen>,
    cursor: bool,
    delivered: &Rc<Cell<Option<bool>>>,
) -> Capture {
    let slot = Rc::clone(delivered);
    let target = buffer.clone();
    Capture {
        cursor,
        as_shown: false,
        into: CaptureInto::Buffer(BufferCopy {
            buffer: buffer.clone(),
            seen: Rc::clone(seen),
            done: Box::new(move |res| {
                let drawn = res.expect("capture");
                if let Some(drawn) = drawn {
                    if let crate::backend::CopyEnd::Shm(readback) = drawn.end {
                        let pixels = readback.stored().expect("shm readback");
                        assert!(
                            write_stored_into(&target, readback.size(), pixels),
                            "write shm readback"
                        );
                    }
                    slot.set(Some(true));
                } else {
                    slot.set(Some(false));
                }
            }),
        }),
    }
}

#[test]
fn cursor_plane_move_without_primary_redraw_delivers_updated_cursor() {
    const SIDE: i32 = 128;
    let (mut event_loop, mut state, output) = headless_state((SIDE, SIDE));
    let (shm_file, buffer, stop_tx, client) =
        spawn_shm_capture_buffer(&mut state, &mut event_loop, SIDE);

    let now = Instant::now();
    let mut panes = Panes::default();
    let mut frames = Frames::default();
    let primary_tex = renderer::texture(
        &mut state.backend.gpu_mut().renderer,
        "primary",
        (SIDE, SIDE),
    )
    .expect("primary texture");
    frames.drawn(&primary_tex, now, None, Some(false), Transform::Normal);
    let newest = frames.newest().expect("frame number");

    let seen = Rc::new(Seen::new((SIDE, SIDE).into(), Transform::Normal));
    state.shell.pointer = (20.0, 20.0).into();
    let painted_first = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    let delivered_first = Rc::new(Cell::new(None));
    let mut captures = vec![buffer_capture(&buffer, &seen, true, &delivered_first)];
    state
        .backend
        .gpu_mut()
        .hand_out_drawn(&mut captures, &frames, &RenderTarget::SDR, false);
    assert_eq!(captures.len(), 1, "frame 0 falls through to hand_out");
    state.backend.gpu_mut().hand_out(
        &mut captures,
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        &painted_first,
        Some(newest),
    );
    assert_eq!(delivered_first.get(), Some(true));
    assert_eq!(seen.frame.get(), Some(newest));
    let first_pixels = read_shm_bgra(&shm_file, SIDE as usize, SIDE as usize);
    assert!(
        non_blue_pixels_around(&first_pixels, SIDE as usize, SIDE as usize, 20, 20) > 10,
        "cursor missing at first position"
    );

    state.shell.pointer = (80.0, 80.0).into();
    let painted_moved = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    let delivered_moved = Rc::new(Cell::new(None));
    let mut captures = vec![buffer_capture(&buffer, &seen, true, &delivered_moved)];
    state
        .backend
        .gpu_mut()
        .hand_out_drawn(&mut captures, &frames, &RenderTarget::SDR, false);
    assert_eq!(
        captures.len(),
        1,
        "cursor-plane capture must not short-circuit on unchanged primary frame number"
    );
    state.backend.gpu_mut().hand_out(
        &mut captures,
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        &painted_moved,
        Some(newest),
    );
    assert_eq!(delivered_moved.get(), Some(true));
    let second_pixels = read_shm_bgra(&shm_file, SIDE as usize, SIDE as usize);
    assert!(
        non_blue_pixels_around(&second_pixels, SIDE as usize, SIDE as usize, 80, 80) > 10,
        "cursor missing at moved position"
    );
    assert_eq!(
        non_blue_pixels_around(&second_pixels, SIDE as usize, SIDE as usize, 20, 20),
        0,
        "stale cursor left at previous position"
    );

    let seen_bare = Rc::new(Seen::new((SIDE, SIDE).into(), Transform::Normal));
    seen_bare.frame.set(Some(newest));
    let bare_result = Rc::new(Cell::new(None));
    let mut bare_captures = vec![buffer_capture(&buffer, &seen_bare, false, &bare_result)];
    state
        .backend
        .gpu_mut()
        .hand_out_drawn(&mut bare_captures, &frames, &RenderTarget::SDR, false);
    assert!(bare_captures.is_empty());
    assert_eq!(bare_result.get(), Some(false));

    let _ = stop_tx.send(());
    client.join().expect("client thread");
}

fn spawn_captured_and_idle_windows(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<CaptureTestClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let list: ExtForeignToplevelListV1 =
            globals.bind(&qh, 1..=1, ()).expect("foreign toplevel list");
        let sources: ExtForeignToplevelImageCaptureSourceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("toplevel capture source");
        let manager: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("image copy capture manager");

        let mut data = CaptureTestClient::default();
        let mut surfaces = Vec::new();
        for app_id in ["captured", "idle"] {
            let surface = compositor.create_surface(&qh, ());
            let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            toplevel.set_app_id(app_id.to_owned());
            surface.commit();
            surfaces.push((surface, xdg_surface, toplevel));
        }
        while data.configured < 2 {
            queue.blocking_dispatch(&mut data).expect("configure");
        }
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(32 * 32 * 4).expect("set len");
        let pool = shm.create_pool(file.as_fd(), 32 * 32 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 32, 32, 32 * 4, wl_shm::Format::Argb8888, &qh, ());
        for (surface, _, _) in &surfaces {
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
        }
        while !data.toplevels.iter().any(|(_, id)| id == "captured") {
            queue.blocking_dispatch(&mut data).expect("toplevel list");
        }
        let handle = data
            .toplevels
            .iter()
            .find(|(_, id)| id == "captured")
            .expect("captured handle")
            .0
            .clone();
        let source = sources.create_source(&handle, &qh, ());
        let session = manager.create_session(&source, Options::empty(), &qh, ());
        queue.roundtrip(&mut data).expect("capture session");
        ready_tx.send(()).expect("ready");
        let _ = stop_rx.recv();
        drop((session, source, list, surfaces, buffer, pool));
    });
    turn_until(state, event_loop, |_| ready_rx.try_recv().is_ok());
    (stop_tx, client)
}

#[test]
fn minimized_captured_window_receives_presentation_feedback_with_live_previews() {
    let (mut event_loop, mut state, _output) = headless_state((800, 600));
    let (stop_tx, client) = spawn_captured_and_idle_windows(&mut state, &mut event_loop);
    let captured_id = state
        .shell
        .windows
        .iter()
        .find(|window| window.app_id() == "captured")
        .expect("captured window")
        .id;
    let idle_id = state
        .shell
        .windows
        .iter()
        .find(|window| window.app_id() == "idle")
        .expect("idle window")
        .id;
    for window in &mut state.shell.windows {
        window.minimized = true;
    }

    let (told, hidden) = state.told_windows(true);
    assert!(
        told.iter().any(|(window, _)| window.id == captured_id),
        "minimized captured window must stay in told_windows when live previews are active"
    );
    assert!(!hidden.contains(&captured_id));
    assert!(!told.iter().any(|(window, _)| window.id == idle_id));
    assert!(!hidden.contains(&idle_id));

    let _ = stop_tx.send(());
    client.join().expect("client thread");
}

#[test]
fn note_cursor_tracks_plane_moves_and_invalidates_stale_cursorless_drawn_frames() {
    const SIDE: i32 = 128;
    let (_event_loop, mut state, output) = headless_state((SIDE, SIDE));
    let now = Instant::now();
    let mut panes = Panes::default();
    let mut frames = Frames::default();

    // Primary frame drawn while cursor is hidden (`drawn.cursor == None`).
    state.shell.cursor.set(crate::cursor::CursorImage::Hidden);
    let hidden = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    assert!(!frames.note_cursor(&hidden));
    let serial_hidden = frames.cursor_serial();
    let primary_tex = renderer::texture(
        &mut state.backend.gpu_mut().renderer,
        "primary",
        (SIDE, SIDE),
    )
    .expect("primary texture");
    frames.drawn(&primary_tex, now, None, None, Transform::Normal);

    // Cursor appears at (24, 24) on its plane without primary redraw.
    state.shell.cursor.set(crate::cursor::CursorImage::Named(
        crate::cursor::CursorIcon::Default,
    ));
    state.shell.pointer = (24.0, 24.0).into();
    let shown = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    assert!(frames.note_cursor(&shown));
    let serial_shown = frames.cursor_serial();
    assert_ne!(serial_shown, serial_hidden);
    // Repeated paint at the same cursor state does not bump the serial.
    assert!(!frames.note_cursor(&shown));
    assert_eq!(frames.cursor_serial(), serial_shown);

    // Moving the cursor bumps the serial again.
    state.shell.pointer = (64.0, 48.0).into();
    let moved = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        true,
        &mut panes,
    );
    assert!(frames.note_cursor(&moved));
    assert_ne!(frames.cursor_serial(), serial_shown);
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
            "timed out waiting on client step"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

struct OutputCaptureClient {
    globals: wayland_client::globals::GlobalList,
    queue: wayland_client::EventQueue<CaptureTestClient>,
    data: CaptureTestClient,
    _sources: ExtOutputImageCaptureSourceManagerV1,
    manager: ExtImageCopyCaptureManagerV1,
    source: ExtImageCaptureSourceV1,
}

impl OutputCaptureClient {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<CaptureTestClient>(&conn).expect("registry");
        let qh = queue.handle();
        let mut data = CaptureTestClient::default();
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let _: WlOutput = globals.registry().bind(global.name, 4, &qh, ());
            }
        }
        queue.roundtrip(&mut data).expect("outputs");
        let sources: ExtOutputImageCaptureSourceManagerV1 =
            globals.bind(&qh, 1..=1, ()).expect("output capture source");
        let manager: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("image copy capture manager");
        let source = sources.create_source(&data.outputs[0], &qh, ());
        Self {
            globals,
            queue,
            data,
            _sources: sources,
            manager,
            source,
        }
    }

    fn sync_step<T>(
        &mut self,
        label: &str,
        value: impl FnOnce(&CaptureTestClient) -> T,
        step_tx: &mpsc::Sender<T>,
        go_rx: &mpsc::Receiver<()>,
    ) -> bool {
        self.queue.roundtrip(&mut self.data).expect(label);
        step_tx.send(value(&self.data)).is_ok() && go_rx.recv().is_ok()
    }
}

#[test]
fn capture_sessions_stop_past_limit() {
    let (mut event_loop, mut state, _output) = headless_state((128, 128));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut peer = OutputCaptureClient::connect(client_end);
        let qh = peer.queue.handle();
        let counts = |data: &CaptureTestClient| (data.sessions_done, data.sessions_stopped);

        let mut sessions: Vec<_> = (0..MAX_CAPTURE_SESSIONS)
            .map(|_| {
                peer.manager
                    .create_session(&peer.source, Options::empty(), &qh, ())
            })
            .collect();
        if !peer.sync_step("fill sessions", counts, &step_tx, &go_rx) {
            return;
        }
        let overflow = peer
            .manager
            .create_session(&peer.source, Options::empty(), &qh, ());
        if !peer.sync_step("overflow session", counts, &step_tx, &go_rx) {
            return;
        }
        sessions.pop().expect("active session").destroy();
        if !peer.sync_step("destroy one session", counts, &step_tx, &go_rx) {
            return;
        }
        let recovered = peer
            .manager
            .create_session(&peer.source, Options::empty(), &qh, ());
        let _ = peer.sync_step("recovered session", counts, &step_tx, &go_rx);
        drop((recovered, overflow, sessions, peer));
    });

    let (done, stopped) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.captures.sessions.len(),
        MAX_CAPTURE_SESSIONS
    );
    assert_eq!((done, stopped), (MAX_CAPTURE_SESSIONS, 0));
    go_tx.send(()).expect("continue to overflow");

    let (done, stopped) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.captures.sessions.len(),
        MAX_CAPTURE_SESSIONS
    );
    assert_eq!((done, stopped), (MAX_CAPTURE_SESSIONS, 1));
    go_tx.send(()).expect("continue to destroy");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.captures.sessions.len(),
        MAX_CAPTURE_SESSIONS - 1
    );
    go_tx.send(()).expect("continue to recover");

    let (done, stopped) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.captures.sessions.len(),
        MAX_CAPTURE_SESSIONS
    );
    assert_eq!((done, stopped), (MAX_CAPTURE_SESSIONS + 1, 1));
    let _ = go_tx.send(());
    client.join().expect("client thread");
}

#[test]
fn cursor_sessions_reject_past_limit() {
    let (mut event_loop, mut state, _output) = headless_state((128, 128));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut peer = OutputCaptureClient::connect(client_end);
        let qh = peer.queue.handle();
        let seat: WlSeat = peer.globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        let pointer = seat.get_pointer(&qh, ());
        let stopped = |data: &CaptureTestClient| data.sessions_stopped;

        let mut cursors: Vec<_> = (0..MAX_CURSOR_SESSIONS)
            .map(|_| {
                peer.manager
                    .create_pointer_cursor_session(&peer.source, &pointer, &qh, ())
            })
            .collect();
        if !peer.sync_step("fill cursor sessions", stopped, &step_tx, &go_rx) {
            return;
        }
        let overflow = peer
            .manager
            .create_pointer_cursor_session(&peer.source, &pointer, &qh, ());
        let overflow_session = overflow.get_capture_session(&qh, ());
        if !peer.sync_step("overflow cursor session", stopped, &step_tx, &go_rx) {
            return;
        }
        cursors.pop().expect("active cursor").destroy();
        if !peer.sync_step("destroy one cursor", stopped, &step_tx, &go_rx) {
            return;
        }
        let recovered = peer
            .manager
            .create_pointer_cursor_session(&peer.source, &pointer, &qh, ());
        let _ = peer.sync_step("recovered cursor", stopped, &step_tx, &go_rx);
        drop((
            recovered,
            overflow_session,
            overflow,
            cursors,
            pointer,
            seat,
            peer,
        ));
    });

    let stopped = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.captures.cursors.len(), MAX_CURSOR_SESSIONS);
    assert_eq!(stopped, 0);
    go_tx.send(()).expect("continue to overflow");

    let stopped = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.captures.cursors.len(), MAX_CURSOR_SESSIONS);
    assert!(state.protocols.captures.sessions.is_empty());
    assert_eq!(stopped, 1);
    go_tx.send(()).expect("continue to destroy");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.captures.cursors.len(),
        MAX_CURSOR_SESSIONS - 1
    );
    go_tx.send(()).expect("continue to recover");

    let stopped = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.captures.cursors.len(), MAX_CURSOR_SESSIONS);
    assert_eq!(stopped, 1);
    let _ = go_tx.send(());
    client.join().expect("client thread");
}

struct WaitingCaptureHarness {
    client: Option<thread::JoinHandle<()>>,
    go_tx: mpsc::Sender<()>,
    step_rx: mpsc::Receiver<usize>,
    shm_file: File,
    output: Output,
    state: Option<State>,
    event_loop: Option<EventLoop<'static, State>>,
}

fn run_waiting_capture_client(
    client_end: UnixStream,
    side: i32,
    blacked_out: bool,
    file_tx: &mpsc::Sender<File>,
    step_tx: &mpsc::Sender<usize>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = OutputCaptureClient::connect(client_end);
    let qh = peer.queue.handle();
    let compositor: WlCompositor = peer.globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
    let shm: WlShm = peer.globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let wm_base: XdgWmBase = peer.globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

    let window = if blacked_out {
        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_app_id("private-overlay".to_owned());
        surface.commit();
        while peer.data.configured < 1 {
            peer.queue.blocking_dispatch(&mut peer.data).expect("cfg");
        }
        let wfile = tempfile::tempfile().expect("window shm");
        wfile.set_len(16 * 16 * 4).expect("window shm len");
        let wpool = shm.create_pool(wfile.as_fd(), 16 * 16 * 4, &qh, ());
        let wbuf = wpool.create_buffer(0, 16, 16, 16 * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&wbuf), 0, 0);
        surface.commit();
        peer.queue.roundtrip(&mut peer.data).expect("window map");
        Some((surface, xdg_surface, toplevel, wbuf, wpool, wfile))
    } else {
        None
    };

    let session = peer
        .manager
        .create_session(&peer.source, Options::empty(), &qh, ());
    if !peer.sync_step("ready for frame 1", |d| d.frames_ready, step_tx, go_rx) {
        return;
    }

    let mut file = tempfile::tempfile().expect("capture shm");
    let byte_len = side * side * 4;
    file.write_all(&vec![
        0;
        usize::try_from(byte_len)
            .expect("non-negative byte length")
    ])
    .expect("zero shm");
    let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
    let buffer = pool.create_buffer(0, side, side, side * 4, wl_shm::Format::Argb8888, &qh, ());
    let frame1 = session.create_frame(&qh, ());
    frame1.attach_buffer(&buffer);
    frame1.capture();
    let _ = file_tx.send(file);
    if !peer.sync_step("frame 1 queued", |d| d.frames_ready, step_tx, go_rx) {
        return;
    }
    while peer.data.frames_ready < 1 {
        peer.queue
            .blocking_dispatch(&mut peer.data)
            .expect("frame 1");
    }
    frame1.destroy();
    let frame2 = session.create_frame(&qh, ());
    frame2.attach_buffer(&buffer);
    frame2.capture();
    if !peer.sync_step("frame 2 queued", |d| d.frames_ready, step_tx, go_rx) {
        return;
    }
    if peer.queue.roundtrip(&mut peer.data).is_ok() {
        let _ = step_tx.send(peer.data.frames_ready);
        let _ = go_rx.recv();
    }
    frame2.destroy();
    drop((
        buffer, pool, session, window, wm_base, shm, compositor, peer,
    ));
}

impl WaitingCaptureHarness {
    fn start(blacked_out: bool) -> Self {
        const SIDE: i32 = 64;
        let (mut event_loop, mut state, output) = headless_state((SIDE, SIDE));
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (file_tx, file_rx) = mpsc::channel();
        let (step_tx, step_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        let client = thread::spawn(move || {
            run_waiting_capture_client(client_end, SIDE, blacked_out, &file_tx, &step_tx, &go_rx);
        });

        let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
        if blacked_out {
            state.shell.windows[0].prompt = true;
            assert!(state.shell.blacks_out(&output));
        }
        // Settle the initial frame before the client captures Frame 1.
        state.frame();
        go_tx.send(()).expect("start frame 1");

        let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
        let shm_file = file_rx.recv().expect("shm file");
        state.frame();
        go_tx.send(()).expect("deliver frame 1");

        let ready = recv_turn(&mut state, &mut event_loop, &step_rx);
        assert_eq!(ready, 1);
        assert_eq!(
            state.protocols.captures.waiting.borrow().len(),
            1,
            "second capture while unchanged must park in waiting"
        );
        Self {
            client: Some(client),
            go_tx,
            step_rx,
            shm_file,
            output,
            state: Some(state),
            event_loop: Some(event_loop),
        }
    }

    fn state(&self) -> &State {
        self.state.as_ref().expect("state alive")
    }

    fn state_mut(&mut self) -> &mut State {
        self.state.as_mut().expect("state alive")
    }

    fn drain_in_flight(&mut self) {
        let state = self.state.as_mut().expect("state alive");
        let event_loop = self.event_loop.as_mut().expect("event loop alive");
        turn_until(state, event_loop, |state| {
            state.protocols.captures.in_flight.len() == 0
        });
    }

    fn finish(mut self) -> usize {
        self.drain_in_flight();
        self.go_tx.send(()).expect("check frame 2");
        let state = self.state.as_mut().expect("state alive");
        let event_loop = self.event_loop.as_mut().expect("event loop alive");
        let ready = recv_turn(state, event_loop, &self.step_rx);
        let _ = self.go_tx.send(());
        drop(self.state.take());
        drop(self.event_loop.take());
        if let Some(client) = self.client.take() {
            client.join().expect("client thread");
        }
        ready
    }
}

impl Drop for WaitingCaptureHarness {
    fn drop(&mut self) {
        let _ = self.go_tx.send(());
        drop(self.state.take());
        drop(self.event_loop.take());
        if let Some(client) = self.client.take() {
            let _ = client.join();
        }
    }
}

#[test]
fn waiting_output_capture_completes_on_the_same_frame_when_drawn_cache_is_unavailable() {
    let mut harness = WaitingCaptureHarness::start(true);
    let seen_before = harness.state().protocols.captures.sessions[0]
        .seen
        .as_ref()
        .and_then(|(_, seen)| seen.frame.get());
    assert!(seen_before.is_some());

    // Change the output and run exactly one compositor frame.
    harness.state_mut().shell.desktop.look.wallpaper.primary = [0.0, 1.0, 0.0, 1.0];
    harness.state_mut().shell.wallpaper.look.primary = [0.0, 1.0, 0.0, 1.0];
    harness.state_mut().frame();
    harness.drain_in_flight();

    let seen_after = harness.state().protocols.captures.sessions[0]
        .seen
        .as_ref()
        .and_then(|(_, seen)| seen.frame.get());
    assert!(
        seen_after > seen_before,
        "waiting output capture must deliver on the first changed frame even when frames.drawn cannot be reused (before={seen_before:?}, after={seen_after:?})"
    );

    let pixels = read_shm_bgra(&harness.shm_file, 64, 64);
    let corner = (60 * 64 + 60) * 4;
    assert_eq!(
        [pixels[corner], pixels[corner + 1], pixels[corner + 2]],
        [0, 255, 0],
        "captured frame must carry the updated green wallpaper on that single frame"
    );
    assert_eq!(harness.finish(), 2);
}

#[test]
fn staged_waiting_output_capture_returns_to_waiting_when_output_is_unchanged() {
    let mut harness = WaitingCaptureHarness::start(true);
    let seen_before = harness.state().protocols.captures.sessions[0]
        .seen
        .as_ref()
        .and_then(|(_, seen)| seen.frame.get());

    // Idle frame with no visual change must not emit a duplicate capture.
    harness.state_mut().frame();
    assert_eq!(
        harness.state().protocols.captures.waiting.borrow().len(),
        1,
        "unchanged frame must return waiting output capture without duplicate delivery"
    );
    assert_eq!(
        harness.state().protocols.captures.sessions[0]
            .seen
            .as_ref()
            .and_then(|(_, seen)| seen.frame.get()),
        seen_before
    );

    // Next real change delivers on that single frame.
    harness.state_mut().shell.desktop.look.wallpaper.primary = [0.0, 1.0, 0.0, 1.0];
    harness.state_mut().shell.wallpaper.look.primary = [0.0, 1.0, 0.0, 1.0];
    harness.state_mut().frame();
    assert!(
        harness
            .state()
            .protocols
            .captures
            .waiting
            .borrow()
            .is_empty()
    );
    assert_eq!(harness.finish(), 2);
}

#[test]
fn waiting_output_capture_is_not_staged_when_output_is_deferred_in_later() {
    let mut harness = WaitingCaptureHarness::start(true);
    let output = harness.output.clone();

    harness
        .state_mut()
        .stage_waiting_output_captures(std::slice::from_ref(&output));
    assert_eq!(
        harness.state().protocols.captures.waiting.borrow().len(),
        1,
        "deferred output capture must stay in waiting"
    );

    harness.state_mut().stage_waiting_output_captures(&[]);
    assert!(
        harness
            .state()
            .protocols
            .captures
            .waiting
            .borrow()
            .is_empty(),
        "ready output capture must be staged into backend captures"
    );
    assert_eq!(harness.finish(), 1);
}

#[test]
fn wl_shm_capture_writes_exact_bgra_with_padded_stride_and_offset() {
    const W: i32 = 96;
    const H: i32 = 48;
    const OFFSET: i32 = 128;
    const PAD: i32 = 64;
    const STRIDE: i32 = W * 4 + PAD;
    const POOL_LEN: i32 = OFFSET + STRIDE * H;
    const SENTINEL: u8 = 0xA5;

    let (mut event_loop, mut state, _output) = headless_state((W, H));
    // Asymmetric RGB (0xD0, 0x50, 0x20) catches any RGBA/BGRA channel swap.
    let color = [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 1.0];
    state.shell.desktop.look.wallpaper.primary = color;
    state.shell.wallpaper.look.primary = color;
    state.frame();

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (file_tx, file_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut peer = OutputCaptureClient::connect(client_end);
        let qh = peer.queue.handle();
        let shm: WlShm = peer.globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let session = peer
            .manager
            .create_session(&peer.source, Options::empty(), &qh, ());
        peer.queue.roundtrip(&mut peer.data).expect("session");
        let mut file = tempfile::tempfile().expect("shm file");
        file.write_all(&vec![SENTINEL; usize::try_from(POOL_LEN).expect("len")])
            .expect("fill sentinel");
        let pool = shm.create_pool(file.as_fd(), POOL_LEN, &qh, ());
        let buffer = pool.create_buffer(OFFSET, W, H, STRIDE, wl_shm::Format::Argb8888, &qh, ());
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.capture();
        peer.queue.flush().expect("flush");
        file_tx.send(file).expect("send file");
        while peer.data.frames_ready < 1 {
            peer.queue
                .blocking_dispatch(&mut peer.data)
                .expect("wait ready");
        }
        done_tx.send(peer.data.frames_ready).expect("send ready");
        let _ = stop_rx.recv();
        drop((frame, buffer, pool, session, shm, peer));
    });

    let shm_file = recv_turn(&mut state, &mut event_loop, &file_rx);
    turn_until(&mut state, &mut event_loop, |s| {
        !s.protocols.captures.sessions.is_empty()
    });
    state.frame();
    let ready = recv_turn(&mut state, &mut event_loop, &done_rx);
    assert_eq!(ready, 1);

    let mut raw = vec![0u8; usize::try_from(POOL_LEN).expect("len")];
    shm_file.read_exact_at(&mut raw, 0).expect("read shm pool");
    let offset = usize::try_from(OFFSET).expect("offset");
    let stride = usize::try_from(STRIDE).expect("stride");
    let row_bytes = usize::try_from(W * 4).expect("row bytes");
    let height = usize::try_from(H).expect("height");
    assert!(
        raw[..offset].iter().all(|&byte| byte == SENTINEL),
        "bytes before shm buffer offset must remain untouched"
    );
    for row in 0..height {
        let start = offset + row * stride;
        for pixel in raw[start..start + row_bytes].as_chunks::<4>().0 {
            assert_eq!(
                pixel,
                &[0x20, 0x50, 0xD0, 0xFF],
                "row {row} must carry exact native BGRA bytes without CPU swizzle"
            );
        }
        assert!(
            raw[start + row_bytes..start + stride]
                .iter()
                .all(|&byte| byte == SENTINEL),
            "row {row} stride padding bytes must remain untouched"
        );
    }

    let _ = stop_tx.send(());
    client.join().expect("client");
}

#[test]
fn wl_shm_gpu_copy_submits_asynchronously_without_writing_shm() {
    const SIDE: i32 = 96;
    const SENTINEL: u8 = 0xA5;

    let color = [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 1.0];
    let (mut event_loop, mut state, output) = headless_state((SIDE, SIDE));
    state.shell.desktop.look.wallpaper.primary = color;
    state.shell.wallpaper.look.primary = color;
    let (backing_file, shm_buffer, stop_tx, client) =
        spawn_shm_capture_buffer(&mut state, &mut event_loop, SIDE);
    let len = usize::try_from(SIDE * SIDE * 4).expect("len");
    backing_file
        .write_all_at(&vec![SENTINEL; len], 0)
        .expect("sentinel");
    let seen = Seen::new((SIDE, SIDE).into(), Transform::Normal);
    let mut panes = Panes::default();
    let painted = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        Instant::now(),
        false,
        &mut panes,
    );
    let drawn = state
        .backend
        .gpu_mut()
        .copy(&shm_buffer, &seen, painted.elements, color)
        .expect("async copy submit")
        .expect("initial frame has damage");
    let mut after_submit = vec![0u8; len];
    backing_file
        .read_exact_at(&mut after_submit, 0)
        .expect("read after submit");
    assert!(
        after_submit.iter().all(|&byte| byte == SENTINEL),
        "gpu.copy must not synchronously write wl_shm pixels on the submit path"
    );
    let crate::backend::CopyEnd::Shm(readback) = drawn.end else {
        panic!("wl_shm capture must return CopyEnd::Shm");
    };
    let bytes = readback.stored().expect("wait readback");
    assert!(write_stored_into(&shm_buffer, readback.size(), bytes));
    let mut after_write = vec![0u8; len];
    backing_file
        .read_exact_at(&mut after_write, 0)
        .expect("read after write");
    assert_eq!(&after_write[..4], &[0x20, 0x50, 0xD0, 0xFF]);
    let _ = stop_tx.send(());
    client.join().expect("client");
}

fn spawn_xrgb_and_argb_buffers(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    side: i32,
) -> (WlBuffer, WlBuffer, mpsc::Sender<()>, thread::JoinHandle<()>) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (go_tx, go_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut peer = OutputCaptureClient::connect(client_end);
        let qh = peer.queue.handle();
        let shm: WlShm = peer.globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let session_x = peer
            .manager
            .create_session(&peer.source, Options::empty(), &qh, ());
        let session_a = peer
            .manager
            .create_session(&peer.source, Options::empty(), &qh, ());
        peer.queue.roundtrip(&mut peer.data).expect("sessions");
        let _ = go_rx.recv();

        let byte_len = side * side * 4;
        let mut file_x = tempfile::tempfile().expect("xrgb file");
        file_x
            .write_all(&vec![0u8; usize::try_from(byte_len).expect("len")])
            .expect("zero xrgb");
        let pool_x = shm.create_pool(file_x.as_fd(), byte_len, &qh, ());
        let buf_x =
            pool_x.create_buffer(0, side, side, side * 4, wl_shm::Format::Xrgb8888, &qh, ());
        let frame_x = session_x.create_frame(&qh, ());
        frame_x.attach_buffer(&buf_x);
        frame_x.capture();

        let mut file_a = tempfile::tempfile().expect("argb file");
        file_a
            .write_all(&vec![0u8; usize::try_from(byte_len).expect("len")])
            .expect("zero argb");
        let pool_a = shm.create_pool(file_a.as_fd(), byte_len, &qh, ());
        let buf_a =
            pool_a.create_buffer(0, side, side, side * 4, wl_shm::Format::Argb8888, &qh, ());
        let frame_a = session_a.create_frame(&qh, ());
        frame_a.attach_buffer(&buf_a);
        frame_a.capture();
        peer.queue.flush().expect("flush");
        let _ = stop_rx.recv();
        drop((
            frame_a, buf_a, pool_a, session_a, frame_x, buf_x, pool_x, session_x, shm, peer,
        ));
    });

    turn_until(state, event_loop, |s| {
        s.protocols.captures.sessions.len() == 2
    });
    for session in &mut state.protocols.captures.sessions {
        session.changed = false;
    }
    go_tx.send(()).expect("start frames");
    turn_until(state, event_loop, |s| {
        s.protocols.captures.waiting.borrow().len() == 2
    });
    let opaque_buffer = state.protocols.captures.waiting.borrow()[0]
        .1
        .buffer
        .clone();
    let alpha_buffer = state.protocols.captures.waiting.borrow()[1]
        .1
        .buffer
        .clone();
    (opaque_buffer, alpha_buffer, stop_tx, client)
}

#[test]
fn hand_out_drawn_reads_matching_xrgb_directly_and_forces_opaque_alpha_for_argb() {
    const SIDE: i32 = 32;
    let (mut event_loop, mut state, _output) = headless_state((SIDE, SIDE));
    let (opaque_buffer, alpha_buffer, stop_tx, client) =
        spawn_xrgb_and_argb_buffers(&mut state, &mut event_loop, SIDE);

    let gpu = state.backend.gpu_mut();
    gpu.clear_capture_targets();
    let xrgb_tex = renderer::texture_of(
        &mut gpu.renderer,
        "drawn-xrgb",
        DrmFourcc::Xrgb8888,
        (SIDE, SIDE),
    )
    .expect("xrgb texture");
    scene::draw_into(
        &mut gpu.renderer,
        &xrgb_tex,
        Vec::new(),
        (SIDE, SIDE).into(),
        Transform::Normal,
        [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 0.0],
    )
    .expect("clear xrgb");
    gpu.renderer.flush().expect("flush clear");
    let mut frames = Frames::default();
    frames.drawn(
        &xrgb_tex,
        Instant::now(),
        None,
        Some(false),
        Transform::Normal,
    );

    let capture_targets_held = |gpu: &Gpu| {
        gpu.renderer
            .gpu_memory()
            .0
            .iter()
            .find(|holding| holding.what == "capture target")
            .map_or(0, |holding| holding.textures)
    };
    assert_eq!(capture_targets_held(gpu), 0);

    let xrgb_pixels = Rc::new(RefCell::new(Vec::new()));
    let xrgb_out = Rc::clone(&xrgb_pixels);
    let mut captures = vec![Capture {
        cursor: false,
        as_shown: false,
        into: CaptureInto::Buffer(BufferCopy {
            buffer: opaque_buffer,
            seen: Rc::new(Seen::new((SIDE, SIDE).into(), Transform::Normal)),
            done: Box::new(move |res| {
                let drawn = res.expect("xrgb ok").expect("xrgb drawn");
                let crate::backend::CopyEnd::Shm(rb) = drawn.end else {
                    panic!("expected CopyEnd::Shm");
                };
                *xrgb_out.borrow_mut() = rb.stored().expect("xrgb stored").to_vec();
            }),
        }),
    }];
    gpu.hand_out_drawn(&mut captures, &frames, &RenderTarget::SDR, false);
    assert!(captures.is_empty());
    assert_eq!(
        capture_targets_held(gpu),
        0,
        "matching Xrgb8888 readback must read frames.drawn directly without a capture target"
    );
    assert_eq!(&xrgb_pixels.borrow()[..3], &[0x20, 0x50, 0xD0]);

    let argb_pixels = Rc::new(RefCell::new(Vec::new()));
    let argb_out = Rc::clone(&argb_pixels);
    let mut captures = vec![Capture {
        cursor: false,
        as_shown: false,
        into: CaptureInto::Buffer(BufferCopy {
            buffer: alpha_buffer,
            seen: Rc::new(Seen::new((SIDE, SIDE).into(), Transform::Normal)),
            done: Box::new(move |res| {
                let drawn = res.expect("argb ok").expect("argb drawn");
                let crate::backend::CopyEnd::Shm(rb) = drawn.end else {
                    panic!("expected CopyEnd::Shm");
                };
                *argb_out.borrow_mut() = rb.stored().expect("argb stored").to_vec();
            }),
        }),
    }];
    gpu.hand_out_drawn(&mut captures, &frames, &RenderTarget::SDR, false);
    assert!(captures.is_empty());
    assert_eq!(capture_targets_held(gpu), 1);
    assert_eq!(
        &argb_pixels.borrow()[..4],
        &[0x20, 0x50, 0xD0, 0xFF],
        "Argb8888 capture from Xrgb8888 drawn frame must force alpha=0xFF"
    );

    let _ = stop_tx.send(());
    client.join().expect("client");
}

#[derive(Clone, Copy)]
enum CancelAction {
    FrameDrop,
    BufferDestroy,
    Resize,
    Stop,
    GpuLoss,
    Disconnect,
}

fn spawn_parked_in_flight_client(
    client_end: UnixStream,
    side: i32,
    sentinel: u8,
    file_tx: &mpsc::Sender<File>,
    cmd_rx: &mpsc::Receiver<&'static str>,
    res_tx: &mpsc::Sender<Vec<ext_image_copy_capture_frame_v1::FailureReason>>,
) {
    let mut peer = OutputCaptureClient::connect(client_end);
    let qh = peer.queue.handle();
    let shm: WlShm = peer.globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let session = peer
        .manager
        .create_session(&peer.source, Options::empty(), &qh, ());
    peer.queue.roundtrip(&mut peer.data).expect("session");
    let byte_len = side * side * 4;
    let mut file = tempfile::tempfile().expect("shm file");
    file.write_all(&vec![sentinel; usize::try_from(byte_len).expect("len")])
        .expect("sentinel");
    let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
    let buffer = pool.create_buffer(0, side, side, side * 4, wl_shm::Format::Argb8888, &qh, ());
    file_tx.send(file).expect("file");
    assert_eq!(cmd_rx.recv().expect("park cmd"), "capture");
    let frame = session.create_frame(&qh, ());
    frame.attach_buffer(&buffer);
    frame.capture();
    peer.queue.flush().expect("flush");

    match cmd_rx.recv().expect("cmd") {
        "drop_frame" => {
            frame.destroy();
            let _ = peer.queue.roundtrip(&mut peer.data);
            let _ = res_tx.send(peer.data.failed_reasons.clone());
        }
        "destroy_buffer" => {
            buffer.destroy();
            let _ = peer.queue.roundtrip(&mut peer.data);
            let _ = res_tx.send(Vec::new());
            let _ = cmd_rx.recv();
            while peer.data.failed_reasons.is_empty() && peer.data.frames_ready == 0 {
                peer.queue.blocking_dispatch(&mut peer.data).expect("event");
            }
            let _ = res_tx.send(peer.data.failed_reasons.clone());
        }
        "wait_fail" => {
            while peer.data.failed_reasons.is_empty() && peer.data.frames_ready == 0 {
                peer.queue.blocking_dispatch(&mut peer.data).expect("event");
            }
            let _ = res_tx.send(peer.data.failed_reasons.clone());
        }
        "disconnect" => {
            drop((frame, buffer, pool, session, shm, peer));
            let _ = res_tx.send(Vec::new());
            return;
        }
        _ => unreachable!(),
    }
    let _ = cmd_rx.recv();
    drop((frame, buffer, pool, session, shm, peer));
}

fn trigger_in_flight_cancellation(
    action: CancelAction,
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    cmd_tx: &mpsc::Sender<&'static str>,
    res_rx: &mpsc::Receiver<Vec<ext_image_copy_capture_frame_v1::FailureReason>>,
    pipe_write: std::os::fd::OwnedFd,
) {
    use ext_image_copy_capture_frame_v1::FailureReason as ClientReason;

    match action {
        CancelAction::FrameDrop => {
            cmd_tx.send("drop_frame").expect("cmd");
            assert_eq!(recv_turn(state, event_loop, res_rx), Vec::new());
            assert_eq!(state.protocols.captures.in_flight.len(), 0);
            drop(pipe_write);
            let _ = event_loop.dispatch(Duration::from_millis(5), state);
        }
        CancelAction::BufferDestroy => {
            cmd_tx.send("destroy_buffer").expect("cmd");
            let _ = recv_turn(state, event_loop, res_rx);
            assert_eq!(state.protocols.captures.in_flight.len(), 1);
            let _ = rustix::io::write(&pipe_write, &[1u8]);
            cmd_tx.send("wake").expect("wake");
            assert_eq!(
                recv_turn(state, event_loop, res_rx),
                vec![ClientReason::Unknown]
            );
            assert_eq!(state.protocols.captures.in_flight.len(), 0);
        }
        CancelAction::Resize => {
            cmd_tx.send("wait_fail").expect("cmd");
            state.resize_session(0, Size::from((64, 64)));
            assert_eq!(state.protocols.captures.in_flight.len(), 0);
            assert_eq!(
                recv_turn(state, event_loop, res_rx),
                vec![ClientReason::BufferConstraints]
            );
            drop(pipe_write);
        }
        CancelAction::Stop => {
            cmd_tx.send("wait_fail").expect("cmd");
            state.stop_sessions(|_| true);
            assert_eq!(state.protocols.captures.in_flight.len(), 0);
            assert_eq!(
                recv_turn(state, event_loop, res_rx),
                vec![ClientReason::Stopped]
            );
            drop(pipe_write);
        }
        CancelAction::GpuLoss => {
            cmd_tx.send("wait_fail").expect("cmd");
            state.protocols.captures.drop_gpu_caches();
            assert_eq!(state.protocols.captures.in_flight.len(), 0);
            assert_eq!(
                recv_turn(state, event_loop, res_rx),
                vec![ClientReason::Unknown]
            );
            drop(pipe_write);
        }
        CancelAction::Disconnect => {
            cmd_tx.send("disconnect").expect("cmd");
            let _ = recv_turn(state, event_loop, res_rx);
            turn_until(state, event_loop, |s| {
                s.protocols.captures.in_flight.len() == 0
            });
            drop(pipe_write);
            let _ = event_loop.dispatch(Duration::from_millis(5), state);
        }
    }
}

fn run_in_flight_cancellation_case(action: CancelAction) {
    const SIDE: i32 = 32;
    const SENTINEL: u8 = 0xA5;

    let (mut event_loop, mut state, output) = headless_state((SIDE, SIDE));
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (file_tx, file_rx) = mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel::<&'static str>();
    let (res_tx, res_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        spawn_parked_in_flight_client(client_end, SIDE, SENTINEL, &file_tx, &cmd_rx, &res_tx);
    });

    let shm_file = recv_turn(&mut state, &mut event_loop, &file_rx);
    turn_until(&mut state, &mut event_loop, |s| {
        !s.protocols.captures.sessions.is_empty()
    });
    state.protocols.captures.sessions[0].changed = false;
    cmd_tx.send("capture").expect("trigger capture");
    turn_until(&mut state, &mut event_loop, |s| {
        !s.protocols.captures.waiting.borrow().is_empty()
    });
    let (session, asked) = state.protocols.captures.waiting.borrow_mut().remove(0);
    let seen = Seen::new((SIDE, SIDE).into(), Transform::Normal);
    let drawn = state
        .backend
        .gpu_mut()
        .copy(&asked.buffer, &seen, Vec::new(), [0.8, 0.2, 0.1, 1.0])
        .expect("copy")
        .expect("drawn");
    let (pipe_read, pipe_write) = rustix::pipe::pipe().expect("pipe");
    state.protocols.captures.in_flight.park_for_test(
        session,
        asked,
        drawn,
        output_geometry(&output),
        pipe_read,
        &state.loop_handle,
    );
    assert_eq!(state.protocols.captures.in_flight.len(), 1);

    trigger_in_flight_cancellation(
        action,
        &mut state,
        &mut event_loop,
        &cmd_tx,
        &res_rx,
        pipe_write,
    );

    let mut raw = vec![0u8; usize::try_from(SIDE * SIDE * 4).expect("len")];
    shm_file.read_exact_at(&mut raw, 0).expect("read shm");
    assert!(
        raw.iter().all(|&byte| byte == SENTINEL),
        "in-flight cancellation must leave client shm bytes untouched"
    );
    let _ = cmd_tx.send("finish");
    client.join().expect("client");
}

#[test]
fn in_flight_capture_handles_frame_drop_buffer_destroy_resize_stop_gpu_loss_and_disconnect() {
    for action in [
        CancelAction::FrameDrop,
        CancelAction::BufferDestroy,
        CancelAction::Resize,
        CancelAction::Stop,
        CancelAction::GpuLoss,
        CancelAction::Disconnect,
    ] {
        run_in_flight_cancellation_case(action);
    }
}

#[test]
fn concurrent_and_back_to_back_wl_shm_captures_deliver_independent_frames() {
    const SIDE: i32 = 48;
    let (mut event_loop, mut state, _output) = headless_state((SIDE, SIDE));
    let red = [220.0 / 255.0, 20.0 / 255.0, 40.0 / 255.0, 1.0];
    let green = [20.0 / 255.0, 210.0 / 255.0, 60.0 / 255.0, 1.0];
    state.shell.desktop.look.wallpaper.primary = red;
    state.shell.wallpaper.look.primary = red;
    state.frame();

    let mut clients = Vec::new();
    let mut files = Vec::new();
    let mut step_rxs = Vec::new();
    let mut go_txs = Vec::new();
    for _ in 0..2 {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (file_tx, file_rx) = mpsc::channel();
        let (step_tx, step_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let mut peer = OutputCaptureClient::connect(client_end);
            let qh = peer.queue.handle();
            let shm: WlShm = peer.globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let session = peer
                .manager
                .create_session(&peer.source, Options::empty(), &qh, ());
            peer.queue.roundtrip(&mut peer.data).expect("session");
            let byte_len = SIDE * SIDE * 4;
            let mut file = tempfile::tempfile().expect("shm file");
            file.write_all(&vec![0u8; usize::try_from(byte_len).expect("len")])
                .expect("zero shm");
            let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
            let buffer =
                pool.create_buffer(0, SIDE, SIDE, SIDE * 4, wl_shm::Format::Argb8888, &qh, ());
            file_tx.send(file).expect("send file");
            for expected in 1..=2 {
                let frame = session.create_frame(&qh, ());
                frame.attach_buffer(&buffer);
                frame.capture();
                peer.queue.flush().expect("flush");
                while peer.data.frames_ready < expected {
                    peer.queue
                        .blocking_dispatch(&mut peer.data)
                        .expect("wait ready");
                }
                step_tx.send(peer.data.frames_ready).expect("step");
                let _ = go_rx.recv();
                frame.destroy();
            }
            drop((buffer, pool, session, shm, peer));
        });
        clients.push(handle);
        files.push(file_rx);
        step_rxs.push(step_rx);
        go_txs.push(go_tx);
    }

    let shm_files: Vec<File> = files
        .into_iter()
        .map(|rx| recv_turn(&mut state, &mut event_loop, &rx))
        .collect();
    turn_until(&mut state, &mut event_loop, |s| {
        s.protocols.captures.sessions.len() == 2
    });

    // Frame 1: both concurrent sessions receive red pixels.
    state.frame();
    for rx in &step_rxs {
        assert_eq!(recv_turn(&mut state, &mut event_loop, rx), 1);
    }
    for file in &shm_files {
        let pixels = read_shm_bgra(file, SIDE as usize, SIDE as usize);
        assert_eq!(&pixels[..4], &[40, 20, 220, 255]);
    }
    for tx in &go_txs {
        tx.send(()).expect("go 2");
    }

    // Frame 2: back-to-back green wallpaper delivers to both sessions cleanly.
    turn_until(&mut state, &mut event_loop, |s| {
        s.protocols.captures.waiting.borrow().len() == 2
    });
    state.shell.desktop.look.wallpaper.primary = green;
    state.shell.wallpaper.look.primary = green;
    state.frame();
    for rx in &step_rxs {
        assert_eq!(recv_turn(&mut state, &mut event_loop, rx), 2);
    }
    for file in &shm_files {
        let pixels = read_shm_bgra(file, SIDE as usize, SIDE as usize);
        assert_eq!(&pixels[..4], &[60, 210, 20, 255]);
    }
    for tx in &go_txs {
        let _ = tx.send(());
    }
    for handle in clients {
        handle.join().expect("client");
    }
}

#[test]
fn when_readback_ready_delivers_capture_into_memory_asynchronously() {
    const SIDE: i32 = 32;
    let (mut event_loop, mut state, output) = headless_state((SIDE, SIDE));
    let color = [208.0 / 255.0, 80.0 / 255.0, 32.0 / 255.0, 1.0];
    state.shell.desktop.look.wallpaper.primary = color;
    state.shell.wallpaper.look.primary = color;
    let (shm_file, buffer, stop_tx, client) =
        spawn_shm_capture_buffer(&mut state, &mut event_loop, SIDE);

    let done = Rc::new(Cell::new(false));
    let done_flag = Rc::clone(&done);
    let handle = state.loop_handle.clone();
    let mut panes = Panes::default();
    let now = Instant::now();
    let painted = state.backend.gpu_mut().output_elements(
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        false,
        &mut panes,
    );
    let mut captures = vec![Capture {
        cursor: false,
        as_shown: false,
        into: CaptureInto::Memory {
            region: Rectangle::from_size((SIDE, SIDE).into()),
            fourcc: DrmFourcc::Argb8888,
            done: Box::new(move |readback| {
                let readback = readback.expect("memory readback submitted");
                when_readback_ready(readback, &handle, move |readback| {
                    let bytes = readback.stored().expect("memory stored");
                    assert!(write_stored_into(&buffer, readback.size(), bytes));
                    done_flag.set(true);
                });
            }),
        },
    }];
    state.backend.gpu_mut().hand_out(
        &mut captures,
        &output,
        &RenderTarget::SDR,
        &mut state.shell,
        now,
        &painted,
        Some(1),
    );
    turn_until(&mut state, &mut event_loop, |_| done.get());
    let pixels = read_shm_bgra(&shm_file, SIDE as usize, SIDE as usize);
    assert_eq!(&pixels[..4], &[0x20, 0x50, 0xD0, 0xFF]);

    let _ = stop_tx.send(());
    client.join().expect("client");
}

#[test]
fn blackout_capture_reuses_panes_across_frames_and_clears_when_blackout_ends() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let mut harness = WaitingCaptureHarness::start(true);
    let output = harness.output.clone();
    let now = Instant::now();
    {
        let state = harness.state_mut();
        state.shell.desktop.glass = true;
        // Full-res Gaussian clarity allocates a dynamic per-pane glass backdrop.
        state.shell.desktop.shell_optics.clarity = 1.0;
        state.shell.performance.shown = true;
        state
            .shell
            .performance
            .write(&state.shell.typesetter, now, true, || {
                crate::performance::Session {
                    renderer: "test".to_owned(),
                    up: Duration::ZERO,
                    windows: 1,
                    clients: 1,
                }
            });
    }

    let backdrop_count = |state: &State| -> usize {
        state
            .backend
            .gpu()
            .renderer
            .gpu_memory()
            .0
            .iter()
            .find(|holding| holding.what == "glass backdrop")
            .map_or(0, |holding| holding.textures)
    };
    let completed = Arc::new(AtomicUsize::new(0));
    let capture_frame = |state: &mut State, frame: u64| {
        let done_count = Arc::clone(&completed);
        let empty = crate::render::Painted::default();
        let mut captures = vec![Capture {
            cursor: false,
            as_shown: false,
            into: CaptureInto::Memory {
                region: Rectangle::new((0, 0).into(), (4, 4).into()),
                fourcc: DrmFourcc::Abgr8888,
                done: Box::new(move |readback| {
                    assert!(readback.expect("capture submitted").rgba().is_ok());
                    done_count.fetch_add(1, Ordering::Relaxed);
                }),
            },
        }];
        state.backend.gpu_mut().hand_out(
            &mut captures,
            &output,
            &RenderTarget::SDR,
            &mut state.shell,
            now,
            &empty,
            Some(frame),
        );
        state.backend.gpu_mut().cleanup();
    };

    let baseline = backdrop_count(harness.state());
    for frame in 1..=2 {
        let state = harness.state_mut();
        capture_frame(state, frame);
        assert_eq!(
            backdrop_count(state),
            baseline + 1,
            "blackout capture frame {frame} must retain its cached glass backdrop"
        );
    }

    // Clearing blackout evicts the cached blackout panes on the next capture.
    let state = harness.state_mut();
    state.shell.windows[0].prompt = false;
    assert!(!state.shell.blacks_out(&output));
    capture_frame(state, 3);
    assert_eq!(
        backdrop_count(state),
        baseline,
        "ending blackout must evict cached blackout capture panes"
    );
    assert_eq!(completed.load(Ordering::Relaxed), 3);
}
