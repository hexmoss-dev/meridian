use std::{
    cell::RefCell,
    io::{Read, Write},
    os::unix::net::UnixStream,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use meridian_canvas::ImageId;
use wayland_client::Proxy;
use wayland_protocols::xdg::shell::client::xdg_toplevel;

use crate::{
    display::Display,
    image::{FrameSlot, sink::FrameSlotInner},
    protocol::meridian_canvas_image_v1::MeridianCanvasImageV1,
    surface::{Showing, WindowOptions, WindowSurface},
};

const WL_COMPOSITOR_CREATE_SURFACE: u32 = 0;
const WL_SURFACE_COMMIT: u32 = 6;
const XDG_WM_BASE_GET_XDG_SURFACE: u32 = 2;
const XDG_SURFACE_GET_TOPLEVEL: u32 = 1;
const XDG_SURFACE_ACK_CONFIGURE: u32 = 4;
const CANVAS_MANAGER_GET_CANVAS: u32 = 1;
const CANVAS_PRESENT_IMAGE: u32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireEvent {
    PresentImage(u32),
    SurfaceCommit,
    AckConfigure(u32),
}

struct StubConfigure {
    width: i32,
    height: i32,
    states: Vec<xdg_toplevel::State>,
    serial: u32,
}

#[derive(Default)]
struct StubIds {
    registry: Option<u32>,
    compositor: Option<u32>,
    wm_base: Option<u32>,
    canvas_manager: Option<u32>,
    surface: Option<u32>,
    xdg_surface: Option<u32>,
    toplevel: Option<u32>,
    canvas: Option<u32>,
}

struct PresentStub {
    events: Arc<Mutex<Vec<WireEvent>>>,
    configures: mpsc::Sender<StubConfigure>,
    thread: Option<thread::JoinHandle<()>>,
}

impl PresentStub {
    fn take_events(&self) -> Vec<WireEvent> {
        std::mem::take(&mut *self.events.lock().expect("wire events"))
    }

    fn join(mut self) {
        if let Some(handle) = self.thread.take() {
            handle.join().expect("present stub server");
        }
    }
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_ne_bytes(bytes[0..4].try_into().expect("u32"))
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
    cfg: &StubConfigure,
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

fn handle_display_request(
    server: &mut UnixStream,
    opcode: u32,
    payload: &[u8],
    ids: &mut StubIds,
    cfg_rx: &mpsc::Receiver<StubConfigure>,
) {
    if opcode == 1 && payload.len() >= 4 {
        let reg = read_u32(payload);
        ids.registry = Some(reg);
        write_wl_global(server, reg, 1, "wl_compositor", 4);
        write_wl_global(server, reg, 2, "xdg_wm_base", 7);
        write_wl_global(
            server,
            reg,
            3,
            "meridian_canvas_manager_v1",
            meridian_canvas::WIRE_PROTOCOL_VERSION,
        );
        write_wl_global(server, reg, 4, "wl_seat", 5);
    } else if opcode == 0 && payload.len() >= 4 {
        if let (Some(xdg_id), Some(top_id)) = (ids.xdg_surface, ids.toplevel) {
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

fn handle_object_request(
    object: u32,
    opcode: u32,
    payload: &[u8],
    ids: &mut StubIds,
    events: &Mutex<Vec<WireEvent>>,
) {
    if Some(object) == ids.registry && opcode == 0 && payload.len() >= 8 {
        let name = read_u32(payload);
        let new_id = read_u32(&payload[payload.len() - 4..]);
        match name {
            1 => ids.compositor = Some(new_id),
            2 => ids.wm_base = Some(new_id),
            3 => ids.canvas_manager = Some(new_id),
            _ => {}
        }
    } else if Some(object) == ids.compositor
        && opcode == WL_COMPOSITOR_CREATE_SURFACE
        && payload.len() >= 4
    {
        ids.surface = Some(read_u32(payload));
    } else if Some(object) == ids.wm_base
        && opcode == XDG_WM_BASE_GET_XDG_SURFACE
        && payload.len() >= 4
    {
        ids.xdg_surface = Some(read_u32(payload));
    } else if Some(object) == ids.xdg_surface
        && opcode == XDG_SURFACE_GET_TOPLEVEL
        && payload.len() >= 4
    {
        ids.toplevel = Some(read_u32(payload));
    } else if Some(object) == ids.canvas_manager
        && opcode == CANVAS_MANAGER_GET_CANVAS
        && payload.len() >= 4
    {
        ids.canvas = Some(read_u32(payload));
    } else if Some(object) == ids.surface && opcode == WL_SURFACE_COMMIT {
        events
            .lock()
            .expect("events")
            .push(WireEvent::SurfaceCommit);
    } else if Some(object) == ids.xdg_surface
        && opcode == XDG_SURFACE_ACK_CONFIGURE
        && payload.len() >= 4
    {
        events
            .lock()
            .expect("events")
            .push(WireEvent::AckConfigure(read_u32(payload)));
    } else if Some(object) == ids.canvas && opcode == CANVAS_PRESENT_IMAGE && payload.len() >= 8 {
        events
            .lock()
            .expect("events")
            .push(WireEvent::PresentImage(read_u32(&payload[4..8])));
    }
}

fn spawn_present_stub() -> (UnixStream, PresentStub) {
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let events = Arc::new(Mutex::new(Vec::<WireEvent>::new()));
    let recorded = Arc::clone(&events);
    let (cfg_tx, cfg_rx) = mpsc::channel::<StubConfigure>();
    let thread = thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut ids = StubIds::default();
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
                handle_display_request(&mut server, opcode, &payload, &mut ids, &cfg_rx);
            } else {
                handle_object_request(object, opcode, &payload, &mut ids, &recorded);
            }
        }
    });
    (
        client,
        PresentStub {
            events,
            configures: cfg_tx,
            thread: Some(thread),
        },
    )
}

fn test_slot(display: &Display, id: u32) -> FrameSlot {
    FrameSlot(FrameSlotInner::Compositor {
        id: ImageId(id),
        size: (64, 64),
        object: MeridianCanvasImageV1::inert(display.connection().backend().downgrade()),
        buffer: None,
        release: Rc::new(RefCell::new(None)),
        display: Weak::new(),
    })
}

fn send_configure(
    stub: &PresentStub,
    display: &Display,
    serial: u32,
    size: (i32, i32),
    states: Vec<xdg_toplevel::State>,
) {
    stub.configures
        .send(StubConfigure {
            width: size.0,
            height: size.1,
            states,
            serial,
        })
        .expect("send configure");
    display.roundtrip();
}

fn count_presents_and_commits(events: &[WireEvent]) -> (usize, usize) {
    let presents = events
        .iter()
        .filter(|event| matches!(event, WireEvent::PresentImage(1)))
        .count();
    let commits = events
        .iter()
        .filter(|event| matches!(event, WireEvent::SurfaceCommit))
        .count();
    (presents, commits)
}

#[test]
fn v9_present_batches_into_pending_configure_and_uncommitted_state_but_commits_when_clean() {
    let _loop = meridian_loop::Loop::new().expect("event loop");
    let (client, stub) = spawn_present_stub();
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(
        &display,
        &WindowOptions::new().title("Video").size(640, 360),
        (320, 180),
        (0, 0),
        None,
    );
    let sink = display.frame_sink();
    sink.attach_surface(&window.wl_surface().id());
    let slot = test_slot(&display, 1);

    send_configure(
        &stub,
        &display,
        1,
        (640, 360),
        vec![xdg_toplevel::State::Activated],
    );
    window.edit(&[]);
    display.roundtrip();

    // Clean surface commits immediately.
    stub.take_events();
    sink.present(&slot, &[], None, None)
        .expect("initial clean present");
    display.roundtrip();
    assert_eq!(count_presents_and_commits(&stub.take_events()), (1, 1));

    // Pending interactive resize configure stages present_image without wl_surface.commit.
    send_configure(
        &stub,
        &display,
        2,
        (720, 360),
        vec![
            xdg_toplevel::State::Activated,
            xdg_toplevel::State::Resizing,
        ],
    );
    stub.take_events();
    sink.present(&slot, &[], None, None)
        .expect("present during resize configure");
    display.roundtrip();
    assert_eq!(
        count_presents_and_commits(&stub.take_events()),
        (1, 0),
        "interactive resize configure must batch present_image into layout commit"
    );
    window.edit(&[]);
    display.roundtrip();
    let batched = stub.take_events();
    assert!(batched.contains(&WireEvent::AckConfigure(2)));
    assert_eq!(count_presents_and_commits(&batched), (0, 1));

    // Pending uncommitted window limits also defer wl_surface.commit.
    window.set_limits((400, 200), (0, 0));
    stub.take_events();
    sink.present(&slot, &[], None, None)
        .expect("present with uncommitted state");
    display.roundtrip();
    assert_eq!(
        count_presents_and_commits(&stub.take_events()),
        (1, 0),
        "uncommitted window state must defer video wl_surface.commit"
    );
    window.edit(&[]);
    display.roundtrip();
    assert_eq!(count_presents_and_commits(&stub.take_events()), (0, 1));

    // Once clean again, video frames commit immediately.
    sink.present(&slot, &[], None, None)
        .expect("clean present after commit");
    display.roundtrip();
    assert_eq!(count_presents_and_commits(&stub.take_events()), (1, 1));

    drop((slot, sink, window, display));
    stub.join();
}
