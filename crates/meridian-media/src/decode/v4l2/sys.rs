#![expect(
    unsafe_code,
    reason = "V4L2 is ioctls on structures laid out by the kernel"
)]

use std::{fs::File, io, mem::offset_of, os::fd::AsRawFd, ptr};

use rustix::ioctl::opcode;

pub(super) const CAPTURE: u32 = 9;
pub(super) const OUTPUT: u32 = 10;
pub(super) const MEMORY_MMAP: u32 = 1;
pub(super) const FIELD_NONE: u32 = 1;
pub(super) const CAP_M2M_MPLANE: u32 = 0x0000_4000;
pub(super) const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
pub(super) const EVENT_SOURCE_CHANGE: u32 = 5;
pub(super) const CID_MIN_BUFFERS_FOR_CAPTURE: u32 = 0x0098_0927;
pub(super) const SEL_TGT_COMPOSE: u32 = 0x0100;
pub(super) const DEC_CMD_STOP: u32 = 1;
pub(super) const HEVC: u32 = u32::from_le_bytes(*b"HEVC");
pub(super) const H264: u32 = u32::from_le_bytes(*b"H264");
pub(super) const NV12: u32 = u32::from_le_bytes(*b"NV12");
// V4L2_BUF_FLAG_LAST signals the final buffer of a stateful decoder drain.
pub(super) const BUF_FLAG_LAST: u32 = 0x0010_0000;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Capability {
    pub(super) driver: [u8; 16],
    pub(super) card: [u8; 32],
    pub(super) bus_info: [u8; 32],
    pub(super) version: u32,
    pub(super) capabilities: u32,
    pub(super) device_caps: u32,
    pub(super) reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct FormatDescription {
    pub(super) index: u32,
    pub(super) kind: u32,
    pub(super) flags: u32,
    pub(super) description: [u8; 32],
    pub(super) pixel_format: u32,
    pub(super) mbus_code: u32,
    pub(super) reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct PlaneFormat {
    pub(super) size_image: u32,
    pub(super) bytes_per_line: u32,
    pub(super) reserved: [u16; 6],
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(super) struct Format {
    pub(super) kind: u32,
    pub(super) padding: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixel_format: u32,
    pub(super) field: u32,
    pub(super) colorspace: u32,
    pub(super) plane_format: [PlaneFormat; 8],
    pub(super) plane_count: u8,
    pub(super) flags: u8,
    pub(super) encoding: u8,
    pub(super) quantization: u8,
    pub(super) transfer: u8,
    pub(super) reserved: [u8; 7],
    pub(super) rest: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct RequestBuffers {
    pub(super) count: u32,
    pub(super) kind: u32,
    pub(super) memory: u32,
    pub(super) capabilities: u32,
    pub(super) flags: u8,
    pub(super) reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BufferPlane {
    pub(super) bytes_used: u32,
    pub(super) length: u32,
    pub(super) memory_offset: u64,
    pub(super) data_offset: u32,
    pub(super) reserved: [u32; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) index: u32,
    pub(super) kind: u32,
    pub(super) bytes_used: u32,
    pub(super) flags: u32,
    pub(super) field: u32,
    pub(super) seconds: i64,
    pub(super) microseconds: i64,
    pub(super) timecode: [u32; 4],
    pub(super) sequence: u32,
    pub(super) memory: u32,
    pub(super) planes: *mut BufferPlane,
    pub(super) length: u32,
    pub(super) reserved: u32,
    pub(super) request_fd: i32,
    pub(super) padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ExportBuffer {
    pub(super) kind: u32,
    pub(super) index: u32,
    pub(super) plane: u32,
    pub(super) flags: u32,
    pub(super) fd: i32,
    pub(super) reserved: [u32; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct EventSubscription {
    pub(super) kind: u32,
    pub(super) id: u32,
    pub(super) flags: u32,
    pub(super) reserved: [u32; 5],
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(super) struct Event {
    pub(super) kind: u32,
    pub(super) padding: u32,
    pub(super) data: [u8; 64],
    pub(super) pending: u32,
    pub(super) sequence: u32,
    pub(super) seconds: i64,
    pub(super) nanoseconds: i64,
    pub(super) id: u32,
    pub(super) reserved: [u32; 8],
    pub(super) tail: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Control {
    pub(super) id: u32,
    pub(super) value: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) kind: u32,
    pub(super) target: u32,
    pub(super) flags: u32,
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) reserved: [u32; 9],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct DecoderCmd {
    pub(super) cmd: u32,
    pub(super) flags: u32,
    pub(super) raw: [u32; 16],
}

// As the kernel lays them out on 64-bit machines, the only ones with these
// decoders: its ioctl numbers are made from these sizes.
const _: () = {
    assert!(size_of::<Capability>() == 104);
    assert!(size_of::<FormatDescription>() == 64);
    assert!(size_of::<Format>() == 208);
    assert!(offset_of!(Format, width) == 8);
    assert!(offset_of!(Format, plane_format) == 28);
    assert!(offset_of!(Format, plane_count) == 188);
    assert!(offset_of!(Buffer, seconds) == 24);
    assert!(offset_of!(Buffer, sequence) == 56);
    assert!(offset_of!(Buffer, planes) == 64);
    assert!(offset_of!(Buffer, length) == 72);
    assert!(offset_of!(BufferPlane, memory_offset) == 8);
    assert!(offset_of!(BufferPlane, data_offset) == 16);
    assert!(offset_of!(Event, pending) == 72);
    assert!(offset_of!(Event, id) == 96);
    assert!(size_of::<RequestBuffers>() == 20);
    assert!(size_of::<BufferPlane>() == 64);
    assert!(size_of::<Buffer>() == 88);
    assert!(size_of::<ExportBuffer>() == 64);
    assert!(size_of::<EventSubscription>() == 32);
    assert!(size_of::<Event>() == 136);
    assert!(size_of::<Control>() == 8);
    assert!(size_of::<Selection>() == 64);
    assert!(size_of::<DecoderCmd>() == 72);
};

#[cfg_attr(
    target_env = "musl",
    expect(
        clippy::cast_possible_wrap,
        reason = "musl takes the request as an int, of which the kernel reads the 32 bits"
    )
)]
const fn request(opcode: u32) -> libc::Ioctl {
    opcode as libc::Ioctl
}

const QUERYCAP: libc::Ioctl = request(opcode::read::<Capability>(b'V', 0));
const ENUM_FMT: libc::Ioctl = request(opcode::read_write::<FormatDescription>(b'V', 2));
const G_FMT: libc::Ioctl = request(opcode::read_write::<Format>(b'V', 4));
const S_FMT: libc::Ioctl = request(opcode::read_write::<Format>(b'V', 5));
const REQBUFS: libc::Ioctl = request(opcode::read_write::<RequestBuffers>(b'V', 8));
pub(super) const QUERYBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 9));
pub(super) const QBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 15));
const EXPBUF: libc::Ioctl = request(opcode::read_write::<ExportBuffer>(b'V', 16));
pub(super) const DQBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 17));
const STREAMON: libc::Ioctl = request(opcode::write::<i32>(b'V', 18));
const STREAMOFF: libc::Ioctl = request(opcode::write::<i32>(b'V', 19));
const G_CTRL: libc::Ioctl = request(opcode::read_write::<Control>(b'V', 27));
const DQEVENT: libc::Ioctl = request(opcode::read::<Event>(b'V', 89));
const SUBSCRIBE_EVENT: libc::Ioctl = request(opcode::write::<EventSubscription>(b'V', 90));
const G_SELECTION: libc::Ioctl = request(opcode::read_write::<Selection>(b'V', 94));
const DECODER_CMD: libc::Ioctl = request(opcode::read_write::<DecoderCmd>(b'V', 96));

pub(super) fn zeroed<T>() -> T {
    // SAFETY: only used for the plain structures above, of integers and a
    // pointer, for all of which zero is a value.
    unsafe { std::mem::zeroed() }
}

/// # Safety
/// `request` is the ioctl whose argument `T` is.
pub(super) unsafe fn ioctl<T>(
    file: &File,
    request: libc::Ioctl,
    argument: &mut T,
) -> io::Result<()> {
    loop {
        // SAFETY: as the caller promises, and the file is open.
        let result = unsafe { libc::ioctl(file.as_raw_fd(), request, ptr::from_mut(argument)) };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

macro_rules! calls {
    ($($name:ident: $request:ident, $argument:ty;)*) => {
        $(pub(super) fn $name(file: &File, argument: &mut $argument) -> io::Result<()> {
            // SAFETY: the request is the one that takes this argument.
            unsafe { ioctl(file, $request, argument) }
        })*
    };
}

calls! {
    query_cap: QUERYCAP, Capability;
    enum_format: ENUM_FMT, FormatDescription;
    get_format: G_FMT, Format;
    set_format: S_FMT, Format;
    request_buffers: REQBUFS, RequestBuffers;
    export_buffer: EXPBUF, ExportBuffer;
    stream_on: STREAMON, i32;
    stream_off: STREAMOFF, i32;
    get_control: G_CTRL, Control;
    dequeue_event: DQEVENT, Event;
    subscribe_event: SUBSCRIBE_EVENT, EventSubscription;
    get_selection: G_SELECTION, Selection;
    decoder_cmd: DECODER_CMD, DecoderCmd;
}

pub(super) fn buffer_call(
    file: &File,
    request: libc::Ioctl,
    buffer: &mut Buffer,
    planes: &mut [BufferPlane; 8],
) -> io::Result<()> {
    buffer.planes = planes.as_mut_ptr();
    buffer.length = 8;
    // SAFETY: the three requests this is called with take a buffer, whose
    // planes point at room for as many as `length`, alive through the call.
    unsafe { ioctl(file, request, buffer) }
}
