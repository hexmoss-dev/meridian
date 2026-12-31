//! Decoding on a V4L2 memory-to-memory decoder, as many Arm chips have: the
//! kernel's stateful interface, which parses the stream by itself.

#![expect(
    unsafe_code,
    reason = "V4L2 is ioctls on structures laid out by the kernel, and mapped memory"
)]

use std::{
    fs::{self, File},
    io,
    mem::offset_of,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    ptr,
};

use rustix::{event::PollFlags, ioctl::opcode};

use crate::{
    gpu::{ColorEncoding, Planes},
    nal::Codec,
};

use super::{DecodeBuffers, DecodeError, Decoder, Fed};

const CAPTURE: u32 = 9;
const OUTPUT: u32 = 10;
const MEMORY_MMAP: u32 = 1;
const FIELD_NONE: u32 = 1;
const CAP_M2M_MPLANE: u32 = 0x0000_4000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const EVENT_SOURCE_CHANGE: u32 = 5;
const CID_MIN_BUFFERS_FOR_CAPTURE: u32 = 0x0098_0927;
const SEL_TGT_COMPOSE: u32 = 0x0100;
const DEC_CMD_STOP: u32 = 1;
const HEVC: u32 = u32::from_le_bytes(*b"HEVC");
const H264: u32 = u32::from_le_bytes(*b"H264");
const NV12: u32 = u32::from_le_bytes(*b"NV12");
const MOD_LINEAR: u64 = 0;
const OUTPUT_BUFFERS: u32 = 4;
// Stateful decoders allocate a small ring of bitstream buffers; cap kernel-granted counts.
const MAX_OUTPUT_BUFFERS: u32 = 32;
// V4L2_BUF_FLAG_LAST signals the final buffer of a stateful decoder drain.
const BUF_FLAG_LAST: u32 = 0x0010_0000;
// Cap consecutive zero-byte capture dequeues per `take()` if a driver omits BUF_FLAG_LAST.
const MAX_ZERO_BYTE_REQUEUES: usize = 32;
const SPARE_CAPTURE_BUFFERS: u32 = 3;
// V4L2 VIDEO_MAX_FRAME is 32; 64 gives driver headroom without unbounded allocations.
const MAX_CAPTURE_BUFFERS: u32 = 64;
const MIN_PICTURE_BYTES: u32 = 4 << 20;

