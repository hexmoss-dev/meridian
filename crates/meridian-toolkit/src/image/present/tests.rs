use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::{Read, Write},
    os::unix::net::UnixStream,
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use meridian_canvas::ImageId;
use wayland_client::{Proxy, protocol::wl_shm};
use wayland_protocols::xdg::shell::client::xdg_toplevel;

use crate::{
    display::Display,
    image::{FrameSink, FrameSlot, sink::FrameSlotInner},
    protocol::meridian_canvas_image_v1::MeridianCanvasImageV1,
    surface::{Showing, WindowOptions, WindowSurface},
};

const WL_COMPOSITOR_CREATE_SURFACE: u32 = 0;
const WL_SHM_CREATE_POOL: u32 = 0;
const WL_SHM_POOL_CREATE_BUFFER: u32 = 0;
const WL_SHM_POOL_DESTROY: u32 = 1;
const WL_BUFFER_DESTROY: u32 = 0;
const WL_BUFFER_EVT_RELEASE: u32 = 0;
const WL_SURFACE_COMMIT: u32 = 6;
const XDG_WM_BASE_GET_XDG_SURFACE: u32 = 2;
const XDG_SURFACE_GET_TOPLEVEL: u32 = 1;
const XDG_SURFACE_ACK_CONFIGURE: u32 = 4;
const CANVAS_MANAGER_GET_CANVAS: u32 = 1;
const CANVAS_MANAGER_CREATE_IMAGE: u32 = 3;
const CANVAS_MANAGER_CREATE_IMAGE_SLOT: u32 = 6;
const CANVAS_IMAGE_DESTROY: u32 = 0;
const CANVAS_DAMAGE_IMAGE: u32 = 6;
const CANVAS_PRESENT_IMAGE: u32 = 7;
const CANVAS_UPLOAD_IMAGE_SLOT: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireEvent {
    PresentImage(u32),
    UploadImageSlot {
        slot: u32,
        buffer: u32,
    },
    DamageImage {
        slot: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    SurfaceCommit,
    AckConfigure(u32),
    CreateShmPool(i32),
    CreateShmBuffer {
        id: u32,
        format: u32,
    },
    CreateImage {
        handle: u32,
        buffer: u32,
    },
    CreateImageSlot(u32),
    DestroyImage(u32),
    DestroyBuffer(u32),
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
    shm: Option<u32>,
    shm_pools: HashSet<u32>,
    shm_buffers: HashSet<u32>,
    image_objects: HashMap<u32, u32>,
    surface: Option<u32>,
    xdg_surface: Option<u32>,
    toplevel: Option<u32>,
    canvas: Option<u32>,
}

struct PresentStub {
    events: Arc<Mutex<Vec<WireEvent>>>,
    configures: mpsc::Sender<StubConfigure>,
    releases: mpsc::Sender<u32>,
    thread: Option<thread::JoinHandle<()>>,
}

impl PresentStub {
    fn take_events(&self) -> Vec<WireEvent> {
        std::mem::take(&mut *self.events.lock().expect("wire events"))
    }

    fn release_buffer(&self, buffer_id: u32) {
        self.releases.send(buffer_id).expect("send buffer release");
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
    canvas_version: u32,
    ids: &mut StubIds,
    cfg_rx: &mpsc::Receiver<StubConfigure>,
    rel_rx: &mpsc::Receiver<u32>,
) {
    if opcode == 1 && payload.len() >= 4 {
        let reg = read_u32(payload);
        ids.registry = Some(reg);
        write_wl_global(server, reg, 1, "wl_compositor", 4);
        write_wl_global(server, reg, 2, "xdg_wm_base", 7);
        write_wl_global(server, reg, 3, "meridian_canvas_manager_v1", canvas_version);
        write_wl_global(server, reg, 4, "wl_seat", 5);
        write_wl_global(server, reg, 5, "wl_shm", 1);
    } else if opcode == 0 && payload.len() >= 4 {
        if let (Some(xdg_id), Some(top_id)) = (ids.xdg_surface, ids.toplevel) {
            while let Ok(cfg) = cfg_rx.try_recv() {
                write_xdg_configure(server, xdg_id, top_id, &cfg);
            }
        }
        while let Ok(buffer_id) = rel_rx.try_recv() {
            let mut release = [0_u8; 8];
            release[0..4].copy_from_slice(&buffer_id.to_ne_bytes());
            release[4..8].copy_from_slice(&((8_u32 << 16) | WL_BUFFER_EVT_RELEASE).to_ne_bytes());
            let _ = server.write_all(&release);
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

fn handle_shm_request(
    object: u32,
    opcode: u32,
    payload: &[u8],
    ids: &mut StubIds,
    events: &Mutex<Vec<WireEvent>>,
) -> bool {
    if Some(object) == ids.shm && opcode == WL_SHM_CREATE_POOL && payload.len() >= 8 {
        ids.shm_pools.insert(read_u32(&payload[0..4]));
        let size = i32::from_ne_bytes(payload[4..8].try_into().expect("size"));
        events
            .lock()
            .expect("events")
            .push(WireEvent::CreateShmPool(size));
        return true;
    }
    if ids.shm_pools.contains(&object) {
        if opcode == WL_SHM_POOL_CREATE_BUFFER && payload.len() >= 24 {
            let id = read_u32(&payload[0..4]);
            ids.shm_buffers.insert(id);
            events
                .lock()
                .expect("events")
                .push(WireEvent::CreateShmBuffer {
                    id,
                    format: read_u32(&payload[20..24]),
                });
        } else if opcode == WL_SHM_POOL_DESTROY {
            ids.shm_pools.remove(&object);
        }
        return true;
    }
    if ids.shm_buffers.contains(&object) && opcode == WL_BUFFER_DESTROY {
        ids.shm_buffers.remove(&object);
        events
            .lock()
            .expect("events")
            .push(WireEvent::DestroyBuffer(object));
        return true;
    }
    false
}

fn handle_object_request(
    object: u32,
    opcode: u32,
    payload: &[u8],
    ids: &mut StubIds,
    events: &Mutex<Vec<WireEvent>>,
) {
    if handle_shm_request(object, opcode, payload, ids, events) {
        return;
    }
    if Some(object) == ids.registry && opcode == 0 && payload.len() >= 8 {
        let name = read_u32(payload);
        let new_id = read_u32(&payload[payload.len() - 4..]);
        match name {
            1 => ids.compositor = Some(new_id),
            2 => ids.wm_base = Some(new_id),
            3 => ids.canvas_manager = Some(new_id),
            5 => ids.shm = Some(new_id),
            _ => {}
        }
    } else if let Some(&handle) = ids.image_objects.get(&object)
        && opcode == CANVAS_IMAGE_DESTROY
    {
        ids.image_objects.remove(&object);
        events
            .lock()
            .expect("events")
            .push(WireEvent::DestroyImage(handle));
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
    } else if Some(object) == ids.canvas_manager {
        if opcode == CANVAS_MANAGER_GET_CANVAS && payload.len() >= 4 {
            ids.canvas = Some(read_u32(payload));
        } else if opcode == CANVAS_MANAGER_CREATE_IMAGE && payload.len() >= 12 {
            let obj_id = read_u32(&payload[0..4]);
            let handle = read_u32(&payload[4..8]);
            ids.image_objects.insert(obj_id, handle);
            events.lock().expect("events").push(WireEvent::CreateImage {
                handle,
                buffer: read_u32(&payload[8..12]),
            });
        } else if opcode == CANVAS_MANAGER_CREATE_IMAGE_SLOT && payload.len() >= 8 {
            let obj_id = read_u32(&payload[0..4]);
            let handle = read_u32(&payload[4..8]);
            ids.image_objects.insert(obj_id, handle);
            events
                .lock()
                .expect("events")
                .push(WireEvent::CreateImageSlot(handle));
        }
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
    } else if Some(object) == ids.canvas {
        if opcode == CANVAS_PRESENT_IMAGE && payload.len() >= 8 {
            events
                .lock()
                .expect("events")
                .push(WireEvent::PresentImage(read_u32(&payload[4..8])));
        } else if opcode == CANVAS_UPLOAD_IMAGE_SLOT && payload.len() >= 8 {
            events
                .lock()
                .expect("events")
                .push(WireEvent::UploadImageSlot {
                    slot: read_u32(&payload[0..4]),
                    buffer: read_u32(&payload[4..8]),
                });
        } else if opcode == CANVAS_DAMAGE_IMAGE && payload.len() >= 20 {
            events.lock().expect("events").push(WireEvent::DamageImage {
                slot: read_u32(&payload[0..4]),
                x: i32::from_ne_bytes(payload[4..8].try_into().expect("x")),
                y: i32::from_ne_bytes(payload[8..12].try_into().expect("y")),
                w: i32::from_ne_bytes(payload[12..16].try_into().expect("w")),
                h: i32::from_ne_bytes(payload[16..20].try_into().expect("h")),
            });
        }
    }
}

fn spawn_present_stub_version(canvas_version: u32) -> (UnixStream, PresentStub) {
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let events = Arc::new(Mutex::new(Vec::<WireEvent>::new()));
    let recorded = Arc::clone(&events);
    let (cfg_tx, cfg_rx) = mpsc::channel::<StubConfigure>();
    let (rel_tx, rel_rx) = mpsc::channel::<u32>();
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
                handle_display_request(
                    &mut server,
                    opcode,
                    &payload,
                    canvas_version,
                    &mut ids,
                    &cfg_rx,
                    &rel_rx,
                );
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
            releases: rel_tx,
            thread: Some(thread),
        },
    )
}

fn spawn_present_stub() -> (UnixStream, PresentStub) {
    spawn_present_stub_version(meridian_canvas::WIRE_PROTOCOL_VERSION)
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

struct ShmSlotHarness {
    main_loop: meridian_loop::Loop,
    stub: PresentStub,
    display: Display,
    window: WindowSurface,
    sink: FrameSink,
}

fn setup_shm_slot_harness(canvas_version: u32, title: &str) -> ShmSlotHarness {
    let main_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, stub) = spawn_present_stub_version(canvas_version);
    let display = Display::from_socket(client).expect("display");
    let window = WindowSurface::new(
        &display,
        &WindowOptions::new().title(title).size(640, 360),
        (320, 180),
        (0, 0),
        None,
    );
    let sink = display.frame_sink();
    sink.attach_surface(&window.wl_surface().id());
    send_configure(
        &stub,
        &display,
        1,
        (640, 360),
        vec![xdg_toplevel::State::Activated],
    );
    window.edit(&[]);
    display.roundtrip();
    stub.take_events();
    ShmSlotHarness {
        main_loop,
        stub,
        display,
        window,
        sink,
    }
}

fn make_shm_memfd(name: &str, bytes: u64) -> std::os::fd::OwnedFd {
    let memfd = rustix::fs::memfd_create(name, rustix::fs::MemfdFlags::CLOEXEC).expect("fd");
    rustix::fs::ftruncate(&memfd, bytes).expect("truncate");
    memfd
}

fn pump_until_size(harness: &mut ShmSlotHarness, size: (u32, u32)) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while harness.sink.size() != Some(size) && Instant::now() < deadline {
        harness
            .main_loop
            .turn(Some(Duration::from_millis(10)))
            .expect("loop turn");
    }
    harness.display.roundtrip();
}

#[test]
fn shm_slot_reuses_xrgb8888_buffer_falls_back_below_v20_and_waits_for_release() {
    let mut harness = setup_shm_slot_harness(19, "Video");
    let pusher = harness.sink.pusher();
    assert!(pusher.register_shm_slot(0, make_shm_memfd("shm-slot", 16 * 8 * 4), 16, 8, 64));

    let released_one = Arc::new(AtomicBool::new(false));
    let flag_one = Arc::clone(&released_one);
    assert!(pusher.present_shm_slot(0, move || {
        flag_one.store(true, Ordering::SeqCst);
    }));
    pump_until_size(&mut harness, (16, 8));

    let first_events = harness.stub.take_events();
    assert!(first_events.contains(&WireEvent::CreateShmPool(16 * 8 * 4)));
    let buffer_id = first_events
        .iter()
        .find_map(|event| match *event {
            WireEvent::CreateShmBuffer { id, format } => {
                assert_eq!(format, u32::from(wl_shm::Format::Xrgb8888));
                Some(id)
            }
            _ => None,
        })
        .expect("wl_shm_pool.create_buffer must run once with Xrgb8888");
    let created_handle = first_events
        .iter()
        .find_map(|event| match *event {
            WireEvent::CreateImage { handle, buffer } if buffer == buffer_id => Some(handle),
            _ => None,
        })
        .expect("v19 must fall back to create_image");
    assert!(first_events.contains(&WireEvent::PresentImage(created_handle)));
    assert!(first_events.contains(&WireEvent::SurfaceCommit));
    assert!(
        !released_one.load(Ordering::SeqCst),
        "slot must stay in flight until wl_buffer.release arrives"
    );

    harness.stub.release_buffer(buffer_id);
    harness.display.roundtrip();
    assert!(
        released_one.load(Ordering::SeqCst),
        "wl_buffer.release must invoke slot release callback"
    );

    let released_two = Arc::new(AtomicBool::new(false));
    let flag_two = Arc::clone(&released_two);
    assert!(pusher.present_shm_slot(0, move || {
        flag_two.store(true, Ordering::SeqCst);
    }));
    harness
        .main_loop
        .turn(Some(Duration::from_millis(20)))
        .expect("loop turn");
    harness.display.roundtrip();
    let second_events = harness.stub.take_events();
    assert!(
        !second_events.iter().any(|e| matches!(
            e,
            WireEvent::CreateShmPool(_) | WireEvent::CreateShmBuffer { .. }
        )),
        "re-presenting a registered SHM slot must reuse its wl_buffer: {second_events:?}"
    );
    assert!(
        second_events
            .iter()
            .any(|e| matches!(e, WireEvent::CreateImage { buffer, .. } if *buffer == buffer_id))
    );
    assert!(!released_two.load(Ordering::SeqCst));
    harness.stub.release_buffer(buffer_id);
    harness.display.roundtrip();
    assert!(released_two.load(Ordering::SeqCst));

    let stub = harness.stub;
    drop((pusher, harness.sink, harness.window, harness.display));
    stub.join();
}

#[test]
fn shm_slot_uses_v20_upload_image_slot_without_create_image_and_waits_for_release() {
    let mut harness = setup_shm_slot_harness(20, "Video v20");
    let pusher = harness.sink.pusher();
    assert!(pusher.register_shm_slot(0, make_shm_memfd("shm-v20", 16 * 8 * 4), 16, 8, 64));

    let released_one = Arc::new(AtomicBool::new(false));
    let flag_one = Arc::clone(&released_one);
    assert!(pusher.present_shm_slot(0, move || {
        flag_one.store(true, Ordering::SeqCst);
    }));
    pump_until_size(&mut harness, (16, 8));

    let first_events = harness.stub.take_events();
    let buffer_id = first_events
        .iter()
        .find_map(|event| match *event {
            WireEvent::CreateShmBuffer { id, format } => {
                assert_eq!(format, u32::from(wl_shm::Format::Xrgb8888));
                Some(id)
            }
            _ => None,
        })
        .expect("wl_shm_pool.create_buffer must run once with Xrgb8888");
    let slot_handle = first_events
        .iter()
        .find_map(|event| match *event {
            WireEvent::CreateImageSlot(handle) => Some(handle),
            _ => None,
        })
        .expect("v20 must create one persistent image slot");
    assert!(first_events.contains(&WireEvent::UploadImageSlot {
        slot: slot_handle,
        buffer: buffer_id,
    }));
    assert!(first_events.contains(&WireEvent::SurfaceCommit));
    assert!(
        !first_events.iter().any(|e| matches!(
            e,
            WireEvent::CreateImage { .. } | WireEvent::PresentImage(_)
        )),
        "v20 in-place SHM slot upload must not create transient images: {first_events:?}"
    );
    assert!(!released_one.load(Ordering::SeqCst));

    harness.stub.release_buffer(buffer_id);
    harness.display.roundtrip();
    assert!(released_one.load(Ordering::SeqCst));

    let released_two = Arc::new(AtomicBool::new(false));
    let flag_two = Arc::clone(&released_two);
    assert!(pusher.present_shm_slot(0, move || {
        flag_two.store(true, Ordering::SeqCst);
    }));
    harness
        .main_loop
        .turn(Some(Duration::from_millis(20)))
        .expect("loop turn");
    harness.display.roundtrip();
    let second_events = harness.stub.take_events();
    assert!(
        !second_events.iter().any(|e| matches!(
            e,
            WireEvent::CreateShmPool(_)
                | WireEvent::CreateShmBuffer { .. }
                | WireEvent::CreateImageSlot(_)
                | WireEvent::CreateImage { .. }
                | WireEvent::PresentImage(_)
        )),
        "v20 repeat present must reuse buffer and slot without allocating: {second_events:?}"
    );
    assert!(second_events.contains(&WireEvent::UploadImageSlot {
        slot: slot_handle,
        buffer: buffer_id,
    }));
    assert!(!released_two.load(Ordering::SeqCst));
    harness.stub.release_buffer(buffer_id);
    harness.display.roundtrip();
    assert!(released_two.load(Ordering::SeqCst));

    let stub = harness.stub;
    drop((pusher, harness.sink, harness.window, harness.display));
    stub.join();
}

#[test]
fn update_pixels_damaged_uses_v20_damage_image_and_upload_image_slot() {
    let harness = setup_shm_slot_harness(20, "Pixels v20");
    let damage = [crate::image::DamageRect {
        x: 2,
        y: 1,
        width: 4,
        height: 3,
    }];
    let pixels = vec![0xff_u8; 16 * 8 * 4];
    assert!(
        harness
            .sink
            .update_pixels_damaged(16, 8, 64, &pixels, &damage)
    );
    harness.display.roundtrip();
    let first_events = harness.stub.take_events();
    let slot_handle = first_events
        .iter()
        .find_map(|e| match *e {
            WireEvent::CreateImageSlot(handle) => Some(handle),
            _ => None,
        })
        .expect("v20 must create one persistent image slot");
    let staged_buf = first_events
        .iter()
        .find_map(|e| match *e {
            WireEvent::UploadImageSlot { slot, buffer } if slot == slot_handle => Some(buffer),
            _ => None,
        })
        .expect("v20 staged pixel upload must use upload_image_slot");
    assert!(
        !first_events
            .iter()
            .any(|e| matches!(e, WireEvent::CreateImage { .. }))
    );
    harness.stub.release_buffer(staged_buf);
    harness.display.roundtrip();

    assert!(
        harness
            .sink
            .update_pixels_damaged(16, 8, 64, &pixels, &damage)
    );
    harness.display.roundtrip();
    let partial_events = harness.stub.take_events();
    assert!(partial_events.contains(&WireEvent::DamageImage {
        slot: slot_handle,
        x: 2,
        y: 1,
        w: 4,
        h: 3,
    }));
    assert!(partial_events.contains(&WireEvent::UploadImageSlot {
        slot: slot_handle,
        buffer: staged_buf,
    }));

    let stub = harness.stub;
    drop((harness.sink, harness.window, harness.display));
    stub.join();
}

fn uploaded_slot_buffer(events: &[WireEvent], slot_handle: u32) -> Option<u32> {
    events.iter().find_map(|event| match *event {
        WireEvent::UploadImageSlot { slot, buffer } if slot == slot_handle => Some(buffer),
        _ => None,
    })
}

#[test]
fn shm_staging_overflow_past_two_busy_slots_keeps_compositor_slot_and_image_id() {
    let harness = setup_shm_slot_harness(20, "Overflow v20");
    let pixels = vec![0xaa_u8; 16 * 8 * 4];
    let dmg = [crate::image::DamageRect {
        x: 1,
        y: 1,
        width: 4,
        height: 4,
    }];
    let push = || {
        assert!(harness.sink.update_pixels_damaged(16, 8, 64, &pixels, &dmg));
        harness.display.roundtrip();
        harness.stub.take_events()
    };

    // Frame 1: allocates persistent slot 0 and creates compositor_slot.
    let events_1 = push();
    let initial_current = harness.sink.current().expect("active slot image");
    let slot_handle = events_1
        .iter()
        .find_map(|e| match *e {
            WireEvent::CreateImageSlot(handle) => Some(handle),
            _ => None,
        })
        .expect("v20 must create one persistent image slot");
    assert_eq!(initial_current.0, ImageId(slot_handle));
    let buf_1 = uploaded_slot_buffer(&events_1, slot_handle).expect("frame 1 upload");

    // Frames 2 and 3 (buf_1 and buf_2 still busy): use 2nd and 3rd persistent staging slots.
    for frame in 2..=3 {
        let events = push();
        assert_eq!(
            harness.sink.current(),
            Some(initial_current),
            "frame {frame}"
        );
        assert!(!events.contains(&WireEvent::DestroyImage(slot_handle)));
        assert!(uploaded_slot_buffer(&events, slot_handle).is_some());
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, WireEvent::CreateImage { .. }))
        );
    }

    // Frame 4 (all 3 persistent slots busy): overflow uploads into the existing slot
    // without tearing it down, and destroys its transient wl_buffer on release.
    let events_4 = push();
    assert_eq!(harness.sink.current(), Some(initial_current));
    assert!(!events_4.contains(&WireEvent::DestroyImage(slot_handle)));
    let overflow_buf =
        uploaded_slot_buffer(&events_4, slot_handle).expect("overflow upload into existing slot");
    harness.stub.release_buffer(overflow_buf);
    harness.display.roundtrip();
    harness.display.roundtrip();
    assert!(
        harness
            .stub
            .take_events()
            .contains(&WireEvent::DestroyBuffer(overflow_buf)),
        "transient overflow wl_buffer must be destroyed on release"
    );

    // Releasing persistent slot 0 lets frame 5 reuse buf_1 with zero new allocations.
    harness.stub.release_buffer(buf_1);
    harness.display.roundtrip();
    harness.stub.take_events();
    let events_5 = push();
    assert!(!events_5.iter().any(|e| matches!(
        e,
        WireEvent::CreateShmPool(_) | WireEvent::CreateShmBuffer { .. }
    )));
    assert_eq!(uploaded_slot_buffer(&events_5, slot_handle), Some(buf_1));

    let stub = harness.stub;
    drop((harness.sink, harness.window, harness.display));
    stub.join();
}

