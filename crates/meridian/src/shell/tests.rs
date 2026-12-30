use std::{
    os::{
        fd::AsFd,
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_output::WlOutput,
        wl_registry::WlRegistry, wl_shm::WlShm, wl_shm_pool::WlShmPool,
        wl_surface::WlSurface as ClientSurface,
    },
};
use wayland_protocols::xdg::{
    dialog::v1::client::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
    shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer as LayerKind, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor as LayerAnchor, ZwlrLayerSurfaceV1},
};
use wayland_server::protocol::wl_surface::WlSurface;

use super::{
    CASCADE, Point, Rectangle, Size, cascade_position, centered_on, should_frame_early_on_commit,
    signal_kill,
};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    state::{ClientState, State},
    window::WindowId,
};

#[derive(Clone, Copy)]
pub(crate) struct WindowSpec {
    pub(crate) app_id: &'static str,
    pub(crate) size: (i32, i32),
    pub(crate) min_size: Option<(i32, i32)>,
    pub(crate) max_size: Option<(i32, i32)>,
}

enum ClientCmd {
    AckAndCommit(i32, i32),
    CommitBuffer(i32, i32),
    Unmap,
    OpenAndUnmapChild(i32, i32),
    Destroy,
}

#[derive(Default)]
struct ClientHarness {
    configures: usize,
    bars_configured: usize,
}

macro_rules! ignore_harness_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for ClientHarness {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {}
            }
        )+
    };
}

ignore_harness_dispatch!(
    WlCompositor,
    WlOutput,
    WlShm,
    WlShmPool,
    WlBuffer,
    ClientSurface,
    XdgWmDialogV1,
    XdgDialogV1,
    ZwlrLayerShellV1,
);

