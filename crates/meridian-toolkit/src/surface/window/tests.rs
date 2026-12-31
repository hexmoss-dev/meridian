use std::{
    collections::HashMap,
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use wayland_protocols::xdg::shell::client::xdg_toplevel;

use super::*;
use crate::surface::{Showing, WindowOptions};

const WL_COMPOSITOR_CREATE_SURFACE: u32 = 0;
const WL_COMPOSITOR_CREATE_REGION: u32 = 1;
const WL_REGION_DESTROY: u32 = 0;
const WL_REGION_ADD: u32 = 1;
const WL_SURFACE_SET_OPAQUE_REGION: u32 = 4;
const XDG_WM_BASE_GET_XDG_SURFACE: u32 = 2;
const XDG_SURFACE_GET_TOPLEVEL: u32 = 1;
const XDG_TOPLEVEL_SET_TITLE: u32 = 2;
pub(crate) const XDG_TOPLEVEL_SET_MAX_SIZE: u32 = 7;
pub(crate) const XDG_TOPLEVEL_SET_MIN_SIZE: u32 = 8;

pub(crate) type OpaqueRegionUpdate = Option<Vec<(i32, i32, i32, i32)>>;

pub(crate) struct XdgConfigure {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) states: Vec<xdg_toplevel::State>,
    pub(crate) serial: u32,
}

pub(crate) struct XdgStubHandle {
    pub(crate) toplevel_opcodes: Arc<Mutex<Vec<u32>>>,
    pub(crate) opaque_regions: Arc<Mutex<Vec<OpaqueRegionUpdate>>>,
    pub(crate) configures: mpsc::Sender<XdgConfigure>,
    thread: Option<thread::JoinHandle<()>>,
}

impl XdgStubHandle {
    pub(crate) fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            thread.join().expect("xdg stub server");
        }
    }
}

fn write_wl_global(stream: &mut UnixStream, reg: u32, name: u32, iface: &str, ver: u32) {
    let len = iface.len() + 1;
    let padded = (len + 3) & !3;
    let size = 8 + 4 + 4 + padded + 4;
    let mut msg = Vec::with_capacity(size);
    msg.extend_from_slice(&reg.to_ne_bytes());
    msg.extend_from_slice(&(u32::try_from(size).expect("size") << 16).to_ne_bytes());
    msg.extend_from_slice(&name.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(len).expect("len").to_ne_bytes());
    msg.extend_from_slice(iface.as_bytes());
    msg.resize(msg.len() + (padded - iface.len()), 0);
    msg.extend_from_slice(&ver.to_ne_bytes());
    let _ = stream.write_all(&msg);
}

fn write_xdg_configure(
    stream: &mut UnixStream,
    xdg_surface_id: u32,
    toplevel_id: u32,
    cfg: &XdgConfigure,
) {
    let states_bytes = cfg.states.len() * 4;
    let toplevel_size = 8 + 4 + 4 + 4 + states_bytes;
    let mut msg = Vec::with_capacity(toplevel_size + 12);
    msg.extend_from_slice(&toplevel_id.to_ne_bytes());
    msg.extend_from_slice(&(u32::try_from(toplevel_size).expect("size") << 16).to_ne_bytes());
    msg.extend_from_slice(&cfg.width.to_ne_bytes());
    msg.extend_from_slice(&cfg.height.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(states_bytes).expect("states").to_ne_bytes());
    for &state in &cfg.states {
        msg.extend_from_slice(&u32::from(state).to_ne_bytes());
    }
    msg.extend_from_slice(&xdg_surface_id.to_ne_bytes());
    msg.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
    msg.extend_from_slice(&cfg.serial.to_ne_bytes());
    let _ = stream.write_all(&msg);
}

#[derive(Default)]
struct XdgStubState {
    reg_id: Option<u32>,
    comp_id: Option<u32>,
    wm_base_id: Option<u32>,
    surface_id: Option<u32>,
    xdg_surface_id: Option<u32>,
    toplevel_id: Option<u32>,
    regions: HashMap<u32, Vec<(i32, i32, i32, i32)>>,
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_ne_bytes(bytes[0..4].try_into().expect("u32"))
}

