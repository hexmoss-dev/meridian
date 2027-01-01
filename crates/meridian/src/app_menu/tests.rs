use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use meridian_protocols::app_menu::{
    client::{
        meridian_app_menu_host_v1::MeridianAppMenuHostV1,
        meridian_app_menu_manager_v1::MeridianAppMenuManagerV1,
        meridian_app_menu_output_v1::MeridianAppMenuOutputV1,
        meridian_app_menu_v1::{self, MeridianAppMenuV1},
        meridian_app_menu_window_v1::{self, MeridianAppMenuWindowV1},
    },
    snapshot::{
        MAX_SNAPSHOT_BYTES, MenuItemKind, MenuItemSnapshot, MenuSnapshot, ToggleState,
        TopMenuSnapshot, decode, encode, wire_chunks,
    },
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_output::WlOutput,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use crate::{
    control::Sandbox,
    handlers::tests::{headless_state, turn_until},
    state::ClientState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppEvent {
    Active(bool),
    AboutToShow(u32, u32),
    Activate(u32, u32),
    Opened(u32),
    Closed(u32),
}

enum AppCmd {
    SetSnapshot(u32, Vec<u8>),
    RawChunk(Vec<u8>),
    OpenMenu(u32, u32),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HostEvent {
    Snapshot(u32, Option<MenuSnapshot>),
    OpenMenu(u32, u32, String),
}

enum HostCmd {
    RegisterOutput(String),
    UnregisterOutput(String),
    AboutToShow(u32, u32),
    Activate(u32, u32),
    Opened(u32),
    Closed(u32),
    Quit,
}

struct ProbeGlobals;

impl Dispatch<WlRegistry, GlobalListContents> for ProbeGlobals {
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

struct AppClientState {
    configured: bool,
    events: Arc<Mutex<Vec<AppEvent>>>,
}

impl Dispatch<WlRegistry, GlobalListContents> for AppClientState {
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

delegate_noop!(AppClientState: ignore WlCompositor);
delegate_noop!(AppClientState: ignore WlSurface);
delegate_noop!(AppClientState: ignore WlShm);
delegate_noop!(AppClientState: ignore WlShmPool);
delegate_noop!(AppClientState: ignore WlBuffer);
delegate_noop!(AppClientState: ignore XdgToplevel);
delegate_noop!(AppClientState: ignore MeridianAppMenuManagerV1);

impl Dispatch<XdgWmBase, ()> for AppClientState {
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

impl Dispatch<XdgSurface, ()> for AppClientState {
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
            state.configured = true;
        }
    }
}

impl Dispatch<MeridianAppMenuV1, ()> for AppClientState {
    fn event(
        state: &mut Self,
        _: &MeridianAppMenuV1,
        event: meridian_app_menu_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let recorded = match event {
            meridian_app_menu_v1::Event::Active { active } => AppEvent::Active(active != 0),
            meridian_app_menu_v1::Event::AboutToShow { item_id, serial } => {
                AppEvent::AboutToShow(item_id, serial)
            }
            meridian_app_menu_v1::Event::Activate { item_id, serial } => {
                AppEvent::Activate(item_id, serial)
            }
            meridian_app_menu_v1::Event::Opened { serial } => AppEvent::Opened(serial),
            meridian_app_menu_v1::Event::Closed { serial } => AppEvent::Closed(serial),
            _ => return,
        };
        state.events.lock().unwrap().push(recorded);
    }
}

struct HostClientState {
    host: MeridianAppMenuHostV1,
    window_menu: Option<MeridianAppMenuWindowV1>,
    output_names: Vec<(WlOutput, String)>,
    pending: Vec<u8>,
    events: Arc<Mutex<Vec<HostEvent>>>,
}

impl Dispatch<WlRegistry, GlobalListContents> for HostClientState {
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

impl Dispatch<WlOutput, ()> for HostClientState {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wayland_client::protocol::wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_client::protocol::wl_output::Event::Name { name } = event {
            state.output_names.push((output.clone(), name));
        }
    }
}

delegate_noop!(HostClientState: ignore MeridianAppMenuHostV1);
delegate_noop!(HostClientState: ignore MeridianAppMenuOutputV1);

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for HostClientState {
    fn event(
        _: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        _: zwlr_foreign_toplevel_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(
        HostClientState,
        ZwlrForeignToplevelManagerV1,
        [
            zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (
                ZwlrForeignToplevelHandleV1,
                ()
            ),
        ]
    );
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for HostClientState {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        _: zwlr_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if state.window_menu.is_none() {
            state.window_menu = Some(state.host.get_window_menu(handle, qh, ()));
        }
    }
}

impl Dispatch<MeridianAppMenuWindowV1, ()> for HostClientState {
    fn event(
        state: &mut Self,
        _: &MeridianAppMenuWindowV1,
        event: meridian_app_menu_window_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            meridian_app_menu_window_v1::Event::SnapshotChunk { data } => {
                state.pending.extend_from_slice(&data);
            }
            meridian_app_menu_window_v1::Event::Snapshot { revision, data } => {
                let mut bytes = std::mem::take(&mut state.pending);
                bytes.extend_from_slice(&data);
                let decoded = (!bytes.is_empty()).then(|| decode(&bytes).expect("valid snapshot"));
                state
                    .events
                    .lock()
                    .unwrap()
                    .push(HostEvent::Snapshot(revision, decoded));
            }
            meridian_app_menu_window_v1::Event::OpenMenu {
                top_item_id,
                serial,
                output,
            } => {
                state
                    .events
                    .lock()
                    .unwrap()
                    .push(HostEvent::OpenMenu(top_item_id, serial, output));
            }
            _ => {}
        }
    }
}

fn poll_wayland_read(conn: &Connection) -> bool {
    let Some(guard) = conn.prepare_read() else {
        return true;
    };
    let fd = guard.connection_fd();
    let mut pfd = [rustix::event::PollFd::new(
        &fd,
        rustix::event::PollFlags::IN,
    )];
    let _ = rustix::event::poll(
        &mut pfd,
        Some(&rustix::time::Timespec {
            tv_sec: 0,
            tv_nsec: 10_000_000,
        }),
    );
    if pfd[0]
        .revents()
        .intersects(rustix::event::PollFlags::IN | rustix::event::PollFlags::HUP)
    {
        return match guard.read() {
            Ok(_) => true,
            Err(wayland_client::backend::WaylandError::Io(err))
                if err.kind() == std::io::ErrorKind::WouldBlock =>
            {
                true
            }
            Err(_) => false,
        };
    }
    true
}

fn commit_test_shm(
    shm: &WlShm,
    qh: &QueueHandle<AppClientState>,
    surface: &WlSurface,
) -> (WlShmPool, WlBuffer) {
    use std::io::Write;
    let (w, h) = (200_i32, 150_i32);
    let stride = w * 4;
    let mut file = tempfile::tempfile().expect("shm file");
    file.write_all(&0xFF30_60C0_u32.to_le_bytes().repeat((w * h) as usize))
        .expect("write pixels");
    let pool = shm.create_pool(file.as_fd(), stride * h, qh, ());
    let buffer = pool.create_buffer(0, w, h, stride, wl_shm::Format::Argb8888, qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, w, h);
    surface.commit();
    (pool, buffer)
}

struct AppClientHandle {
    events: Arc<Mutex<Vec<AppEvent>>>,
    tx: mpsc::Sender<AppCmd>,
    disconnected: Arc<Mutex<Option<bool>>>,
    thread: thread::JoinHandle<()>,
}

fn spawn_app_menu_client(state: &mut crate::state::State) -> AppClientHandle {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let events = Arc::new(Mutex::new(Vec::new()));
    let disconnected = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel();
    let client_events = Arc::clone(&events);
    let client_disconnected = Arc::clone(&disconnected);
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<AppClientState>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let manager: MeridianAppMenuManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("meridian_app_menu_manager_v1");

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        let menu = manager.get_menu(&toplevel, &qh, ());
        surface.commit();

        let mut data = AppClientState {
            configured: false,
            events: client_events,
        };
        let mut pool_buf: Option<(WlShmPool, WlBuffer)> = None;
        loop {
            if queue.dispatch_pending(&mut data).is_err() {
                *client_disconnected.lock().unwrap() = Some(true);
                return;
            }
            if data.configured && pool_buf.is_none() {
                pool_buf = Some(commit_test_shm(&shm, &qh, &surface));
            }
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    AppCmd::SetSnapshot(rev, bytes) => {
                        let (chunks, last) = wire_chunks(&bytes);
                        for chunk in chunks {
                            menu.snapshot_chunk(chunk.to_vec());
                        }
                        menu.set_snapshot(rev, last.to_vec());
                    }
                    AppCmd::RawChunk(bytes) => menu.snapshot_chunk(bytes),
                    AppCmd::OpenMenu(top_id, serial) => menu.open_menu(top_id, serial),
                    AppCmd::Quit => {
                        let _ = conn.flush();
                        return;
                    }
                }
            }
            if conn.flush().is_err() || !poll_wayland_read(&conn) {
                *client_disconnected.lock().unwrap() = Some(true);
                return;
            }
        }
    });
    AppClientHandle {
        events,
        tx,
        disconnected,
        thread: handle,
    }
}