impl Dispatch<ZwlrLayerSurfaceV1, ()> for ClientHarness {
    fn event(
        state: &mut Self,
        surface: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            surface.ack_configure(serial);
            state.bars_configured += 1;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for ClientHarness {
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

impl Dispatch<XdgWmBase, ()> for ClientHarness {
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

impl Dispatch<XdgSurface, ()> for ClientHarness {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configures += 1;
        }
    }
}

impl Dispatch<XdgToplevel, ()> for ClientHarness {
    fn event(
        _: &mut Self,
        _: &XdgToplevel,
        _: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn shm_buffer(
    shm: &WlShm,
    (width, height): (i32, i32),
    qh: &QueueHandle<ClientHarness>,
) -> (WlShmPool, WlBuffer) {
    let len = (width * height * 4).cast_unsigned();
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(u64::from(len)).expect("set len");
    let pool = shm.create_pool(file.as_fd(), len.cast_signed(), qh, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wayland_client::protocol::wl_shm::Format::Argb8888,
        qh,
        (),
    );
    (pool, buffer)
}

pub(crate) fn headless_state_stacked(
    outputs: usize,
    size: (i32, i32),
) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    for (index, output) in state.shell.outputs.iter().enumerate() {
        let y = i32::try_from(index).expect("output index") * size.1;
        output.change_current_state(None, None, None, Some((0, y).into()));
    }
    (event_loop, state)
}

pub(crate) fn headless_state(
    size: (i32, i32),
    window_sizes: Option<PathBuf>,
) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        window_sizes,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

fn drive<T>(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

pub(crate) struct TestClient {
    cmd_tx: mpsc::Sender<ClientCmd>,
    ack_rx: mpsc::Receiver<()>,
    handle: Option<JoinHandle<()>>,
}

struct WindowClientCtx {
    compositor: WlCompositor,
    shm: WlShm,
    wm_base: XdgWmBase,
    qh: QueueHandle<ClientHarness>,
    queue: wayland_client::EventQueue<ClientHarness>,
    harness: ClientHarness,
    buffers: Vec<(WlShmPool, WlBuffer)>,
}

impl WindowClientCtx {
    fn attach_and_commit(&mut self, surface: &ClientSurface, size: (i32, i32)) {
        let (pool, buffer) = shm_buffer(&self.shm, size, &self.qh);
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        self.buffers.push((pool, buffer));
        self.queue.roundtrip(&mut self.harness).expect("commit");
    }

    fn open_and_unmap_child(&mut self, parent: &XdgToplevel, app_id: &str, size: (i32, i32)) {
        let child_surface = self.compositor.create_surface(&self.qh, ());
        let child_xdg = self.wm_base.get_xdg_surface(&child_surface, &self.qh, ());
        let child_toplevel = child_xdg.get_toplevel(&self.qh, ());
        if !app_id.is_empty() {
            child_toplevel.set_app_id(app_id.to_owned());
        }
        child_toplevel.set_parent(Some(parent));
        child_surface.commit();
        let seen = self.harness.configures;
        while self.harness.configures == seen {
            self.queue
                .blocking_dispatch(&mut self.harness)
                .expect("child configure");
        }
        self.attach_and_commit(&child_surface, size);
        child_surface.attach(None, 0, 0);
        child_surface.commit();
        self.queue
            .roundtrip(&mut self.harness)
            .expect("child unmapped");
        child_toplevel.destroy();
        child_xdg.destroy();
        child_surface.destroy();
        self.queue
            .roundtrip(&mut self.harness)
            .expect("child destroyed");
    }
}

fn run_window_client(
    client_end: UnixStream,
    spec: WindowSpec,
    modal: bool,
    ready_tx: &mpsc::Sender<()>,
    cmd_rx: &mpsc::Receiver<ClientCmd>,
    ack_tx: &mpsc::Sender<()>,
) {
    let conn = Connection::from_socket(client_end).expect("wayland connection");
    let (globals, queue) = registry_queue_init::<ClientHarness>(&conn).expect("registry");
    let qh = queue.handle();
    let dialogs: Option<XdgWmDialogV1> =
        modal.then(|| globals.bind(&qh, 1..=1, ()).expect("dialog"));
    let mut ctx = WindowClientCtx {
        compositor: globals.bind(&qh, 1..=6, ()).expect("wl_compositor"),
        shm: globals.bind(&qh, 1..=1, ()).expect("wl_shm"),
        wm_base: globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base"),
        qh,
        queue,
        harness: ClientHarness::default(),
        buffers: Vec::new(),
    };

    let surface = ctx.compositor.create_surface(&ctx.qh, ());
    let xdg_surface = ctx.wm_base.get_xdg_surface(&surface, &ctx.qh, ());
    let toplevel = xdg_surface.get_toplevel(&ctx.qh, ());
    let _dialog = dialogs.as_ref().map(|wm| {
        let dialog = wm.get_xdg_dialog(&toplevel, &ctx.qh, ());
        dialog.set_modal();
        dialog
    });
    if !spec.app_id.is_empty() {
        toplevel.set_app_id(spec.app_id.to_owned());
    }
    if let Some((w, h)) = spec.min_size {
        toplevel.set_min_size(w, h);
    }
    if let Some((w, h)) = spec.max_size {
        toplevel.set_max_size(w, h);
    }
    surface.commit();
    while ctx.harness.configures == 0 {
        ctx.queue
            .blocking_dispatch(&mut ctx.harness)
            .expect("configure");
    }
    ctx.attach_and_commit(&surface, spec.size);
    ready_tx.send(()).expect("ready");

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            ClientCmd::AckAndCommit(w, h) => {
                ctx.queue
                    .roundtrip(&mut ctx.harness)
                    .expect("receive configure");
                ctx.attach_and_commit(&surface, (w, h));
                let _ = ack_tx.send(());
            }
            ClientCmd::CommitBuffer(w, h) => {
                ctx.attach_and_commit(&surface, (w, h));
                let _ = ack_tx.send(());
            }
            ClientCmd::Unmap => {
                surface.attach(None, 0, 0);
                surface.commit();
                ctx.queue.roundtrip(&mut ctx.harness).expect("unmap");
                let _ = ack_tx.send(());
            }
            ClientCmd::OpenAndUnmapChild(w, h) => {
                ctx.open_and_unmap_child(&toplevel, spec.app_id, (w, h));
                let _ = ack_tx.send(());
            }
            ClientCmd::Destroy => {
                toplevel.destroy();
                xdg_surface.destroy();
                surface.destroy();
                let _ = ctx.queue.roundtrip(&mut ctx.harness);
                let _ = ack_tx.send(());
                break;
            }
        }
    }
}

fn create_top_bars(
    globals: &wayland_client::globals::GlobalList,
    qh: &QueueHandle<ClientHarness>,
    height: i32,
) -> (Vec<WlOutput>, Vec<(ClientSurface, ZwlrLayerSurfaceV1)>) {
    let compositor: WlCompositor = globals.bind(qh, 1..=6, ()).expect("wl_compositor");
    let layers: ZwlrLayerShellV1 = globals.bind(qh, 1..=4, ()).expect("layer_shell");
    let outputs: Vec<WlOutput> = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|global| global.interface == "wl_output")
        .map(|global| {
            globals
                .registry()
                .bind(global.name, global.version.min(4), qh, ())
        })
        .collect();
    let bars = outputs
        .iter()
        .map(|output| {
            let surf = compositor.create_surface(qh, ());
            let bar = layers.get_layer_surface(
                &surf,
                Some(output),
                LayerKind::Top,
                "panel".to_owned(),
                qh,
                (),
            );
            bar.set_anchor(LayerAnchor::Top | LayerAnchor::Left | LayerAnchor::Right);
            bar.set_size(0, height.cast_unsigned());
            bar.set_exclusive_zone(height);
            surf.commit();
            (surf, bar)
        })
        .collect();
    (outputs, bars)
}

fn run_top_bars_client(
    client_end: UnixStream,
    size: (i32, i32),
    ready_tx: &mpsc::Sender<()>,
    cmd_rx: &mpsc::Receiver<ClientCmd>,
    ack_tx: &mpsc::Sender<()>,
) {
    let conn = Connection::from_socket(client_end).expect("wayland connection");
    let (globals, mut queue) = registry_queue_init::<ClientHarness>(&conn).expect("registry");
    let qh = queue.handle();
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let (outputs, bars) = create_top_bars(&globals, &qh, size.1);
    let mut harness = ClientHarness::default();
    while harness.bars_configured < bars.len() {
        queue
            .blocking_dispatch(&mut harness)
            .expect("bar configure");
    }
    let mut bufs = Vec::with_capacity(bars.len());
    for (surf, _) in &bars {
        let (pool, buf) = shm_buffer(&shm, size, &qh);
        surf.attach(Some(&buf), 0, 0);
        surf.commit();
        bufs.push((pool, buf));
    }
    queue.roundtrip(&mut harness).expect("bars mapped");
    ready_tx.send(()).expect("ready");
    let _ = cmd_rx.recv();
    for (surf, bar) in bars {
        bar.destroy();
        surf.destroy();
    }
    drop((bufs, outputs));
    let _ = queue.roundtrip(&mut harness);
    let _ = ack_tx.send(());
}

impl TestClient {
    pub(crate) fn spawn_top_bars(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        size: (i32, i32),
    ) -> Self {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ack_tx, ack_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_top_bars_client(client_end, size, &ready_tx, &cmd_rx, &ack_tx);
        });
        drive(event_loop, state, &ready_rx);
        Self {
            cmd_tx,
            ack_rx,
            handle: Some(handle),
        }
    }

    pub(crate) fn spawn_window(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        spec: WindowSpec,
    ) -> (Self, WindowId) {
        Self::spawn_window_with(event_loop, state, spec, false)
    }

    pub(crate) fn spawn_modal_window(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        spec: WindowSpec,
    ) -> (Self, WindowId) {
        Self::spawn_window_with(event_loop, state, spec, true)
    }

    fn spawn_window_with(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        spec: WindowSpec,
        modal: bool,
    ) -> (Self, WindowId) {
        let before: Vec<WindowId> = state.shell.windows.iter().map(|window| window.id).collect();
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ack_tx, ack_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_window_client(client_end, spec, modal, &ready_tx, &cmd_rx, &ack_tx);
        });

        drive(event_loop, state, &ready_rx);
        let id = state
            .shell
            .windows
            .iter()
            .find(|window| !before.contains(&window.id))
            .expect("spawned window")
            .id;
        (
            Self {
                cmd_tx,
                ack_rx,
                handle: Some(handle),
            },
            id,
        )
    }

    pub(crate) fn spawn_raw_surface(
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        size: (i32, i32),
    ) -> (Self, WlSurface) {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        let client = state
            .display
            .insert_client(server_end, Arc::new(ClientState::default()))
            .expect("insert client");

        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ack_tx, ack_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("wayland connection");
            let (globals, mut queue) =
                registry_queue_init::<ClientHarness>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");

            let surface = compositor.create_surface(&qh, ());
            let mut buffers = Vec::new();
            let (pool, buffer) = shm_buffer(&shm, size, &qh);
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            buffers.push((pool, buffer));
            let mut harness = ClientHarness::default();
            queue.roundtrip(&mut harness).expect("raw surface mapped");
            ready_tx.send(surface.id().protocol_id()).expect("ready");

            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    ClientCmd::CommitBuffer(w, h) | ClientCmd::AckAndCommit(w, h) => {
                        let (pool, buffer) = shm_buffer(&shm, (w, h), &qh);
                        surface.attach(Some(&buffer), 0, 0);
                        surface.commit();
                        buffers.push((pool, buffer));
                        queue.roundtrip(&mut harness).expect("commit");
                        let _ = ack_tx.send(());
                    }
                    ClientCmd::Unmap => {
                        surface.attach(None, 0, 0);
                        surface.commit();
                        queue.roundtrip(&mut harness).expect("unmap");
                        let _ = ack_tx.send(());
                    }
                    ClientCmd::OpenAndUnmapChild(..) => {
                        let _ = ack_tx.send(());
                    }
                    ClientCmd::Destroy => {
                        surface.destroy();
                        let _ = queue.roundtrip(&mut harness);
                        let _ = ack_tx.send(());
                        break;
                    }
                }
            }
        });

        let protocol_id = drive(event_loop, state, &ready_rx);
        let surface = client
            .object_from_protocol_id::<WlSurface>(&state.display, protocol_id)
            .expect("raw wl_surface");
        (
            Self {
                cmd_tx,
                ack_rx,
                handle: Some(handle),
            },
            surface,
        )
    }

    pub(crate) fn ack_and_commit(
        &self,
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        size: (i32, i32),
    ) {
        self.cmd_tx
            .send(ClientCmd::AckAndCommit(size.0, size.1))
            .expect("send ack_and_commit");
        drive(event_loop, state, &self.ack_rx);
    }

    pub(crate) fn commit_buffer(
        &self,
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        id: WindowId,
        size: (i32, i32),
    ) {
        let before = state.shell.window(id).expect("window").commits;
        self.cmd_tx
            .send(ClientCmd::CommitBuffer(size.0, size.1))
            .expect("send commit_buffer");
        drive(event_loop, state, &self.ack_rx);
        let deadline = Instant::now() + Duration::from_secs(5);
        while state
            .shell
            .window(id)
            .is_some_and(|window| window.commits <= before)
        {
            assert!(Instant::now() < deadline, "timed out waiting for commit");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
    }

    pub(crate) fn unmap(&self, event_loop: &mut EventLoop<'static, State>, state: &mut State) {
        self.cmd_tx.send(ClientCmd::Unmap).expect("send unmap");
        drive(event_loop, state, &self.ack_rx);
    }

    pub(crate) fn open_and_unmap_child(
        &self,
        event_loop: &mut EventLoop<'static, State>,
        state: &mut State,
        size: (i32, i32),
    ) {
        self.cmd_tx
            .send(ClientCmd::OpenAndUnmapChild(size.0, size.1))
            .expect("send child");
        drive(event_loop, state, &self.ack_rx);
    }

    pub(crate) fn finish(mut self, event_loop: &mut EventLoop<'static, State>, state: &mut State) {
        let _ = self.cmd_tx.send(ClientCmd::Destroy);
        if let Some(handle) = self.handle.take() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() {
                assert!(Instant::now() < deadline, "timed out finishing client");
                state
                    .turn(event_loop, Some(Duration::from_millis(5)))
                    .expect("turn");
            }
            handle.join().expect("client thread");
        }
    }
}