fn handle_xdg_display_request(
    server: &mut UnixStream,
    opcode: u32,
    payload: &[u8],
    (advertise_canvas, xdg_version): (bool, u32),
    state: &mut XdgStubState,
    cfg_rx: &mpsc::Receiver<XdgConfigure>,
) {
    if opcode == 1 && payload.len() >= 4 {
        let reg = read_u32(payload);
        state.reg_id = Some(reg);
        write_wl_global(server, reg, 1, "wl_compositor", 4);
        write_wl_global(server, reg, 2, "xdg_wm_base", xdg_version);
        if advertise_canvas {
            write_wl_global(
                server,
                reg,
                3,
                "meridian_canvas_manager_v1",
                meridian_canvas::WIRE_PROTOCOL_VERSION,
            );
        } else {
            write_wl_global(server, reg, 3, "wl_shm", 1);
        }
        write_wl_global(server, reg, 4, "wl_seat", 5);
    } else if opcode == 0 && payload.len() >= 4 {
        if let (Some(xdg_id), Some(top_id)) = (state.xdg_surface_id, state.toplevel_id) {
            while let Ok(cfg) = cfg_rx.try_recv() {
                write_xdg_configure(server, xdg_id, top_id, &cfg);
            }
        }
        let cb = read_u32(payload);
        let mut reply = Vec::with_capacity(24);
        reply.extend_from_slice(&cb.to_ne_bytes());
        reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
        reply.extend_from_slice(&0_u32.to_ne_bytes());
        reply.extend_from_slice(&1_u32.to_ne_bytes());
        reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
        reply.extend_from_slice(&cb.to_ne_bytes());
        let _ = server.write_all(&reply);
    }
}

fn handle_xdg_object_request(
    object: u32,
    opcode: u32,
    payload: &[u8],
    state: &mut XdgStubState,
    recorded: &Mutex<Vec<u32>>,
    recorded_opaque: &Mutex<Vec<OpaqueRegionUpdate>>,
) {
    if Some(object) == state.reg_id && opcode == 0 && payload.len() >= 8 {
        let name = read_u32(payload);
        let new_id = read_u32(&payload[payload.len() - 4..]);
        match name {
            1 => state.comp_id = Some(new_id),
            2 => state.wm_base_id = Some(new_id),
            _ => {}
        }
    } else if Some(object) == state.comp_id && payload.len() >= 4 {
        match opcode {
            WL_COMPOSITOR_CREATE_SURFACE => state.surface_id = Some(read_u32(payload)),
            WL_COMPOSITOR_CREATE_REGION => {
                state.regions.insert(read_u32(payload), Vec::new());
            }
            _ => {}
        }
    } else if Some(object) == state.surface_id
        && opcode == WL_SURFACE_SET_OPAQUE_REGION
        && payload.len() >= 4
    {
        let region_id = read_u32(payload);
        let update =
            (region_id != 0).then(|| state.regions.get(&region_id).cloned().unwrap_or_default());
        recorded_opaque.lock().expect("opaque").push(update);
    } else if state.regions.contains_key(&object) {
        if opcode == WL_REGION_ADD && payload.len() >= 16 {
            let rect = (
                i32::from_ne_bytes(payload[0..4].try_into().expect("x")),
                i32::from_ne_bytes(payload[4..8].try_into().expect("y")),
                i32::from_ne_bytes(payload[8..12].try_into().expect("w")),
                i32::from_ne_bytes(payload[12..16].try_into().expect("h")),
            );
            if let Some(parts) = state.regions.get_mut(&object) {
                parts.push(rect);
            }
        } else if opcode == WL_REGION_DESTROY {
            state.regions.remove(&object);
        }
    } else if Some(object) == state.wm_base_id
        && opcode == XDG_WM_BASE_GET_XDG_SURFACE
        && payload.len() >= 4
    {
        state.xdg_surface_id = Some(read_u32(payload));
    } else if Some(object) == state.xdg_surface_id
        && opcode == XDG_SURFACE_GET_TOPLEVEL
        && payload.len() >= 4
    {
        state.toplevel_id = Some(read_u32(payload));
    } else if Some(object) == state.toplevel_id {
        recorded.lock().expect("opcodes").push(opcode);
    }
}

pub(crate) fn spawn_xdg_stub_server(
    advertise_canvas: bool,
    xdg_version: u32,
) -> (UnixStream, XdgStubHandle) {
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let toplevel_opcodes = Arc::new(Mutex::new(Vec::<u32>::new()));
    let opaque_regions = Arc::new(Mutex::new(Vec::<OpaqueRegionUpdate>::new()));
    let recorded = Arc::clone(&toplevel_opcodes);
    let recorded_opaque = Arc::clone(&opaque_regions);
    let (cfg_tx, cfg_rx) = mpsc::channel::<XdgConfigure>();
    let thread = thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut state = XdgStubState::default();
        while server.read_exact(&mut header).is_ok() {
            let object = read_u32(&header[0..4]);
            let word = read_u32(&header[4..8]);
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if object == 1 {
                handle_xdg_display_request(
                    &mut server,
                    opcode,
                    &payload,
                    (advertise_canvas, xdg_version),
                    &mut state,
                    &cfg_rx,
                );
            } else {
                handle_xdg_object_request(
                    object,
                    opcode,
                    &payload,
                    &mut state,
                    &recorded,
                    &recorded_opaque,
                );
            }
        }
    });
    (
        client,
        XdgStubHandle {
            toplevel_opcodes,
            opaque_regions,
            configures: cfg_tx,
            thread: Some(thread),
        },
    )
}