fn spawn_host_client(
    state: &mut crate::state::State,
) -> (
    Arc<Mutex<Vec<HostEvent>>>,
    mpsc::Sender<HostCmd>,
    thread::JoinHandle<()>,
) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let events = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = mpsc::channel();
    let client_events = Arc::clone(&events);
    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<HostClientState>(&conn).expect("registry");
        let qh = queue.handle();
        let _toplevels: ZwlrForeignToplevelManagerV1 = globals
            .bind(&qh, 1..=3, ())
            .expect("zwlr_foreign_toplevel_manager_v1");
        let host: MeridianAppMenuHostV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("meridian_app_menu_host_v1");
        let _outputs: Vec<WlOutput> = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == WlOutput::interface().name)
                .map(|g| globals.registry().bind(g.name, g.version.min(4), &qh, ()))
                .collect()
        });
        let mut registrations: std::collections::HashMap<String, MeridianAppMenuOutputV1> =
            std::collections::HashMap::new();
        let mut data = HostClientState {
            host,
            window_menu: None,
            output_names: Vec::new(),
            pending: Vec::new(),
            events: client_events,
        };
        let _ = queue.roundtrip(&mut data);
        loop {
            if queue.dispatch_pending(&mut data).is_err() {
                return;
            }
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    HostCmd::RegisterOutput(name) => {
                        if let Some((output, _)) =
                            data.output_names.iter().find(|(_, n)| *n == name)
                            && !registrations.contains_key(&name)
                        {
                            registrations.insert(name, data.host.register_output(output, &qh, ()));
                        }
                    }
                    HostCmd::UnregisterOutput(name) => {
                        if let Some(reg) = registrations.remove(&name) {
                            reg.destroy();
                        }
                    }
                    HostCmd::AboutToShow(id, serial) => {
                        if let Some(wm) = &data.window_menu {
                            wm.about_to_show(id, serial);
                        }
                    }
                    HostCmd::Activate(id, serial) => {
                        if let Some(wm) = &data.window_menu {
                            wm.activate(id, serial);
                        }
                    }
                    HostCmd::Opened(serial) => {
                        if let Some(wm) = &data.window_menu {
                            wm.opened(serial);
                        }
                    }
                    HostCmd::Closed(serial) => {
                        if let Some(wm) = &data.window_menu {
                            wm.closed(serial);
                        }
                    }
                    HostCmd::Quit => {
                        // Drop socket abruptly without sending destroy to test crash fallback.
                        return;
                    }
                }
            }
            if conn.flush().is_err() || !poll_wayland_read(&conn) {
                return;
            }
        }
    });
    (events, tx, handle)
}

