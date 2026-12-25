use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};

use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[derive(Default)]
struct ShmClient {
    configured: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for ShmClient {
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

delegate_noop!(ShmClient: ignore WlCompositor);
delegate_noop!(ShmClient: ignore WlSubcompositor);
delegate_noop!(ShmClient: ignore WlSubsurface);
delegate_noop!(ShmClient: ignore WlSurface);
delegate_noop!(ShmClient: ignore WlShm);
delegate_noop!(ShmClient: ignore WlShmPool);
delegate_noop!(ShmClient: ignore WlBuffer);
delegate_noop!(ShmClient: ignore XdgToplevel);

impl Dispatch<XdgWmBase, ()> for ShmClient {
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

impl Dispatch<XdgSurface, ()> for ShmClient {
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

pub(crate) enum WindowCmd {
    CommitRoot(i32, i32),
    CommitSub(i32, i32),
    Quit,
}

pub(crate) struct TestWindowClient {
    tx: mpsc::Sender<WindowCmd>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestWindowClient {
    pub(crate) fn send(&self, cmd: WindowCmd) {
        self.tx.send(cmd).expect("send window command");
    }
}

impl Drop for TestWindowClient {
    fn drop(&mut self) {
        let _ = self.tx.send(WindowCmd::Quit);
        if let Some(handle) = self.handle.take() {
            handle.join().expect("test window client thread");
        }
    }
}

fn attach_shm(
    shm: &WlShm,
    qh: &QueueHandle<ShmClient>,
    surface: &WlSurface,
    width: i32,
    height: i32,
    argb: u32,
) -> (WlShmPool, WlBuffer) {
    use std::io::Write;

    let stride = width * 4;
    let byte_len = stride * height;
    let mut file = tempfile::tempfile().expect("shm file");
    let pixels = argb
        .to_le_bytes()
        .repeat(usize::try_from(width * height).expect("positive pixel count"));
    file.write_all(&pixels).expect("write shm pixels");
    let pool = shm.create_pool(file.as_fd(), byte_len, qh, ());
    let buffer = pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, width, height);
    surface.commit();
    (pool, buffer)
}

pub(crate) fn headless_state(
    outputs: usize,
    size: (i32, i32),
    animations: bool,
) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs },
        output_size: Some(Size::from(size)),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = animations;
    config.desktop.animations.reduced = false;
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

pub(crate) fn turn_until(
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

pub(crate) fn spawn_shm_window(
    state: &mut State,
    initial_root: (i32, i32),
    initial_sub: Option<(i32, i32)>,
    argb: u32,
) -> TestWindowClient {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<ShmClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let subcompositor: WlSubcompositor =
            globals.bind(&qh, 1..=1, ()).expect("wl_subcompositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

        let root = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&root, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        root.commit();

        let mut data = ShmClient::default();
        while data.configured == 0 {
            queue.blocking_dispatch(&mut data).expect("configure");
        }

        let mut kept = Vec::new();
        let sub_pair = initial_sub.map(|(w, h)| {
            let sub = compositor.create_surface(&qh, ());
            let subsurface = subcompositor.get_subsurface(&sub, &root, &qh, ());
            kept.push(attach_shm(&shm, &qh, &sub, w, h, argb));
            (sub, subsurface)
        });
        kept.push(attach_shm(
            &shm,
            &qh,
            &root,
            initial_root.0,
            initial_root.1,
            argb,
        ));
        if let Some((_, subsurface)) = &sub_pair {
            subsurface.set_desync();
        }
        conn.flush().expect("flush initial commit");

        while let Ok(cmd) = rx.recv() {
            match cmd {
                WindowCmd::CommitRoot(w, h) => {
                    kept.push(attach_shm(&shm, &qh, &root, w, h, argb));
                    conn.flush().expect("flush root commit");
                }
                WindowCmd::CommitSub(w, h) => {
                    let (sub, _) = sub_pair.as_ref().expect("subsurface present");
                    kept.push(attach_shm(&shm, &qh, sub, w, h, argb));
                    conn.flush().expect("flush sub commit");
                }
                WindowCmd::Quit => break,
            }
        }
        drop((kept, sub_pair, toplevel, xdg_surface, root));
    });
    TestWindowClient {
        tx,
        handle: Some(handle),
    }
}