#[cfg(feature = "own-drawing")]
#[test]
fn own_canvas_v7_toplevel_with_saved_size_and_shadow_tiled_stays_floating() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, stub) = spawn_xdg_stub_server(false, 7);
    let display = Display::from_socket(client).expect("display");
    let options = WindowOptions::new().title("Saved").size(800, 600);
    let surface = WindowSurface::new(&display, &options, (320, 240), (0, 0), None);
    assert!(matches!(surface.painted.canvas, Some(Canvas::Own(_))));

    stub.configures
        .send(XdgConfigure {
            width: 800,
            height: 600,
            states: vec![
                xdg_toplevel::State::TiledLeft,
                xdg_toplevel::State::TiledRight,
                xdg_toplevel::State::TiledTop,
                xdg_toplevel::State::TiledBottom,
            ],
            serial: 1,
        })
        .expect("send configure");
    display.roundtrip();

    assert!(
        !surface.layout_tiled(),
        "v7 own-canvas toplevel with shadow-suppression TILED and no CONSTRAINED must stay floating"
    );
    assert!(
        surface.allows_programmatic_resize(),
        "floating v7 own-canvas window must allow programmatic resize"
    );

    drop((surface, display));
    stub.join();
}

#[test]
fn title_only_reconfigure_does_not_mark_uncommitted_or_resend_limits() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, stub) = spawn_xdg_stub_server(true, 7);
    let display = Display::from_socket(client).expect("display");
    let initial = WindowOptions::new().title("Track A").size(640, 480);
    let surface = WindowSurface::new(&display, &initial, (320, 240), (1200, 900), None);
    display.roundtrip();
    surface.painted.told().uncommitted = false;
    stub.toplevel_opcodes.lock().expect("opcodes").clear();

    let title_only = initial.clone().title("Track B");
    surface.reconfigure(&initial, &title_only, (320, 240), (1200, 900));
    display.flush();
    display.roundtrip();

    assert!(
        !surface.pending(),
        "title-only reconfigure must not set uncommitted = true"
    );
    let opcodes = std::mem::take(&mut *stub.toplevel_opcodes.lock().expect("opcodes"));
    assert!(opcodes.contains(&XDG_TOPLEVEL_SET_TITLE));
    assert!(
        !opcodes.contains(&XDG_TOPLEVEL_SET_MIN_SIZE),
        "title-only reconfigure must not resend set_min_size: {opcodes:?}"
    );
    assert!(
        !opcodes.contains(&XDG_TOPLEVEL_SET_MAX_SIZE),
        "title-only reconfigure must not resend set_max_size: {opcodes:?}"
    );

    let rounded = title_only.clone().corners(12);
    surface.reconfigure(&title_only, &rounded, (320, 240), (1200, 900));
    assert!(
        surface.pending(),
        "corner radius change must mark uncommitted"
    );
    surface.painted.told().uncommitted = false;
    stub.toplevel_opcodes.lock().expect("opcodes").clear();

    let fixed = rounded.clone().resizable(false);
    surface.reconfigure(&rounded, &fixed, (320, 240), (1200, 900));
    assert!(surface.pending(), "resizable change must mark uncommitted");
    surface.painted.told().uncommitted = false;
    stub.toplevel_opcodes.lock().expect("opcodes").clear();

    surface.reconfigure(&fixed, &fixed, (400, 240), (1200, 900));
    display.flush();
    display.roundtrip();
    assert!(surface.pending(), "limit change must mark uncommitted");
    let limit_opcodes = std::mem::take(&mut *stub.toplevel_opcodes.lock().expect("opcodes"));
    assert!(limit_opcodes.contains(&XDG_TOPLEVEL_SET_MIN_SIZE));
    assert!(!limit_opcodes.contains(&XDG_TOPLEVEL_SET_MAX_SIZE));

    drop((surface, display));
    stub.join();
}

#[test]
fn set_opaque_region_sends_rects_deduplicates_and_clears() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, stub) = spawn_xdg_stub_server(true, 7);
    let display = Display::from_socket(client).expect("display");
    let options = WindowOptions::new().title("Opaque").size(640, 480);
    let surface = WindowSurface::new(&display, &options, (320, 240), (0, 0), None);
    display.roundtrip();
    stub.opaque_regions.lock().expect("opaque").clear();

    let cross = vec![(12, 0, 616, 480), (0, 12, 640, 456)];
    surface.set_opaque_region(Some(cross.clone()));
    surface.set_opaque_region(Some(cross.clone()));
    display.flush();
    display.roundtrip();
    assert_eq!(
        std::mem::take(&mut *stub.opaque_regions.lock().expect("opaque")),
        vec![Some(cross)],
        "identical opaque regions must not send duplicate wl_surface.set_opaque_region requests"
    );

    surface.set_opaque_region(None);
    surface.set_opaque_region(Some(vec![(0, 0, 0, 10)]));
    display.flush();
    display.roundtrip();
    assert_eq!(
        std::mem::take(&mut *stub.opaque_regions.lock().expect("opaque")),
        vec![None],
        "clearing or passing empty rects must send wl_surface.set_opaque_region(None) once"
    );

    drop((surface, display));
    stub.join();
}