fn sample_snapshot(extra_items: usize) -> MenuSnapshot {
    let mut items = vec![
        MenuItemSnapshot {
            id: 10,
            label: "Save".to_owned(),
            mnemonic: Some('S'),
            kind: MenuItemKind::Action,
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: Some("Ctrl+S".to_owned()),
        },
        MenuItemSnapshot {
            id: 20,
            label: "Recent".to_owned(),
            mnemonic: None,
            kind: MenuItemKind::Submenu(vec![MenuItemSnapshot {
                id: 21,
                label: "Draft.txt".to_owned(),
                mnemonic: None,
                kind: MenuItemKind::Action,
                enabled: true,
                destructive: false,
                toggle: ToggleState::None,
                icon: None,
                accelerator: None,
            }]),
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        },
    ];
    for idx in 0..extra_items {
        items.push(MenuItemSnapshot {
            id: 100 + idx as u32,
            label: format!("Long menu entry padding for chunking test number {idx:03}"),
            mnemonic: None,
            kind: MenuItemKind::Action,
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        });
    }
    MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "File".to_owned(),
            mnemonic: Some('F'),
            items,
        }],
    }
}

#[test]
fn sandboxed_client_sees_manager_but_not_host() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);

    let (server_sandboxed, client_sandboxed) = UnixStream::pair().expect("socket pair");
    state
        .display
        .insert_client(
            server_sandboxed,
            Arc::new(ClientState {
                sandbox: Some(Sandbox {
                    engine: Some("flatpak".to_owned()),
                    app_id: Some("org.example.App".to_owned()),
                    instance_id: Some("42".to_owned()),
                }),
                ..ClientState::default()
            }),
        )
        .expect("insert sandboxed client");

    let (server_host, client_host) = UnixStream::pair().expect("socket pair");
    state.add_client(server_host);

    let probe = |stream: UnixStream| {
        thread::spawn(move || {
            let conn = Connection::from_socket(stream).expect("connection");
            let (globals, _queue) = registry_queue_init::<ProbeGlobals>(&conn).expect("registry");
            globals.contents().with_list(|list| {
                let has_manager = list
                    .iter()
                    .any(|g| g.interface == MeridianAppMenuManagerV1::interface().name);
                let has_host = list
                    .iter()
                    .any(|g| g.interface == MeridianAppMenuHostV1::interface().name);
                (has_manager, has_host)
            })
        })
    };

    let sandbox_probe = probe(client_sandboxed);
    let host_probe = probe(client_host);
    let done = Arc::new(Mutex::new(false));
    let done_check = Arc::clone(&done);
    let waiter = thread::spawn(move || {
        let res = (
            sandbox_probe.join().expect("sandbox probe"),
            host_probe.join().expect("host probe"),
        );
        *done_check.lock().unwrap() = true;
        res
    });

    turn_until(&mut state, &mut event_loop, |_| *done.lock().unwrap());
    let ((sandbox_mgr, sandbox_host), (host_mgr, host_host)) = waiter.join().expect("join probes");
    assert!(
        sandbox_mgr,
        "sandboxed client must see meridian_app_menu_manager_v1"
    );
    assert!(
        !sandbox_host,
        "sandboxed client must NOT see meridian_app_menu_host_v1"
    );
    assert!(host_mgr, "unsandboxed client must see manager");
    assert!(host_host, "unsandboxed client must see host");
}