#[test]
fn unmap_before_destroy_persists_window_size() {
    let folder = tempfile::tempdir().expect("tempdir");
    let (mut event_loop, mut state) =
        headless_state((1000, 800), Some(folder.path().join("window-sizes")));

    let (client, id) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "unmap.persist",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    state.resize(id, (500, 360).into());
    client.ack_and_commit(&mut event_loop, &mut state, (500, 360));
    assert_eq!(
        state.shell.window(id).expect("window").geometry().size,
        Size::from((500, 360))
    );

    // Child dialog unmapping via null buffer must not persist its size under the parent's app id.
    client.open_and_unmap_child(&mut event_loop, &mut state, (240, 180));
    assert_eq!(
        state.last_size(id),
        None,
        "child dialog unmap must not record a window size"
    );

    // Client commits a null buffer (unmap) before destroying its surface.
    client.unmap(&mut event_loop, &mut state);
    client.finish(&mut event_loop, &mut state);

    let (reopened_client, reopened) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "unmap.persist",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    assert_eq!(
        state.last_size(reopened),
        Some(Size::from((500, 360))),
        "unmapping before destroy lost the persisted window size"
    );
    reopened_client.finish(&mut event_loop, &mut state);
}

#[test]
fn cascade_wraps_multi_column_and_avoids_occupied_for_up_to_20_windows() {
    let area = Rectangle::new((0, 36).into(), (1440, 804).into());
    let size = Size::from((960, 640));
    let mut occupied = Vec::new();
    let mut front = None;

    for count in 1..=20 {
        let at = cascade_position(size, area, front, &occupied)
            .unwrap_or_else(|| centered_on(size, area));
        assert!(
            at.x >= area.loc.x
                && at.y >= area.loc.y
                && at.x + size.w <= area.loc.x + area.size.w
                && at.y + size.h <= area.loc.y + area.size.h,
            "window {count} at {at:?} escaped workarea {area:?}"
        );
        assert!(
            !occupied.contains(&at),
            "window {count} collided with existing window at {at:?}"
        );
        if count == 1 {
            assert_eq!(at, centered_on(size, area));
        } else if count == 2 {
            assert_eq!(at, occupied[0] + Point::from((CASCADE, CASCADE)));
        }
        occupied.push(at);
        front = Some(at);
    }
    assert_eq!(occupied.len(), 20);
}

