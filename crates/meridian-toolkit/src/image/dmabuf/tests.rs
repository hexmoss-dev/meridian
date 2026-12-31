use std::{
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use drm_fourcc::DrmFourcc;
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use std::io::IoSlice;

use super::{
    ColorEncoding, Dmabuf, DmabufPlane, OwnedDmabuf, OwnedDmabufPlane, validate_dmabuf_planes,
};
use crate::{display::Display, image::FrameError};

const DMABUF_REQ_CREATE_PARAMS: u32 = 1;
const DMABUF_REQ_GET_DEFAULT_FEEDBACK: u32 = 2;
const DMABUF_EVT_MODIFIER: u32 = 1;
const PARAMS_REQ_CREATE_IMMED: u32 = 3;
const FEEDBACK_EVT_DONE: u32 = 0;
const FEEDBACK_EVT_FORMAT_TABLE: u32 = 1;
const FEEDBACK_EVT_MAIN_DEVICE: u32 = 2;
const FEEDBACK_EVT_TRANCHE_DONE: u32 = 3;
const FEEDBACK_EVT_TRANCHE_TARGET_DEVICE: u32 = 4;
const FEEDBACK_EVT_TRANCHE_FORMATS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DmabufWireEvent {
    CreateParams,
    CreateImmed,
}

enum DmabufStubMode {
    V3Modifiers(Vec<(u32, u64)>),
    V4Feedback {
        main_device: u64,
        table: Vec<(u32, u64)>,
        tranche_indices: Vec<u16>,
    },
}

struct DmabufStub {
    events: Arc<Mutex<Vec<DmabufWireEvent>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl DmabufStub {
    fn take_events(&self) -> Vec<DmabufWireEvent> {
        std::mem::take(&mut *self.events.lock().expect("dmabuf wire events"))
    }

    fn join(mut self) {
        if let Some(handle) = self.thread.take() {
            handle.join().expect("dmabuf stub server");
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

fn write_sync_done(stream: &mut UnixStream, cb: u32) {
    let mut reply = Vec::with_capacity(24);
    reply.extend_from_slice(&cb.to_ne_bytes());
    reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
    reply.extend_from_slice(&0_u32.to_ne_bytes());
    reply.extend_from_slice(&1_u32.to_ne_bytes());
    reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
    reply.extend_from_slice(&cb.to_ne_bytes());
    let _ = stream.write_all(&reply);
}

fn write_array_event(stream: &mut UnixStream, object: u32, opcode: u32, data: &[u8]) {
    let padded = (data.len() + 3) & !3;
    let size = 8 + 4 + padded;
    let mut msg = Vec::with_capacity(size);
    msg.extend_from_slice(&object.to_ne_bytes());
    msg.extend_from_slice(&((u32::try_from(size).expect("size") << 16) | opcode).to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(data.len()).expect("len").to_ne_bytes());
    msg.extend_from_slice(data);
    msg.resize(msg.len() + (padded - data.len()), 0);
    let _ = stream.write_all(&msg);
}

fn send_v3_modifiers(stream: &mut UnixStream, dmabuf_id: u32, modifiers: &[(u32, u64)]) {
    for &(fourcc, modifier) in modifiers {
        let mut msg = Vec::with_capacity(20);
        msg.extend_from_slice(&dmabuf_id.to_ne_bytes());
        msg.extend_from_slice(&((20_u32 << 16) | DMABUF_EVT_MODIFIER).to_ne_bytes());
        msg.extend_from_slice(&fourcc.to_ne_bytes());
        msg.extend_from_slice(&((modifier >> 32) as u32).to_ne_bytes());
        msg.extend_from_slice(&(modifier as u32).to_ne_bytes());
        let _ = stream.write_all(&msg);
    }
}

fn send_v4_feedback(
    stream: &mut UnixStream,
    feedback_id: u32,
    main_device: u64,
    table: &[(u32, u64)],
    tranche_indices: &[u16],
) {
    let mut bytes = Vec::with_capacity(table.len() * 16);
    for &(fourcc, modifier) in table {
        bytes.extend_from_slice(&fourcc.to_ne_bytes());
        bytes.extend_from_slice(&0_u32.to_ne_bytes());
        bytes.extend_from_slice(&modifier.to_ne_bytes());
    }
    let fd = rustix::fs::memfd_create("fmt-table", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    let mut file = std::fs::File::from(fd);
    file.write_all(&bytes).expect("write format table");

    let mut fmt_msg = [0_u8; 12];
    fmt_msg[0..4].copy_from_slice(&feedback_id.to_ne_bytes());
    fmt_msg[4..8].copy_from_slice(&((12_u32 << 16) | FEEDBACK_EVT_FORMAT_TABLE).to_ne_bytes());
    fmt_msg[8..12].copy_from_slice(&u32::try_from(bytes.len()).expect("len").to_ne_bytes());
    let fds = [file.as_fd()];
    let mut cmsg_space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut ancillary = SendAncillaryBuffer::new(&mut cmsg_space);
    assert!(ancillary.push(SendAncillaryMessage::ScmRights(&fds)));
    sendmsg(
        stream.as_fd(),
        &[IoSlice::new(&fmt_msg)],
        &mut ancillary,
        SendFlags::NOSIGNAL,
    )
    .expect("send format_table");

    write_array_event(
        stream,
        feedback_id,
        FEEDBACK_EVT_MAIN_DEVICE,
        &main_device.to_ne_bytes(),
    );
    write_array_event(
        stream,
        feedback_id,
        FEEDBACK_EVT_TRANCHE_TARGET_DEVICE,
        &main_device.to_ne_bytes(),
    );
    let mut idx_bytes = Vec::with_capacity(tranche_indices.len() * 2);
    for &idx in tranche_indices {
        idx_bytes.extend_from_slice(&idx.to_ne_bytes());
    }
    write_array_event(
        stream,
        feedback_id,
        FEEDBACK_EVT_TRANCHE_FORMATS,
        &idx_bytes,
    );

    let mut tail = Vec::with_capacity(16);
    tail.extend_from_slice(&feedback_id.to_ne_bytes());
    tail.extend_from_slice(&((8_u32 << 16) | FEEDBACK_EVT_TRANCHE_DONE).to_ne_bytes());
    tail.extend_from_slice(&feedback_id.to_ne_bytes());
    tail.extend_from_slice(&((8_u32 << 16) | FEEDBACK_EVT_DONE).to_ne_bytes());
    let _ = stream.write_all(&tail);
}

#[derive(Default)]
struct DmabufStubIds {
    registry: Option<u32>,
    dmabuf: Option<u32>,
    params: Vec<u32>,
}

fn handle_dmabuf_stub_msg(
    server: &mut UnixStream,
    object: u32,
    opcode: u32,
    payload: &[u8],
    ids: &mut DmabufStubIds,
    mode: &DmabufStubMode,
    events: &Mutex<Vec<DmabufWireEvent>>,
) {
    if object == 1 && opcode == 1 && payload.len() >= 4 {
        let reg = read_u32(payload);
        ids.registry = Some(reg);
        write_wl_global(server, reg, 1, "wl_compositor", 4);
        write_wl_global(server, reg, 2, "xdg_wm_base", 7);
        write_wl_global(server, reg, 3, "meridian_canvas_manager_v1", 19);
        let dmabuf_ver = match mode {
            DmabufStubMode::V3Modifiers(_) => 3,
            DmabufStubMode::V4Feedback { .. } => 4,
        };
        write_wl_global(server, reg, 4, "zwp_linux_dmabuf_v1", dmabuf_ver);
    } else if object == 1 && opcode == 0 && payload.len() >= 4 {
        write_sync_done(server, read_u32(payload));
    } else if Some(object) == ids.registry && opcode == 0 && payload.len() >= 8 {
        if read_u32(payload) == 4 {
            let new_id = read_u32(&payload[payload.len() - 4..]);
            ids.dmabuf = Some(new_id);
            if let DmabufStubMode::V3Modifiers(modifiers) = mode {
                send_v3_modifiers(server, new_id, modifiers);
            }
        }
    } else if Some(object) == ids.dmabuf && opcode == DMABUF_REQ_CREATE_PARAMS && payload.len() >= 4
    {
        ids.params.push(read_u32(payload));
        events
            .lock()
            .expect("events")
            .push(DmabufWireEvent::CreateParams);
    } else if Some(object) == ids.dmabuf
        && opcode == DMABUF_REQ_GET_DEFAULT_FEEDBACK
        && payload.len() >= 4
    {
        if let DmabufStubMode::V4Feedback {
            main_device,
            table,
            tranche_indices,
        } = mode
        {
            send_v4_feedback(
                server,
                read_u32(payload),
                *main_device,
                table,
                tranche_indices,
            );
        }
    } else if ids.params.contains(&object) && opcode == PARAMS_REQ_CREATE_IMMED {
        events
            .lock()
            .expect("events")
            .push(DmabufWireEvent::CreateImmed);
    }
}

fn spawn_dmabuf_stub(mode: DmabufStubMode) -> (UnixStream, DmabufStub) {
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let events = Arc::new(Mutex::new(Vec::<DmabufWireEvent>::new()));
    let recorded = Arc::clone(&events);
    let thread = thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut ids = DmabufStubIds::default();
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
            handle_dmabuf_stub_msg(
                &mut server,
                object,
                opcode,
                &payload,
                &mut ids,
                &mode,
                &recorded,
            );
        }
    });
    (
        client,
        DmabufStub {
            events,
            thread: Some(thread),
        },
    )
}

fn make_memfd() -> OwnedFd {
    rustix::fs::memfd_create("dmabuf-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd")
}

#[test]
fn dmabuf_plane_validation_enforces_bounds_and_accepts_multiplane_nv12() {
    let fd = make_memfd();
    let one = DmabufPlane {
        fd: fd.as_fd(),
        offset: 0,
        stride: 64,
    };
    let two = [
        one,
        DmabufPlane {
            fd: fd.as_fd(),
            offset: 64 * 32,
            stride: 64,
        },
    ];
    let five = [one, one, one, one, one];

    let valid = Dmabuf {
        width: 64,
        height: 32,
        fourcc: DrmFourcc::Nv12 as u32,
        modifier: 0,
        planes: &two,
        encoding: ColorEncoding::FULL_BT601,
    };
    assert!(validate_dmabuf_planes(valid).is_ok());

    let empty_planes = Dmabuf {
        planes: &[],
        ..valid
    };
    assert!(validate_dmabuf_planes(empty_planes).is_err());

    let too_many_planes = Dmabuf {
        planes: &five,
        ..valid
    };
    assert!(validate_dmabuf_planes(too_many_planes).is_err());

    let zero_size = Dmabuf { width: 0, ..valid };
    assert!(validate_dmabuf_planes(zero_size).is_err());
}

#[test]
fn dmabuf_v3_modifier_events_track_formats_and_block_unadvertised_create_immed() {
    let _loop = meridian_loop::Loop::new().expect("event loop");
    let nv12 = DrmFourcc::Nv12 as u32;
    let linear = 0_u64;
    let unadvertised = 0x0100_0000_0000_0099_u64;

    let (client, stub) = spawn_dmabuf_stub(DmabufStubMode::V3Modifiers(vec![(nv12, linear)]));
    let display = Display::from_socket(client).expect("display");
    assert!(display.supports_dmabuf_format(nv12, linear));
    assert!(!display.supports_dmabuf_format(nv12, unadvertised));

    let sink = display.frame_sink();
    let pusher = sink.pusher();
    let fd = make_memfd();
    let planes = [DmabufPlane {
        fd: fd.as_fd(),
        offset: 0,
        stride: 64,
    }];

    let unsupported = Dmabuf::new(64, 32, nv12, unadvertised, &planes);
    assert!(matches!(
        sink.import_dmabuf(unsupported),
        Err(FrameError::Unsupported(_))
    ));
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    assert!(
        display
            .image_from_dmabuf(unsupported, move || {
                flag.store(true, Ordering::SeqCst);
            })
            .is_none()
    );
    assert!(released.load(Ordering::SeqCst));
    assert!(!pusher.register_dmabuf_slot(
        0,
        OwnedDmabuf {
            width: 64,
            height: 32,
            fourcc: nv12,
            modifier: unadvertised,
            planes: vec![OwnedDmabufPlane {
                fd: make_memfd(),
                offset: 0,
                stride: 64,
            }],
            encoding: ColorEncoding::LIMITED_BT709,
        }
    ));
    display.roundtrip();
    assert!(
        stub.take_events().is_empty(),
        "unadvertised modifier must be rejected before zwp_linux_buffer_params_v1.create_immed"
    );

    let supported = Dmabuf::new(64, 32, nv12, linear, &planes);
    let slot = sink
        .import_dmabuf(supported)
        .expect("advertised modifier imports");
    display.roundtrip();
    assert_eq!(
        stub.take_events(),
        vec![DmabufWireEvent::CreateParams, DmabufWireEvent::CreateImmed]
    );

    drop((slot, pusher, sink, display));
    stub.join();
}

#[test]
fn dmabuf_v4_feedback_format_table_and_tranches_filter_supported_modifiers() {
    let _loop = meridian_loop::Loop::new().expect("event loop");
    let nv12 = DrmFourcc::Nv12 as u32;
    let argb = DrmFourcc::Argb8888 as u32;
    let tiled = 0x0100_0000_0000_0001_u64;
    let main_device = 0x0000_e280_u64;

    let (client, stub) = spawn_dmabuf_stub(DmabufStubMode::V4Feedback {
        main_device,
        table: vec![(nv12, 0), (argb, tiled)],
        tranche_indices: vec![1],
    });
    let display = Display::from_socket(client).expect("display");
    assert_eq!(display.dmabuf_main_device(), Some(main_device));
    assert!(display.supports_dmabuf_format(argb, tiled));
    assert!(
        !display.supports_dmabuf_format(nv12, 0),
        "format table entry omitted from tranches must not be treated as supported"
    );

    let sink = display.frame_sink();
    let fd = make_memfd();
    let planes = [DmabufPlane {
        fd: fd.as_fd(),
        offset: 0,
        stride: 64,
    }];
    assert!(matches!(
        sink.import_dmabuf(Dmabuf::new(64, 32, nv12, 0, &planes)),
        Err(FrameError::Unsupported(_))
    ));
    display.roundtrip();
    assert_eq!(stub.take_events(), Vec::new());

    let slot = sink
        .import_dmabuf(Dmabuf::new(64, 32, argb, tiled, &planes))
        .expect("tranche-advertised format imports");
    display.roundtrip();
    assert_eq!(
        stub.take_events(),
        vec![DmabufWireEvent::CreateParams, DmabufWireEvent::CreateImmed]
    );

    drop((slot, sink, display));
    stub.join();
}