#[test]
fn per_output_active_toggles_on_register_move_unregister_and_host_crash() {
    let (mut event_loop, mut state) = headless_state(2, (800, 600), false);
    assert_eq!(state.shell.outputs.len(), 2);

    let AppClientHandle {
        events: app_events,
        tx: app_tx,
        thread: app_thread,
        ..
    } = spawn_app_menu_client(&mut state);
    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.first().is_some_and(|w| w.mapped)
            && !app_events.lock().unwrap().is_empty()
    });
    assert_eq!(
        *app_events.lock().unwrap(),
        vec![AppEvent::Active(false)],
        "initial active must be 0 with no host registered"
    );
    let win_id = state.shell.windows[0].id;
    state.shell.window_mut(win_id).unwrap().location = (100, 100).into();
    state.frame();

    let output0_name = state.shell.outputs[0].name();
    let (_host_events, host_tx, host_thread) = spawn_host_client(&mut state);
    host_tx
        .send(HostCmd::RegisterOutput(output0_name.clone()))
        .unwrap();
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(true))
    });

    // Move window to output 1 (no host registered there) -> active(0).
    let output1_loc = state.shell.outputs[1].current_location();
    state.shell.window_mut(win_id).unwrap().location =
        (output1_loc.x + 100, output1_loc.y + 100).into();
    state.frame();
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(false))
    });

    // Move window back to output 0 -> active(1).
    let output0_loc = state.shell.outputs[0].current_location();
    state.shell.window_mut(win_id).unwrap().location =
        (output0_loc.x + 100, output0_loc.y + 100).into();
    state.frame();
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(true))
    });

    // Explicit unregister -> active(0), then re-register -> active(1).
    host_tx
        .send(HostCmd::UnregisterOutput(output0_name.clone()))
        .unwrap();
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(false))
    });
    host_tx.send(HostCmd::RegisterOutput(output0_name)).unwrap();
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(true))
    });

    // Simulate host crash (abrupt socket close without destroy) -> active(0).
    host_tx.send(HostCmd::Quit).unwrap();
    host_thread.join().expect("host thread exit");
    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().last() == Some(&AppEvent::Active(false))
    });

    app_tx.send(AppCmd::Quit).unwrap();
    drop((state, event_loop));
    app_thread.join().expect("app thread");
}