#[repr(C)]
#[derive(Clone, Copy)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FormatDescription {
    index: u32,
    kind: u32,
    flags: u32,
    description: [u8; 32],
    pixel_format: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PlaneFormat {
    size_image: u32,
    bytes_per_line: u32,
    reserved: [u16; 6],
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Format {
    kind: u32,
    padding: u32,
    width: u32,
    height: u32,
    pixel_format: u32,
    field: u32,
    colorspace: u32,
    plane_format: [PlaneFormat; 8],
    plane_count: u8,
    flags: u8,
    encoding: u8,
    quantization: u8,
    transfer: u8,
    reserved: [u8; 7],
    rest: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RequestBuffers {
    count: u32,
    kind: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BufferPlane {
    bytes_used: u32,
    length: u32,
    memory_offset: u64,
    data_offset: u32,
    reserved: [u32; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Buffer {
    index: u32,
    kind: u32,
    bytes_used: u32,
    flags: u32,
    field: u32,
    seconds: i64,
    microseconds: i64,
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    planes: *mut BufferPlane,
    length: u32,
    reserved: u32,
    request_fd: i32,
    padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ExportBuffer {
    kind: u32,
    index: u32,
    plane: u32,
    flags: u32,
    fd: i32,
    reserved: [u32; 11],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventSubscription {
    kind: u32,
    id: u32,
    flags: u32,
    reserved: [u32; 5],
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Event {
    kind: u32,
    padding: u32,
    data: [u8; 64],
    pending: u32,
    sequence: u32,
    seconds: i64,
    nanoseconds: i64,
    id: u32,
    reserved: [u32; 8],
    tail: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Control {
    id: u32,
    value: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Selection {
    kind: u32,
    target: u32,
    flags: u32,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    reserved: [u32; 9],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DecoderCmd {
    cmd: u32,
    flags: u32,
    raw: [u32; 16],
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
const QUERYBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 9));
const QBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 15));
const EXPBUF: libc::Ioctl = request(opcode::read_write::<ExportBuffer>(b'V', 16));
const DQBUF: libc::Ioctl = request(opcode::read_write::<Buffer>(b'V', 17));
const STREAMON: libc::Ioctl = request(opcode::write::<i32>(b'V', 18));
const STREAMOFF: libc::Ioctl = request(opcode::write::<i32>(b'V', 19));
const G_CTRL: libc::Ioctl = request(opcode::read_write::<Control>(b'V', 27));
const DQEVENT: libc::Ioctl = request(opcode::read::<Event>(b'V', 89));
const SUBSCRIBE_EVENT: libc::Ioctl = request(opcode::write::<EventSubscription>(b'V', 90));
const G_SELECTION: libc::Ioctl = request(opcode::read_write::<Selection>(b'V', 94));
const DECODER_CMD: libc::Ioctl = request(opcode::read_write::<DecoderCmd>(b'V', 96));

fn zeroed<T>() -> T {
    // SAFETY: only used for the plain structures above, of integers and a
    // pointer, for all of which zero is a value.
    unsafe { std::mem::zeroed() }
}

/// # Safety
/// `request` is the ioctl whose argument `T` is.
unsafe fn ioctl<T>(file: &File, request: libc::Ioctl, argument: &mut T) -> io::Result<()> {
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
        $(fn $name(file: &File, argument: &mut $argument) -> io::Result<()> {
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

fn buffer_call(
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

fn lists(file: &File, kind: u32, wanted: u32) -> bool {
    (0..)
        .map_while(|index| {
            let mut description = FormatDescription {
                index,
                kind,
                ..zeroed()
            };
            enum_format(file, &mut description)
                .ok()
                .map(|()| description.pixel_format)
        })
        .any(|format| format == wanted)
}

fn fourcc(codec: Codec) -> u32 {
    match codec {
        Codec::H265 => HEVC,
        Codec::H264 => H264,
    }
}

fn open_decoder(path: &Path, codec: Codec) -> Option<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let mut capability: Capability = zeroed();
    query_cap(&file, &mut capability).ok()?;
    let caps = if capability.capabilities & CAP_DEVICE_CAPS != 0 {
        capability.device_caps
    } else {
        capability.capabilities
    };
    (caps & CAP_M2M_MPLANE != 0
        && lists(&file, OUTPUT, fourcc(codec))
        && lists(&file, CAPTURE, NV12))
    .then_some(file)
}

struct Mapped {
    at: *mut u8,
    length: usize,
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: mapped by `map_output` with this length, and nothing holds
        // a reference into it past a call.
        unsafe { libc::munmap(self.at.cast(), self.length) };
    }
}

pub struct V4l2 {
    path: PathBuf,
    output: Vec<Mapped>,
    output_free: Vec<u32>,
    capture: Vec<Planes>,
    capture_on: bool,
    fed: u64,
    // Declared last so mapped input buffers and exported capture dmabufs drop
    // before the V4L2 device descriptor closes.
    file: File,
}

impl V4l2 {
    /// Whether any V4L2 device here decodes `codec` into NV12.
    pub fn supports(codec: Codec) -> bool {
        let Ok(entries) = fs::read_dir("/dev") else {
            return false;
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("video"))
            })
            .any(|path| open_decoder(&path, codec).is_some())
    }

    /// The first decoder of `codec` into NV12 among the video devices, ready
    /// for pictures as large as `(width, height)` of at most `largest` bytes.
    ///
    /// # Errors
    /// When there is none, or it fails.
    pub fn open(codec: Codec, size: (u32, u32), largest: usize) -> Result<Self, DecodeError> {
        let mut paths: Vec<PathBuf> = fs::read_dir("/dev")
            .map_err(|_| DecodeError::NoDecoder)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("video"))
            })
            .collect();
        paths.sort();
        let (file, path) = paths
            .into_iter()
            .find_map(|path| open_decoder(&path, codec).map(|file| (file, path)))
            .ok_or(DecodeError::NoDecoder)?;
        let mut decoder = Self {
            file,
            path,
            output: Vec::new(),
            output_free: Vec::new(),
            capture: Vec::new(),
            capture_on: false,
            fed: 0,
        };
        decoder.start_output(codec, size, largest)?;
        tracing::info!("decoding {codec:?} on {}", decoder.path.display());
        Ok(decoder)
    }

    fn failed(&self, what: &'static str) -> impl Fn(io::Error) -> DecodeError {
        let device = self.path.display().to_string();
        move |error| DecodeError::Device {
            what,
            device: device.clone(),
            error,
        }
    }

    fn start_output(
        &mut self,
        codec: Codec,
        (width, height): (u32, u32),
        largest: usize,
    ) -> Result<(), DecodeError> {
        let mut format = Format {
            kind: OUTPUT,
            width,
            height,
            pixel_format: fourcc(codec),
            field: FIELD_NONE,
            plane_count: 1,
            ..zeroed()
        };
        format.plane_format[0].size_image = u32::try_from(largest)
            .unwrap_or(u32::MAX)
            .max(MIN_PICTURE_BYTES);
        set_format(&self.file, &mut format).map_err(self.failed("setting what is decoded"))?;
        if !v4l2_size_accepted((width, height), (format.width, format.height)) {
            return Err(DecodeError::NoDecoder);
        }
        let mut asked = RequestBuffers {
            count: OUTPUT_BUFFERS,
            kind: OUTPUT,
            memory: MEMORY_MMAP,
            ..zeroed()
        };
        request_buffers(&self.file, &mut asked).map_err(self.failed("asking for input buffers"))?;
        let count =
            validated_output_count(asked.count).map_err(self.failed("asking for input buffers"))?;
        for index in 0..count {
            let mut planes = [zeroed(); 8];
            let mut buffer = Buffer {
                index,
                kind: OUTPUT,
                memory: MEMORY_MMAP,
                ..zeroed()
            };
            buffer_call(&self.file, QUERYBUF, &mut buffer, &mut planes)
                .map_err(self.failed("asking of an input buffer"))?;
            let length = validated_output_plane_length(planes[0].length)
                .map_err(self.failed("mapping an input buffer"))?;
            // SAFETY: mapping what the kernel just said the file holds at this
            // offset; the file outlives the mapping, as the struct's fields
            // drop in order and the kernel keeps the buffer while it is mapped.
            let at = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    length,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    self.file.as_raw_fd(),
                    libc::off_t::try_from(planes[0].memory_offset).unwrap_or(libc::off_t::MAX),
                )
            };
            if at == libc::MAP_FAILED {
                return Err(self.failed("mapping an input buffer")(
                    io::Error::last_os_error(),
                ));
            }
            self.output.push(Mapped {
                at: at.cast(),
                length,
            });
            self.output_free.push(index);
        }
        let mut subscription = EventSubscription {
            kind: EVENT_SOURCE_CHANGE,
            ..zeroed()
        };
        subscribe_event(&self.file, &mut subscription)
            .map_err(self.failed("asking to hear of the stream's size"))?;
        let mut kind = OUTPUT.cast_signed();
        stream_on(&self.file, &mut kind).map_err(self.failed("starting input"))?;
        Ok(())
    }

    fn reclaim_output(&mut self) -> Result<(), DecodeError> {
        loop {
            let mut planes = [zeroed(); 8];
            let mut buffer = Buffer {
                kind: OUTPUT,
                memory: MEMORY_MMAP,
                ..zeroed()
            };
            match buffer_call(&self.file, DQBUF, &mut buffer, &mut planes) {
                Ok(()) => {
                    let index = buffer.index as usize;
                    if index >= self.output.len() {
                        return Err(self.failed("taking back an input buffer")(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("V4L2 returned out-of-range output buffer index {index}"),
                        )));
                    }
                    if !push_free_output(&mut self.output_free, self.output.len(), buffer.index) {
                        tracing::warn!(
                            index = buffer.index,
                            "ignoring duplicate V4L2 output buffer index"
                        );
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                // Its queue is stopped only as it ends.
                Err(error) if error.raw_os_error() == Some(libc::EPIPE) => return Ok(()),
                Err(error) => return Err(self.failed("taking back an input buffer")(error)),
            }
        }
    }

    fn hear(&mut self) -> Result<(), DecodeError> {
        loop {
            let mut event: Event = zeroed();
            match dequeue_event(&self.file, &mut event) {
                Ok(()) if event.kind == EVENT_SOURCE_CHANGE => {
                    if self.capture_on {
                        return Err(DecodeError::SizeChanged);
                    }
                    self.start_capture()?;
                }
                Ok(()) => {}
                // No event waiting is told as this.
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Ok(()),
                Err(error) => return Err(self.failed("hearing from the decoder")(error)),
            }
        }
    }

    fn start_capture(&mut self) -> Result<(), DecodeError> {
        let mut format = Format {
            kind: CAPTURE,
            ..zeroed()
        };
        get_format(&self.file, &mut format).map_err(self.failed("asking what it decodes into"))?;
        if format.pixel_format != NV12 {
            format.pixel_format = NV12;
            set_format(&self.file, &mut format)
                .map_err(self.failed("asking it to decode into NV12"))?;
        }
        let mut shown = Selection {
            kind: CAPTURE,
            target: SEL_TGT_COMPOSE,
            ..zeroed()
        };
        let (width, height) = match get_selection(&self.file, &mut shown) {
            Ok(()) => (shown.width, shown.height),
            Err(_) => (format.width, format.height),
        };
        let mut least = Control {
            id: CID_MIN_BUFFERS_FOR_CAPTURE,
            value: 0,
        };
        get_control(&self.file, &mut least)
            .map_err(self.failed("asking how many buffers it needs"))?;
        let requested = u32::try_from(least.value.max(0))
            .unwrap_or(0)
            .saturating_add(SPARE_CAPTURE_BUFFERS);
        let requested = validate_capture_count(requested)
            .map_err(self.failed("asking for buffers to decode into"))?;
        let mut asked = RequestBuffers {
            count: requested,
            kind: CAPTURE,
            memory: MEMORY_MMAP,
            ..zeroed()
        };
        request_buffers(&self.file, &mut asked)
            .map_err(self.failed("asking for buffers to decode into"))?;
        let count = match validate_capture_count(asked.count) {
            Ok(count) => count,
            Err(error) => {
                if asked.count > 0 {
                    self.release_capture_queue();
                }
                return Err(self.failed("asking for buffers to decode into")(error));
            }
        };
        let stride = format.plane_format[0].bytes_per_line;
        let staged = stage_capture_buffers(
            count,
            |index| self.build_capture_buffer(&format, width, height, stride, index),
            || {
                let mut kind = CAPTURE.cast_signed();
                stream_on(&self.file, &mut kind).map_err(self.failed("starting to decode"))
            },
            || self.release_capture_queue(),
        )?;
        self.capture = staged;
        self.capture_on = true;
        tracing::info!("decoding {width}x{height} into {count} buffers, rows {stride} bytes apart");
        Ok(())
    }

    fn build_capture_buffer(
        &self,
        format: &Format,
        width: u32,
        height: u32,
        stride: u32,
        index: u32,
    ) -> Result<Planes, DecodeError> {
        let planes = if format.plane_count >= 2 {
            (0..2)
                .map(|plane| {
                    let plane_stride = format.plane_format[plane as usize].bytes_per_line;
                    Ok((self.export(index, plane)?, 0, plane_stride))
                })
                .collect::<Result<Vec<_>, DecodeError>>()?
        } else {
            // Chroma after luma's rows in the same memory, which the
            // decoder may round up past what shows.
            let chroma_at = stride.checked_mul(format.height).ok_or_else(|| {
                self.failed("calculating capture chroma offset")(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "capture plane offset overflow",
                ))
            })?;
            let fd = self.export(index, 0)?;
            let second = fd.try_clone().map_err(self.failed("keeping a buffer"))?;
            vec![(fd, 0, stride), (second, chroma_at, stride)]
        };
        self.queue_capture(index)?;
        Ok(Planes {
            fourcc: NV12,
            modifier: MOD_LINEAR,
            width,
            height,
            planes,
            encoding: ColorEncoding::default(),
        })
    }

    fn release_capture_queue(&self) {
        let mut release = RequestBuffers {
            count: 0,
            kind: CAPTURE,
            memory: MEMORY_MMAP,
            ..zeroed()
        };
        let _ = request_buffers(&self.file, &mut release);
    }

    fn export(&self, index: u32, plane: u32) -> Result<OwnedFd, DecodeError> {
        let mut export = ExportBuffer {
            kind: CAPTURE,
            index,
            plane,
            flags: (libc::O_CLOEXEC | libc::O_RDWR).cast_unsigned(),
            ..zeroed()
        };
        export_buffer(&self.file, &mut export).map_err(self.failed("sharing a buffer"))?;
        if export.fd < 0 {
            return Err(self.failed("sharing a buffer")(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("V4L2 EXPBUF returned negative fd {}", export.fd),
            )));
        }
        // SAFETY: `export.fd >= 0` was just verified and created for the caller.
        Ok(unsafe { OwnedFd::from_raw_fd(export.fd) })
    }

    fn queue_capture(&self, index: u32) -> Result<(), DecodeError> {
        queue_capture_fd(&self.file, &self.path, index)
    }
    fn feed_picture(&mut self, number: u64, picture: &[u8]) -> Result<Fed, DecodeError> {
        let Some(&index) = self.output_free.last() else {
            return Ok(Fed::Full);
        };
        let Some(target) = self.output.get(index as usize) else {
            return Err(self.failed("feeding a picture")(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("V4L2 output buffer index {index} out of range"),
            )));
        };
        if picture.len() > target.length {
            return Err(DecodeError::TooLarge(picture.len(), target.length));
        }
        // SAFETY: the buffer is at least this long, as just checked, and the
        // decoder is not given it until below.
        unsafe { ptr::copy_nonoverlapping(picture.as_ptr(), target.at, picture.len()) };
        let mut planes = [zeroed::<BufferPlane>(); 8];
        planes[0].bytes_used = u32::try_from(picture.len()).unwrap_or(u32::MAX);
        planes[0].length = u32::try_from(target.length).unwrap_or(u32::MAX);
        let mut buffer = Buffer {
            index,
            kind: OUTPUT,
            memory: MEMORY_MMAP,
            seconds: i64::try_from(number / 1_000_000).unwrap_or(0),
            microseconds: i64::try_from(number % 1_000_000).unwrap_or(0),
            ..zeroed()
        };
        let file = &self.file;
        buffer.planes = planes.as_mut_ptr();
        buffer.length = 1;
        // SAFETY: QBUF takes a buffer whose planes point at as many as its
        // length, alive through the call.
        unsafe { ioctl(file, QBUF, &mut buffer) }.map_err(self.failed("feeding a picture"))?;
        self.output_free.pop();
        self.fed += 1;
        Ok(Fed::Accepted)
    }
}

impl Decoder for V4l2 {
    fn ready_on(&self) -> Option<BorrowedFd<'_>> {
        Some(self.file.as_fd())
    }

    fn ready_for(&self) -> PollFlags {
        let mut flags = PollFlags::IN | PollFlags::PRI;
        if self.output_free.is_empty() {
            flags |= PollFlags::OUT;
        }
        flags
    }

    fn feed(&mut self, number: u64, picture: &[u8]) -> Result<Fed, DecodeError> {
        self.reclaim_output()?;
        self.feed_picture(number, picture)
    }

    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Dmabuf(&self.capture)
    }

    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        if self.output_free.is_empty() {
            self.reclaim_output()?;
        }
        self.hear()?;
        if !self.capture_on {
            return Ok(None);
        }
        let file = &self.file;
        let path = &self.path;
        take_capture_with(
            self.capture.len(),
            path,
            || {
                let mut planes = [zeroed(); 8];
                let mut buffer = Buffer {
                    kind: CAPTURE,
                    memory: MEMORY_MMAP,
                    ..zeroed()
                };
                buffer_call(file, DQBUF, &mut buffer, &mut planes)?;
                Ok((buffer, planes[0].bytes_used))
            },
            |index| queue_capture_fd(file, path, index),
        )
    }

    fn give_back(&mut self, buffer: usize) -> Result<(), DecodeError> {
        let Ok(index) = u32::try_from(buffer) else {
            return Err(self.failed("giving a buffer to decode into")(
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("capture buffer index {buffer} out of range"),
                ),
            ));
        };
        if buffer >= self.capture.len() {
            return Err(self.failed("giving a buffer to decode into")(
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "capture buffer index {buffer} out of range ({})",
                        self.capture.len()
                    ),
                ),
            ));
        }
        self.queue_capture(index)
    }

    fn flush(&mut self) -> Result<(), DecodeError> {
        let mut command = DecoderCmd {
            cmd: DEC_CMD_STOP,
            ..zeroed()
        };
        match decoder_cmd(&self.file, &mut command) {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::EINVAL | libc::ENOTTY | libc::EPIPE)
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(self.failed("draining the decoder")(error)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeardownStep {
    StreamOff(u32),
    ClearBuffers,
    ReleaseQueue(u32),
}

fn teardown_v4l2(mut step: impl FnMut(TeardownStep)) {
    // Stop input before capture so stateful firmware finishes draining without
    // writing into a stopped capture queue, then unmap/close buffers before
    // freeing kernel queues and closing the device fd.
    for kind in [OUTPUT, CAPTURE] {
        step(TeardownStep::StreamOff(kind));
    }
    step(TeardownStep::ClearBuffers);
    for kind in [OUTPUT, CAPTURE] {
        step(TeardownStep::ReleaseQueue(kind));
    }
}

impl Drop for V4l2 {
    fn drop(&mut self) {
        teardown_v4l2(|step| match step {
            TeardownStep::StreamOff(kind) => {
                let mut kind = kind.cast_signed();
                let _ = stream_off(&self.file, &mut kind);
            }
            TeardownStep::ClearBuffers => {
                self.output.clear();
                self.capture.clear();
            }
            TeardownStep::ReleaseQueue(kind) => {
                let mut release = RequestBuffers {
                    count: 0,
                    kind,
                    memory: MEMORY_MMAP,
                    ..zeroed()
                };
                let _ = request_buffers(&self.file, &mut release);
            }
        });
    }
}

fn queue_capture_fd(file: &File, path: &Path, index: u32) -> Result<(), DecodeError> {
    let mut planes = [zeroed(); 8];
    let mut buffer = Buffer {
        index,
        kind: CAPTURE,
        memory: MEMORY_MMAP,
        ..zeroed()
    };
    buffer_call(file, QBUF, &mut buffer, &mut planes).map_err(|error| DecodeError::Device {
        what: "giving a buffer to decode into",
        device: path.display().to_string(),
        error,
    })
}

fn validated_output_count(count: u32) -> io::Result<u32> {
    if (1..=MAX_OUTPUT_BUFFERS).contains(&count) {
        Ok(count)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("output buffer count {count} out of range 1..={MAX_OUTPUT_BUFFERS}"),
        ))
    }
}