#[test]
fn shm_staging_overflow_on_v19_keeps_compositor_slot() {
    let pixels = vec![0xaa_u8; 16 * 8 * 4];
    let harness_v19 = setup_shm_slot_harness(19, "Overflow v19");
    assert!(
        harness_v19
            .sink
            .update_pixels_damaged(16, 8, 64, &pixels, &[])
    );
    harness_v19.display.roundtrip();
    let v19_initial = harness_v19.sink.current().expect("v19 slot image");
    let v19_slot = v19_initial.0.0;
    harness_v19.stub.take_events();
    for _ in 0..3 {
        assert!(
            harness_v19
                .sink
                .update_pixels_damaged(16, 8, 64, &pixels, &[])
        );
        harness_v19.display.roundtrip();
        let evs = harness_v19.stub.take_events();
        assert_eq!(harness_v19.sink.current(), Some(v19_initial));
        assert!(
            !evs.contains(&WireEvent::DestroyImage(v19_slot)),
            "v19 overflow must preserve compositor_slot: {evs:?}"
        );
    }
    let stub_v19 = harness_v19.stub;
    drop((harness_v19.sink, harness_v19.window, harness_v19.display));
    stub_v19.join();
}

#[test]
fn present_transform_change_wakes_display_and_steady_transform_stays_quiet() {
    use std::sync::atomic::AtomicUsize;

    use meridian_canvas::Transform;

    let harness = setup_shm_slot_harness(20, "Transform wake");
    let wakes = Arc::new(AtomicUsize::new(0));
    let on_wake = Arc::clone(&wakes);
    harness.display.on_change(move || {
        on_wake.fetch_add(1, Ordering::SeqCst);
    });
    let slot = test_slot(&harness.display, 1);

    harness
        .sink
        .present_with_transform(&slot, Transform::Normal, &[], None, None)
        .expect("initial present");
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 1);
    assert_eq!(harness.sink.transform(), Transform::Normal);

    // Repeating same slot, size, and transform must stay on the quiet fast path.
    harness
        .sink
        .present_with_transform(&slot, Transform::Normal, &[], None, None)
        .expect("steady present");
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 0);

    // Changing only per-frame transform on the same slot must wake redraw.
    harness
        .sink
        .present_with_transform(&slot, Transform::_90, &[], None, None)
        .expect("rotated present");
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 1);
    assert_eq!(harness.sink.transform(), Transform::_90);

    // Steady rotated frames stay quiet again.
    harness
        .sink
        .present_with_transform(&slot, Transform::_90, &[], None, None)
        .expect("steady rotated present");
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 0);

    // Pixel upload resets per-frame transform to Normal and wakes redraw.
    let pixels = vec![0x88_u8; 64 * 64 * 4];
    assert!(harness.sink.update_pixels(64, 64, 64 * 4, &pixels));
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 1);
    assert_eq!(harness.sink.transform(), Transform::Normal);

    let stub = harness.stub;
    drop((slot, harness.sink, harness.window, harness.display));
    stub.join();
}
