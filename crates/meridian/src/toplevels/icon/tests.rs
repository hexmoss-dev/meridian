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
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::{
    shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    },
    toplevel_icon::v1::client::{
        xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        xdg_toplevel_icon_v1::XdgToplevelIconV1,
    },
};

use super::icon_of;
use crate::outputs::tests::headless_state_with;

#[derive(Default)]
struct IconClient;

impl Dispatch<WlRegistry, GlobalListContents> for IconClient {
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

macro_rules! noop_icon_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for IconClient {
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

noop_icon_dispatch!(
    WlCompositor,
    WlSurface,
    WlShm,
    WlShmPool,
    WlBuffer,
    XdgToplevel,
    XdgToplevelIconManagerV1,
    XdgToplevelIconV1,
);

impl Dispatch<XdgWmBase, ()> for IconClient {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for IconClient {
    fn event(
        _: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
        }
    }
}

#[test]
fn icon_caps_buffer_count_and_ignores_oversized_name() {
    use std::os::fd::AsFd as _;

    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (done_tx, done_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<IconClient>(&conn).expect("init");
        let qh = queue.handle();
        let comp: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
        let icon_mgr: XdgToplevelIconManagerV1 = globals.bind(&qh, 1..=1, ()).expect("icon mgr");

        let surface = comp.create_surface(&qh, ());
        let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        let icon = icon_mgr.create_icon(&qh, ());
        icon.set_name("good-icon".to_owned());
        icon.set_name("x".repeat(300));

        let backing = tempfile::tempfile().expect("shm file");
        backing.set_len(64 * 64 * 4).expect("set len");
        let pool = shm.create_pool(backing.as_fd(), 64 * 64 * 4, &qh, ());
        let mut buffers = Vec::new();
        for scale in 1..=32 {
            let buffer = pool.create_buffer(0, 16, 16, 16 * 4, wl_shm::Format::Argb8888, &qh, ());
            icon.add_buffer(&buffer, scale);
            buffers.push(buffer);
        }
        // Buffer #33 has a larger 64x64 image; if accepted past the cap, it
        // would win as the largest icon picture.
        let overflow = pool.create_buffer(0, 64, 64, 64 * 4, wl_shm::Format::Argb8888, &qh, ());
        icon.add_buffer(&overflow, 33);
        icon_mgr.set_icon(&toplevel, Some(&icon));
        surface.commit();
        queue.roundtrip(&mut IconClient).expect("roundtrip");

        let _ = done_tx.send(());
        let _ = go_rx.recv();
        drop((
            overflow,
            buffers,
            pool,
            icon,
            toplevel,
            xdg_surface,
            surface,
        ));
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

    let window = state.shell.windows.first().expect("toplevel window");
    let icon = icon_of(window.wl_surface()).expect("toplevel icon");
    assert_eq!(
        icon.name.as_deref(),
        Some("good-icon"),
        "oversized icon name (>256 bytes) must be ignored"
    );
    let picture = icon.picture.as_ref().expect("icon picture");
    assert_eq!(
        picture.width, 16,
        "buffer #33 past MAX_ICON_BUFFERS (32) must be ignored"
    );

    let _ = go_tx.send(());
    worker.join().expect("worker");
}

fn spawn_shm_icons_client(
    client_end: UnixStream,
    cases: [(wl_shm::Format, [u8; 4], [u8; 4]); 4],
) -> (mpsc::Receiver<()>, mpsc::Sender<()>, thread::JoinHandle<()>) {
    use std::{io::Write as _, os::fd::AsFd as _};

    let (done_tx, done_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<IconClient>(&conn).expect("init");
        let qh = queue.handle();
        let comp: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
        let icon_mgr: XdgToplevelIconManagerV1 = globals.bind(&qh, 1..=1, ()).expect("icon mgr");

        let mut kept = Vec::new();
        // Use a non-tight stride (8 px = 32 bytes for a 4x4 icon) to verify
        // per-row stride handling.
        let (side, stride) = (4_i32, 32_i32);
        let pool_size = stride * side;
        let pool_bytes = usize::try_from(pool_size).expect("positive pool size");
        for (format, pixel, _) in cases {
            let mut raw = vec![0xAA_u8; pool_bytes];
            for y in 0..4 {
                for x in 0..4 {
                    let at = y * 32 + x * 4;
                    raw[at..at + 4].copy_from_slice(&pixel);
                }
            }
            let mut backing = tempfile::tempfile().expect("shm file");
            backing.write_all(&raw).expect("write pixels");
            let pool = shm.create_pool(backing.as_fd(), pool_size, &qh, ());
            let buffer = pool.create_buffer(0, side, side, stride, format, &qh, ());

            let surface = comp.create_surface(&qh, ());
            let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            let icon = icon_mgr.create_icon(&qh, ());
            icon.add_buffer(&buffer, 1);
            icon_mgr.set_icon(&toplevel, Some(&icon));
            surface.commit();
            kept.push((surface, xdg_surface, toplevel, icon, pool, buffer));
        }

        // Verify a shrunk backing file fails gracefully without panicking.
        let backing = tempfile::tempfile().expect("shrunk shm file");
        backing.set_len(pool_bytes as u64).expect("initial len");
        let pool = shm.create_pool(backing.as_fd(), pool_size, &qh, ());
        let buffer = pool.create_buffer(0, side, side, stride, wl_shm::Format::Argb8888, &qh, ());
        backing.set_len(4).expect("shrink shm file");
        let surface = comp.create_surface(&qh, ());
        let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        let icon = icon_mgr.create_icon(&qh, ());
        icon.add_buffer(&buffer, 1);
        icon_mgr.set_icon(&toplevel, Some(&icon));
        surface.commit();
        kept.push((surface, xdg_surface, toplevel, icon, pool, buffer));

        queue.roundtrip(&mut IconClient).expect("roundtrip");
        let _ = done_tx.send(());
        let _ = go_rx.recv();
        drop(kept);
    });
    (done_rx, go_tx, worker)
}

#[test]
fn toplevel_icon_converts_shm_formats_on_cpu_without_gpu_submission() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    state.backend.gpu_mut().renderer.time_gpu(true);
    state.backend.gpu_mut().renderer.flush().expect("flush");
    let _ = state.backend.gpu_mut().renderer.take_gpu_runs();

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    // Source pixels in each format representing R=0x12, G=0x34, B=0x56, A=0x78
    // (with X formats carrying 0x00 padding in the unused alpha byte).
    let cases: [(wl_shm::Format, [u8; 4], [u8; 4]); 4] = [
        (
            wl_shm::Format::Argb8888,
            [0x56, 0x34, 0x12, 0x78],
            [0x12, 0x34, 0x56, 0x78],
        ),
        (
            wl_shm::Format::Xrgb8888,
            [0x56, 0x34, 0x12, 0x00],
            [0x12, 0x34, 0x56, 0xFF],
        ),
        (
            wl_shm::Format::Abgr8888,
            [0x12, 0x34, 0x56, 0x78],
            [0x12, 0x34, 0x56, 0x78],
        ),
        (
            wl_shm::Format::Xbgr8888,
            [0x12, 0x34, 0x56, 0x00],
            [0x12, 0x34, 0x56, 0xFF],
        ),
    ];

    let (done_rx, go_tx, worker) = spawn_shm_icons_client(client_end, cases);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if done_rx.try_recv().is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "timed out");
        event_loop
            .dispatch(Some(Duration::from_millis(5)), &mut state)
            .expect("dispatch");
        state.flush();
    }

    assert!(
        !state.backend.gpu().renderer.running(),
        "setting wl_shm toplevel icons must not submit GPU work"
    );
    let runs = state
        .backend
        .gpu_mut()
        .renderer
        .take_gpu_runs()
        .unwrap_or_default();
    assert!(
        runs.is_empty(),
        "setting wl_shm toplevel icons must not run Vulkan upload/readback, ran {} GPU run(s)",
        runs.len()
    );
    let (holdings, _) = state.backend.gpu().renderer.gpu_memory();
    assert!(
        holdings.iter().all(|h| h.what != "uploaded"),
        "setting wl_shm toplevel icons must not allocate uploaded GPU textures: {holdings:?}"
    );

    assert_eq!(state.shell.windows.len(), 5);
    for (index, (format, _, expected)) in cases.iter().enumerate() {
        let icon = icon_of(state.shell.windows[index].wl_surface()).expect("toplevel icon");
        let picture = icon.picture.as_ref().expect("icon picture");
        assert_eq!((picture.width, picture.height), (4, 4));
        assert_eq!(picture.pixels.len(), 4 * 4 * 4);
        for pixel in picture.pixels.as_chunks::<4>().0 {
            assert_eq!(
                pixel, expected,
                "converted RGBA mismatch for format {format:?}"
            );
        }
    }
    assert!(
        icon_of(state.shell.windows[4].wl_surface()).is_none(),
        "shrunk wl_shm backing file must fail gracefully without producing an icon"
    );

    let _ = go_tx.send(());
    worker.join().expect("worker");
}