fn validated_output_plane_length(length: u32) -> io::Result<usize> {
    if length == 0 {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "zero-length output buffer",
        ))
    } else {
        Ok(length as usize)
    }
}

fn take_capture_with(
    capture_len: usize,
    path: &Path,
    mut dqbuf: impl FnMut() -> io::Result<(Buffer, u32)>,
    mut requeue: impl FnMut(u32) -> Result<(), DecodeError>,
) -> Result<Option<(usize, u64)>, DecodeError> {
    let mut zero_byte_requeues = 0usize;
    loop {
        match dqbuf() {
            Ok((buffer, bytes_used)) => {
                let slot = buffer.index as usize;
                if slot >= capture_len {
                    return Err(DecodeError::Device {
                        what: "taking a decoded picture",
                        device: path.display().to_string(),
                        error: io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("capture buffer index {slot} out of range ({capture_len})"),
                        ),
                    });
                }
                if bytes_used == 0 {
                    if buffer.flags & BUF_FLAG_LAST != 0 {
                        return Ok(None);
                    }
                    requeue(buffer.index)?;
                    zero_byte_requeues += 1;
                    if zero_byte_requeues >= MAX_ZERO_BYTE_REQUEUES {
                        return Ok(None);
                    }
                    continue;
                }
                let number = v4l2_timestamp_us(buffer.seconds, buffer.microseconds);
                return Ok(Some((slot, number)));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(error) if error.raw_os_error() == Some(libc::EPIPE) => return Ok(None),
            Err(error) => {
                return Err(DecodeError::Device {
                    what: "taking a decoded picture",
                    device: path.display().to_string(),
                    error,
                });
            }
        }
    }
}