#[test]
fn cascade_centers_when_output_leaves_no_room_and_handles_single_axis_room() {
    let area = Rectangle::new((16, 32).into(), (600, 400).into());
    assert_eq!(
        cascade_position(
            (600, 400).into(),
            area,
            Some((16, 32).into()),
            &[(16, 32).into()]
        ),
        None
    );
    assert_eq!(
        cascade_position(
            (700, 500).into(),
            area,
            Some((16, 32).into()),
            &[(16, 32).into()]
        ),
        None
    );

    let wide = Size::from((600, 200));
    let first = centered_on(wide, area);
    let second = cascade_position(wide, area, Some(first), &[first]).expect("vertical room");
    assert_eq!(second, first + Point::from((0, CASCADE)));
    assert!(second.y + wide.h <= area.loc.y + area.size.h);

    let tall = Size::from((300, 400));
    let first = centered_on(tall, area);
    let second = cascade_position(tall, area, Some(first), &[first]).expect("horizontal room");
    assert_eq!(second, first + Point::from((CASCADE, 0)));
    assert!(second.x + tall.w <= area.loc.x + area.size.w);
}

#[test]
fn cascade_skips_preoccupied_direct_slot_and_wraps_on_small_output() {
    let area = Rectangle::new((0, 0).into(), (800, 600).into());
    let size = Size::from((600, 480));
    let mut occupied = Vec::new();
    let mut front = None;
    for count in 1..=20 {
        let at = cascade_position(size, area, front, &occupied)
            .unwrap_or_else(|| centered_on(size, area));
        assert!(
            at.x >= 0 && at.y >= 0 && at.x + size.w <= 800 && at.y + size.h <= 600,
            "small-output window {count} at {at:?} escaped {area:?}"
        );
        assert!(
            !occupied.contains(&at),
            "small-output window {count} collided at {at:?}"
        );
        occupied.push(at);
        front = Some(at);
    }

    let direct_taken = Point::from((140, 140));
    let picked = cascade_position(
        (300, 240).into(),
        area,
        Some((100, 100).into()),
        &[(100, 100).into(), direct_taken],
    )
    .expect("alternate slot");
    assert_ne!(picked, direct_taken);
    assert_ne!(picked, Point::from((100, 100)));
}