#[test]
fn relays_chunked_snapshots_valid_requests_and_rejects_invalid_ids_and_oversized_payloads() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let output_name = state.shell.outputs[0].name();

    let AppClientHandle {
        events: app_events,
        tx: app_tx,
        disconnected: app_disconnected,
        thread: app_thread,
    } = spawn_app_menu_client(&mut state);
    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.first().is_some_and(|w| w.mapped)
    });
    let win_id = state.shell.windows[0].id;
    state.focus(Some(win_id));
    state.frame();

    let (host_events, host_tx, host_thread) = spawn_host_client(&mut state);
    host_tx
        .send(HostCmd::RegisterOutput(output_name.clone()))
        .unwrap();
    turn_until(&mut state, &mut event_loop, |state| {
        !state.protocols.app_menus.window_hosts.is_empty()
            && app_events.lock().unwrap().last() == Some(&AppEvent::Active(true))
    });

    // Publish a multi-chunk snapshot (> 3000 bytes).
    let snap = sample_snapshot(80);
    let encoded = encode(&snap).expect("encode multi-chunk snapshot");
    assert!(encoded.len() > 3000, "test expects multi-chunk snapshot");
    app_tx.send(AppCmd::SetSnapshot(7, encoded)).unwrap();

    turn_until(&mut state, &mut event_loop, |_| {
        host_events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, HostEvent::Snapshot(7, Some(_))))
    });
    assert!(
        host_events
            .lock()
            .unwrap()
            .contains(&HostEvent::Snapshot(7, Some(snap)))
    );

    // Valid host requests reach app; invalid IDs are silently dropped.
    host_tx.send(HostCmd::Opened(40)).unwrap();
    host_tx.send(HostCmd::AboutToShow(20, 41)).unwrap();
    host_tx.send(HostCmd::AboutToShow(10, 42)).unwrap(); // action ID, not submenu -> dropped
    host_tx.send(HostCmd::Activate(9999, 43)).unwrap(); // unknown ID -> dropped
    host_tx.send(HostCmd::Activate(20, 44)).unwrap(); // submenu ID, not action -> dropped
    host_tx.send(HostCmd::Activate(10, 45)).unwrap(); // valid action
    host_tx.send(HostCmd::Closed(46)).unwrap();

    turn_until(&mut state, &mut event_loop, |_| {
        app_events.lock().unwrap().contains(&AppEvent::Closed(46))
    });
    let log = app_events.lock().unwrap().clone();
    assert!(log.contains(&AppEvent::Opened(40)));
    assert!(log.contains(&AppEvent::AboutToShow(20, 41)));
    assert!(!log.contains(&AppEvent::AboutToShow(10, 42)));
    assert!(!log.contains(&AppEvent::Activate(9999, 43)));
    assert!(!log.contains(&AppEvent::Activate(20, 44)));
    assert!(log.contains(&AppEvent::Activate(10, 45)));

    // Focused app open_menu with valid top_item_id reaches host on active output; invalid ID dropped.
    app_tx.send(AppCmd::OpenMenu(9999, 50)).unwrap();
    app_tx.send(AppCmd::OpenMenu(1, 51)).unwrap();
    turn_until(&mut state, &mut event_loop, |_| {
        host_events
            .lock()
            .unwrap()
            .contains(&HostEvent::OpenMenu(1, 51, output_name.clone()))
    });
    assert!(
        !host_events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, HostEvent::OpenMenu(9999, ..)))
    );

    // Oversized snapshot chunk triggers InvalidSnapshot protocol error and disconnects app.
    let mut sent = 0;
    while sent <= MAX_SNAPSHOT_BYTES {
        app_tx.send(AppCmd::RawChunk(vec![0xAA; 2048])).unwrap();
        sent += 2048;
    }
    turn_until(&mut state, &mut event_loop, |_| {
        app_disconnected.lock().unwrap().is_some()
    });
    assert_eq!(*app_disconnected.lock().unwrap(), Some(true));

    host_tx.send(HostCmd::Quit).unwrap();
    drop((state, event_loop));
    app_thread.join().expect("app thread");
    host_thread.join().expect("host thread");
}