fn v4l2_timestamp_us(seconds: i64, microseconds: i64) -> u64 {
    let seconds = u64::try_from(seconds).unwrap_or(0);
    let micros = u64::try_from(microseconds).unwrap_or(0);
    seconds.saturating_mul(1_000_000).saturating_add(micros)
}

fn v4l2_size_accepted((req_w, req_h): (u32, u32), (got_w, got_h): (u32, u32)) -> bool {
    got_w >= req_w
        && got_h >= req_h
        && got_w <= req_w.saturating_add(64)
        && got_h <= req_h.saturating_add(64)
}

fn validate_capture_count(count: u32) -> Result<u32, io::Error> {
    if count == 0 || count > MAX_CAPTURE_BUFFERS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported capture buffer count {count}"),
        ));
    }
    Ok(count)
}

fn stage_capture_buffers<T, E>(
    count: u32,
    mut build: impl FnMut(u32) -> Result<T, E>,
    start_stream: impl FnOnce() -> Result<(), E>,
    mut release_queue: impl FnMut(),
) -> Result<Vec<T>, E> {
    let mut staged = Vec::with_capacity(count as usize);
    for index in 0..count {
        match build(index) {
            Ok(entry) => staged.push(entry),
            Err(error) => {
                drop(staged);
                release_queue();
                return Err(error);
            }
        }
    }
    if let Err(error) = start_stream() {
        drop(staged);
        release_queue();
        return Err(error);
    }
    Ok(staged)
}

fn push_free_output(free: &mut Vec<u32>, output_len: usize, index: u32) -> bool {
    if usize::try_from(index).is_ok_and(|idx| idx < output_len) && !free.contains(&index) {
        free.push(index);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests;