#[test]
fn fixed_refresh_fullscreen_commit_waits_for_frame_clock() {
    assert!(!should_frame_early_on_commit(false, false, false));
    assert!(!should_frame_early_on_commit(true, false, false));
    assert!(!should_frame_early_on_commit(false, true, false));
    assert!(should_frame_early_on_commit(true, true, false));
    assert!(should_frame_early_on_commit(false, false, true));
    assert!(should_frame_early_on_commit(true, false, true));
}

#[test]
fn signal_kill_terminates_child_and_skips_protected_pids() {
    let mut child = Command::new("sleep")
        .arg("60")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep");
    let pid = child.id().cast_signed();

    signal_kill(0, None);
    signal_kill(-1, None);
    signal_kill(std::process::id().cast_signed(), None);
    signal_kill(pid, Some(pid));
    assert!(
        child.try_wait().expect("try_wait").is_none(),
        "protected pid must stay alive"
    );

    signal_kill(pid, None);
    let status = child.wait().expect("wait");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[derive(Default)]
struct RemapClient {
    configures: Vec<(i32, i32, Vec<u32>)>,
    last_serial: Option<u32>,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for RemapClient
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

wayland_client::delegate_noop!(RemapClient: ignore wayland_client::protocol::wl_compositor::WlCompositor);
wayland_client::delegate_noop!(RemapClient: ignore wayland_client::protocol::wl_surface::WlSurface);
wayland_client::delegate_noop!(RemapClient: ignore wayland_client::protocol::wl_shm::WlShm);
wayland_client::delegate_noop!(RemapClient: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(RemapClient: ignore wayland_client::protocol::wl_buffer::WlBuffer);

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for RemapClient
{
    fn event(
        _: &mut Self,
        wm_base: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, ()>
    for RemapClient
{
    fn event(
        client: &mut Self,
        _: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            client.last_serial = Some(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel, ()>
    for RemapClient
{
    fn event(
        client: &mut Self,
        _: &wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
        event: wayland_protocols::xdg::shell::client::xdg_toplevel::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_toplevel::Event::Configure {
            width,
            height,
            states,
        } = event
        {
            let parsed = states
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| u32::from_ne_bytes(*word))
                .collect();
            client.configures.push((width, height, parsed));
        }
    }
}

fn spawn_remap_client(
    client_end: std::os::unix::net::UnixStream,
    cmd_rx: std::sync::mpsc::Receiver<()>,
    cfg_tx: std::sync::mpsc::Sender<(i32, i32, Vec<u32>)>,
) -> std::thread::JoinHandle<()> {
    use std::{io::Write as _, os::fd::AsFd};
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{
            wl_compositor::WlCompositor,
            wl_shm::{self, WlShm},
        },
    };
    use wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase;

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<RemapClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();

        let mut data = RemapClient::default();
        while data.last_serial.is_none() {
            queue
                .blocking_dispatch(&mut data)
                .expect("initial configure");
        }
        xdg.ack_configure(data.last_serial.take().expect("serial"));

        let mut file = tempfile::tempfile().expect("shm file");
        let full_bytes = 640 * 480 * 4;
        file.write_all(&vec![0xFF_u8; full_bytes as usize])
            .expect("write shm");
        let pool = shm.create_pool(file.as_fd(), full_bytes, &qh, ());
        let full_buf = pool.create_buffer(0, 640, 480, 640 * 4, wl_shm::Format::Xrgb8888, &qh, ());
        let small_buf = pool.create_buffer(0, 300, 200, 300 * 4, wl_shm::Format::Xrgb8888, &qh, ());
        surface.attach(Some(&full_buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("map roundtrip");

        cmd_rx.recv().expect("wait unmap");
        surface.attach(None, 0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("unmap roundtrip");
        data.configures.clear();
        data.last_serial = None;
        cfg_tx.send((0, 0, Vec::new())).expect("signal unmapped");

        cmd_rx.recv().expect("wait remap");
        surface.commit();
        queue
            .roundtrip(&mut data)
            .expect("remap configure roundtrip");
        let remap_cfg = data.configures.last().cloned().expect("remap configure");
        xdg.ack_configure(data.last_serial.take().expect("remap serial"));
        surface.attach(Some(&small_buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("remap commit roundtrip");
        cfg_tx.send(remap_cfg).expect("send remap configure");
        let _ = cmd_rx.recv();
    })
}

#[test]
fn unmapped_maximized_and_aside_window_remaps_with_valid_configure_and_visible() {
    use std::{os::unix::net::UnixStream, sync::mpsc};
    use wayland_protocols::xdg::shell::client::xdg_toplevel::State as ClientState;

    let (mut event_loop, mut state) = crate::handlers::tests::headless_state(1, (640, 480), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (cfg_tx, cfg_rx) = mpsc::channel();
    let client = spawn_remap_client(client_end, cmd_rx, cfg_tx);

    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.iter().any(|window| window.mapped)
    });
    let id = state.shell.windows[0].id;
    assert!(
        state.shell.window(id).expect("window").covering.is_some(),
        "borderless 640x480 window should cover output before unmap"
    );
    state.toggle_show_desktop();
    assert!(state.shell.window(id).expect("window").aside);

    cmd_tx.send(()).expect("trigger unmap");
    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |_| cfg_rx.try_recv().is_ok());
    let unmapped = state.shell.window(id).expect("unmapped window");
    assert!(!unmapped.mapped);
    assert!(!unmapped.aside, "unmap must clear stale aside flag");
    assert!(
        unmapped.covering.is_none(),
        "unmap must clear stale covering output"
    );
    assert!(unmapped.motion.is_none(), "unmap must clear stale motion");

    cmd_tx.send(()).expect("trigger remap");
    let mut remap_cfg = None;
    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(cfg) = cfg_rx.try_recv() {
            remap_cfg = Some(cfg);
        }
        remap_cfg.is_some()
    });
    let (w, h, states) = remap_cfg.expect("remap configure");
    let maximized_wire = u32::from(ClientState::Maximized);
    assert!(
        !states.contains(&maximized_wire) || (w > 0 && h > 0),
        "maximized remap configure must carry non-zero target size, got ({w}, {h}) states={states:?}"
    );
    let window = state.shell.window(id).expect("remapped window");
    assert!(window.mapped);
    assert!(window.shown());
    assert!(
        window.covering.is_none(),
        "smaller remapped window must not keep stale covering output"
    );
    let _ = cmd_tx.send(());
    client.join().expect("client finished");
}

fn stacking_order(state: &State) -> Vec<WindowId> {
    state
        .shell
        .windows
        .iter()
        .filter(|window| window.mapped)
        .map(|window| window.id)
        .collect()
}

fn pos_in(order: &[WindowId], id: WindowId) -> usize {
    order.iter().position(|&window| window == id).expect("id")
}

fn window_by_app_id(state: &State, app_id: &str) -> WindowId {
    state
        .shell
        .windows
        .iter()
        .find(|window| window.app_id() == app_id)
        .unwrap_or_else(|| panic!("window {app_id}"))
        .id
}

fn dialog_spec(
    app_id: &'static str,
    size: (i32, i32),
    parent: Option<usize>,
    modal: bool,
) -> crate::outputs::tests::TestWindowSpec {
    crate::outputs::tests::TestWindowSpec {
        app_id,
        size,
        parent,
        modal,
        ..crate::outputs::tests::TestWindowSpec::default()
    }
}

#[test]
fn focusing_sibling_dialog_raises_parent_with_focused_sibling_topmost() {
    use crate::outputs::tests::{MappedHarness, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, _) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            dialog_spec("root", (400, 300), None, false),
            dialog_spec("dialog-1", (200, 140), Some(0), false),
            dialog_spec("dialog-2", (200, 140), Some(0), false),
            dialog_spec("grandchild-1", (120, 90), Some(1), false),
            dialog_spec("other", (400, 300), None, false),
        ],
    );
    let root = window_by_app_id(&state, "root");
    let c1 = window_by_app_id(&state, "dialog-1");
    let c2 = window_by_app_id(&state, "dialog-2");
    let g1 = window_by_app_id(&state, "grandchild-1");
    let other = window_by_app_id(&state, "other");

    state.focus(Some(other));
    assert_eq!(stacking_order(&state).last(), Some(&other));

    state.focus(Some(c1));
    assert_eq!(state.focused(), Some(c1));
    assert_eq!(stacking_order(&state), vec![other, root, c2, c1, g1]);

    state.focus(Some(other));
    state.focus(Some(c2));
    assert_eq!(state.focused(), Some(c2));
    assert_eq!(stacking_order(&state), vec![other, root, c1, g1, c2]);

    state.focus(Some(other));
    state.focus(Some(g1));
    assert_eq!(state.focused(), Some(g1));
    assert_eq!(stacking_order(&state), vec![other, root, c2, c1, g1]);
}

#[test]
fn focusing_nested_modal_chain_raises_all_ancestors_in_order() {
    use crate::outputs::tests::{MappedHarness, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, _) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            dialog_spec("root", (400, 300), None, false),
            dialog_spec("modal-1", (260, 200), Some(0), true),
            dialog_spec("modal-2", (140, 100), Some(1), true),
            dialog_spec("other", (400, 300), None, false),
            dialog_spec("pinned", (200, 150), None, false),
        ],
    );
    let root = window_by_app_id(&state, "root");
    let d1 = window_by_app_id(&state, "modal-1");
    let d2 = window_by_app_id(&state, "modal-2");
    let other = window_by_app_id(&state, "other");
    let pinned = window_by_app_id(&state, "pinned");
    state.set_above(pinned, true);

    for target in [root, d1, d2] {
        state.focus(Some(other));
        assert_eq!(stacking_order(&state), vec![root, d1, d2, other, pinned]);
        state.focus(Some(target));
        assert_eq!(state.focused(), Some(d2));
        assert_eq!(stacking_order(&state), vec![other, root, d1, d2, pinned]);
    }

    state.raise(WindowId(99_999));
    assert_eq!(stacking_order(&state), vec![other, root, d1, d2, pinned]);
}

#[test]
fn raise_stays_within_workspace_for_detached_child() {
    use crate::outputs::tests::{MappedHarness, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, _) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            dialog_spec("parent", (400, 300), None, false),
            dialog_spec("ws0-other", (400, 300), None, false),
            dialog_spec("child", (200, 140), Some(0), false),
            dialog_spec("ws1-other", (400, 300), None, false),
        ],
    );
    let parent = window_by_app_id(&state, "parent");
    let ws0_other = window_by_app_id(&state, "ws0-other");
    let child = window_by_app_id(&state, "child");
    let ws1_other = window_by_app_id(&state, "ws1-other");

    state.focus(Some(ws0_other));
    state.move_to_workspace(child, 1);
    state.move_to_workspace(ws1_other, 1);

    let before = stacking_order(&state);
    assert!(pos_in(&before, parent) < pos_in(&before, ws0_other));
    assert!(pos_in(&before, child) < pos_in(&before, ws1_other));

    state.focus(Some(child));
    let after_child = stacking_order(&state);
    assert!(pos_in(&after_child, ws1_other) < pos_in(&after_child, child));
    assert!(
        pos_in(&after_child, parent) < pos_in(&after_child, ws0_other),
        "raising detached child on workspace 1 must not reorder parent on workspace 0"
    );

    state.focus(Some(ws1_other));
    state.focus(Some(parent));
    let after_parent = stacking_order(&state);
    assert!(pos_in(&after_parent, ws0_other) < pos_in(&after_parent, parent));
    assert!(
        pos_in(&after_parent, child) < pos_in(&after_parent, ws1_other),
        "raising parent on workspace 0 must not reorder detached child on workspace 1"
    );
}
