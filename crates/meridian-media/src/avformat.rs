//! Runtime-loaded `libavformat` fallback demuxer over a custom `AVIOContext`
//! wrapping any seekable Rust reader (`File`, `HttpReader`, or in-memory
//! buffers), with zero link-time `FFmpeg` dependency and explicit ABI gating.

#![expect(
    unsafe_code,
    reason = "libavformat is loaded dynamically through its C ABI via libloading"
)]

use std::{
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    io::{Read, Seek, SeekFrom},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    sync::OnceLock,
    time::Duration,
};

#[cfg(feature = "audio")]
use crate::avcodec::AvcodecAudio;
#[cfg(feature = "video")]
use crate::avcodec::AvcodecVideo;
use crate::{
    avcodec::{AvChannelLayout, AvCodecParametersHead, AvcodecError},
    mp4::{
        Orientation, length_prefixed_to_annex_b, orientation_from_matrix, parse_avcc, parse_hvcc,
    },
    nal::{Codec, annex_b_is_8bit_420},
};

const LIBRARIES: [&str; 4] = [
    "libavformat.so.63",
    "libavformat.so.62",
    "libavformat.so.61",
    "libavformat.so.60",
];

const AVIO_BUFFER_BYTES: usize = 32 << 10;
const MAX_PACKET_BYTES: usize = 64 << 20;
const MAX_STREAMS: usize = 256;
const AV_NOPTS_VALUE: i64 = i64::MIN;
const AV_TIME_BASE: i64 = 1_000_000;
const AVMEDIA_TYPE_VIDEO: c_int = 0;
const AVMEDIA_TYPE_AUDIO: c_int = 1;
const AV_PKT_FLAG_KEY: c_int = 0x0001;
const AV_DISPOSITION_ATTACHED_PIC: c_int = 0x0400;
const AV_PKT_DATA_DISPLAYMATRIX: c_int = 5;
const AVSEEK_SIZE: c_int = 0x10000;
const AVSEEK_FORCE: c_int = 0x20000;
const AVSEEK_FLAG_BACKWARD: c_int = 1;
const AVERROR_EOF: c_int =
    -((b'E' as c_int) | ((b'O' as c_int) << 8) | ((b'F' as c_int) << 16) | ((b' ' as c_int) << 24));

#[derive(Debug, Clone, thiserror::Error)]
pub enum AvformatError {
    #[error("libavformat is unavailable: {0}")]
    Unavailable(String),
    #[error("libavformat {what} failed (code {code})")]
    Call { what: &'static str, code: c_int },
    #[error("container has no playable video stream")]
    NoVideoTrack,
    #[error("container has no playable audio stream")]
    NoAudioTrack,
    #[error("container has no audio track {0}")]
    InvalidTrack(usize),
    #[error("container I/O error: {0}")]
    Io(String),
    #[error("invalid container packet: {0}")]
    InvalidPacket(&'static str),
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct AvRational {
    num: c_int,
    den: c_int,
}

/// Leading `AVFormatContext` fields, unchanged across `libavformat` 59..=63.
#[repr(C)]
struct AvFormatContextHead {
    av_class: *const c_void,
    iformat: *const c_void,
    oformat: *const c_void,
    priv_data: *mut c_void,
    pb: *mut AvIoContextHead,
    ctx_flags: c_int,
    nb_streams: c_uint,
    streams: *mut *mut c_void,
}

/// Leading `AVIOContext` fields, unchanged across `libavformat` 59..=63.
#[repr(C)]
struct AvIoContextHead {
    av_class: *const c_void,
    buffer: *mut u8,
    buffer_size: c_int,
}

/// Leading `AVStream` fields for `libavformat` 60..=63 (with `av_class`).
#[repr(C)]
struct AvStreamHead {
    av_class: *const c_void,
    index: c_int,
    id: c_int,
    codecpar: *mut AvCodecParametersHead,
    priv_data: *mut c_void,
    time_base: AvRational,
    start_time: i64,
    duration: i64,
    nb_frames: i64,
    disposition: c_int,
    discard: c_int,
    sample_aspect_ratio: AvRational,
    metadata: *mut c_void,
}

/// Leading `AVCodecParameters` including `coded_side_data` (`libavcodec` 61..=63).
#[repr(C)]
struct AvCodecParametersSideDataHead {
    head: AvCodecParametersHead,
    coded_side_data: *const AvPacketSideData,
    nb_coded_side_data: c_int,
}

#[repr(C)]
struct AvPacketSideData {
    data: *mut u8,
    size: usize,
    kind: c_int,
}

/// Leading `AVPacket` fields unchanged across `libavcodec` 60..=63.
#[repr(C)]
struct AvPacketHead {
    buf: *mut c_void,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
    stream_index: c_int,
    flags: c_int,
}

#[repr(C)]
struct AvDictionaryEntry {
    key: *mut c_char,
    value: *mut c_char,
}

#[repr(C)]
struct AvOptionHead {
    name: *const c_char,
    help: *const c_char,
    offset: c_int,
    kind: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FormatAbiLayout {
    start_time_offset: usize,
    duration_offset: usize,
    coded_side_data_at_32: bool,
}

fn format_layout_for_abi(
    avformat_major: u32,
    avcodec_major: u32,
    avutil_major: u32,
    disposition_offset: Option<c_int>,
    packetsize_offset: Option<c_int>,
) -> Result<FormatAbiLayout, AvformatError> {
    if !(60..=63).contains(&avformat_major) {
        return Err(AvformatError::Unavailable(format!(
            "unsupported libavformat ABI major {avformat_major}"
        )));
    }
    if !(60..=63).contains(&avcodec_major) {
        return Err(AvformatError::Unavailable(format!(
            "unsupported libavcodec ABI major {avcodec_major}"
        )));
    }
    if !(58..=61).contains(&avutil_major) {
        return Err(AvformatError::Unavailable(format!(
            "unsupported libavutil ABI major {avutil_major}"
        )));
    }
    if disposition_offset != Some(64) {
        return Err(AvformatError::Unavailable(format!(
            "unverified AVStream layout for lavf {avformat_major} (disposition offset {disposition_offset:?})"
        )));
    }
    let Some(pkt_off) = packetsize_offset.filter(|&off| (80..=512).contains(&off) && off % 8 == 0)
    else {
        return Err(AvformatError::Unavailable(format!(
            "unverified AVFormatContext layout (packetsize offset {packetsize_offset:?})"
        )));
    };
    let pkt_off = pkt_off as usize;
    Ok(FormatAbiLayout {
        start_time_offset: pkt_off - 24,
        duration_offset: pkt_off - 16,
        coded_side_data_at_32: avcodec_major >= 61,
    })
}

type ReadPacketFn = unsafe extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int;
type WritePacketFn = unsafe extern "C" fn(*mut c_void, *const u8, c_int) -> c_int;
type SeekFn = unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64;

struct Api {
    _lib: libloading::Library,
    avcodec_major: u32,
    layout: FormatAbiLayout,
    alloc_context: unsafe extern "C" fn() -> *mut AvFormatContextHead,
    open_input: unsafe extern "C" fn(
        *mut *mut AvFormatContextHead,
        *const c_char,
        *const c_void,
        *mut *mut c_void,
    ) -> c_int,
    close_input: unsafe extern "C" fn(*mut *mut AvFormatContextHead),
    find_stream_info: unsafe extern "C" fn(*mut AvFormatContextHead, *mut *mut c_void) -> c_int,
    find_best_stream: unsafe extern "C" fn(
        *mut AvFormatContextHead,
        c_int,
        c_int,
        c_int,
        *mut *const c_void,
        c_int,
    ) -> c_int,
    read_frame: unsafe extern "C" fn(*mut AvFormatContextHead, *mut AvPacketHead) -> c_int,
    seek_file: unsafe extern "C" fn(*mut AvFormatContextHead, c_int, i64, i64, i64, c_int) -> c_int,
    seek_frame: unsafe extern "C" fn(*mut AvFormatContextHead, c_int, i64, c_int) -> c_int,
    avio_alloc_context: unsafe extern "C" fn(
        *mut u8,
        c_int,
        c_int,
        *mut c_void,
        Option<ReadPacketFn>,
        Option<WritePacketFn>,
        Option<SeekFn>,
    ) -> *mut AvIoContextHead,
    avio_context_free: unsafe extern "C" fn(*mut *mut AvIoContextHead),
    av_malloc: unsafe extern "C" fn(usize) -> *mut c_void,
    av_freep: unsafe extern "C" fn(*mut c_void),
    packet_alloc: unsafe extern "C" fn() -> *mut AvPacketHead,
    packet_unref: unsafe extern "C" fn(*mut AvPacketHead),
    packet_free: unsafe extern "C" fn(*mut *mut AvPacketHead),
    dict_get: unsafe extern "C" fn(
        *const c_void,
        *const c_char,
        *const AvDictionaryEntry,
        c_int,
    ) -> *const AvDictionaryEntry,
    codec_get_name: unsafe extern "C" fn(c_int) -> *const c_char,
    codec_alloc_context3: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    codec_free_context: unsafe extern "C" fn(*mut *mut c_void),
    parameters_to_context: unsafe extern "C" fn(*mut c_void, *const AvCodecParametersHead) -> c_int,
    opt_get_image_size:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_int, *mut c_int) -> c_int,
    opt_get_pixel_fmt: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_int) -> c_int,
    get_pix_fmt_name: unsafe extern "C" fn(c_int) -> *const c_char,
    opt_get_int: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut i64) -> c_int,
    opt_get_chlayout:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut AvChannelLayout) -> c_int,
    channel_layout_uninit: unsafe extern "C" fn(*mut AvChannelLayout),
    packet_side_data_get: Option<
        unsafe extern "C" fn(*const AvPacketSideData, c_int, c_int) -> *const AvPacketSideData,
    >,
    stream_get_side_data:
        Option<unsafe extern "C" fn(*const c_void, c_int, *mut usize) -> *const u8>,
}

// SAFETY: `Api` holds function pointers resolved from a process-lifetime shared library.
unsafe impl Send for Api {}
// SAFETY: all resolved C entry points are safe to invoke concurrently on independent contexts.
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, AvformatError>> = OnceLock::new();

fn load_symbol<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Result<T, AvformatError> {
    // SAFETY: caller provides the exact C function pointer signature for `name`.
    let sym =
        unsafe { lib.get::<T>(name) }.map_err(|err| AvformatError::Unavailable(err.to_string()))?;
    Ok(*sym)
}

fn load_optional_symbol<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Option<T> {
    // SAFETY: caller provides the exact C function pointer signature for `name`.
    unsafe { lib.get::<T>(name) }.ok().map(|sym| *sym)
}

fn probe_abi_offsets(
    lib: &libloading::Library,
    alloc_context: unsafe extern "C" fn() -> *mut AvFormatContextHead,
) -> Result<(Option<c_int>, Option<c_int>), AvformatError> {
    let free_context: unsafe extern "C" fn(*mut AvFormatContextHead) =
        load_symbol(lib, b"avformat_free_context\0")?;
    let stream_get_class: unsafe extern "C" fn() -> *const c_void =
        load_symbol(lib, b"av_stream_get_class\0")?;
    let opt_find: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_char,
        c_int,
        c_int,
    ) -> *const AvOptionHead = load_symbol(lib, b"av_opt_find\0")?;

    // SAFETY: `av_stream_get_class` returns a static AVClass pointer; passing a pointer
    // to it with `AV_OPT_SEARCH_FAKE_OBJ` (2) is the documented way to query class options.
    let disposition_offset = unsafe {
        let mut cls = stream_get_class();
        let opt = opt_find(
            (&raw mut cls).cast(),
            c"disposition".as_ptr(),
            ptr::null(),
            0,
            2,
        );
        (!opt.is_null()).then(|| (*opt).offset)
    };
    // SAFETY: allocates a temporary AVFormatContext, queries its "packetsize" AVOption
    // offset, and immediately frees it.
    let packetsize_offset = unsafe {
        let fc = alloc_context();
        if fc.is_null() {
            return Err(AvformatError::Call {
                what: "avformat_alloc_context",
                code: -libc::ENOMEM,
            });
        }
        let opt = opt_find(fc.cast(), c"packetsize".as_ptr(), ptr::null(), 0, 0);
        let off = (!opt.is_null()).then(|| (*opt).offset);
        free_context(fc);
        off
    };
    Ok((disposition_offset, packetsize_offset))
}

type AllocContextFn = unsafe extern "C" fn() -> *mut AvFormatContextHead;

fn probe_versions_and_layout(
    lib: &libloading::Library,
) -> Result<(u32, FormatAbiLayout, AllocContextFn), AvformatError> {
    let avformat_version: unsafe extern "C" fn() -> c_uint =
        load_symbol(lib, b"avformat_version\0")?;
    let avcodec_version: unsafe extern "C" fn() -> c_uint = load_symbol(lib, b"avcodec_version\0")?;
    let avutil_version: unsafe extern "C" fn() -> c_uint = load_symbol(lib, b"avutil_version\0")?;
    // SAFETY: pure version queries.
    let (format_major, codec_major, util_major) = unsafe {
        (
            avformat_version() >> 16,
            avcodec_version() >> 16,
            avutil_version() >> 16,
        )
    };
    let alloc_context = load_symbol(lib, b"avformat_alloc_context\0")?;
    let (disp_off, pkt_off) = probe_abi_offsets(lib, alloc_context)?;
    let layout = format_layout_for_abi(format_major, codec_major, util_major, disp_off, pkt_off)?;
    Ok((codec_major, layout, alloc_context))
}

fn try_load_library(name: &str) -> Result<Api, AvformatError> {
    // SAFETY: loading a standard system shared library by pinned SONAME.
    let lib = unsafe { libloading::Library::new(name) }
        .map_err(|err| AvformatError::Unavailable(err.to_string()))?;
    let (codec_major, layout, alloc_context) = probe_versions_and_layout(&lib)?;
    Ok(Api {
        avcodec_major: codec_major,
        layout,
        alloc_context,
        open_input: load_symbol(&lib, b"avformat_open_input\0")?,
        close_input: load_symbol(&lib, b"avformat_close_input\0")?,
        find_stream_info: load_symbol(&lib, b"avformat_find_stream_info\0")?,
        find_best_stream: load_symbol(&lib, b"av_find_best_stream\0")?,
        read_frame: load_symbol(&lib, b"av_read_frame\0")?,
        seek_file: load_symbol(&lib, b"avformat_seek_file\0")?,
        seek_frame: load_symbol(&lib, b"av_seek_frame\0")?,
        avio_alloc_context: load_symbol(&lib, b"avio_alloc_context\0")?,
        avio_context_free: load_symbol(&lib, b"avio_context_free\0")?,
        av_malloc: load_symbol(&lib, b"av_malloc\0")?,
        av_freep: load_symbol(&lib, b"av_freep\0")?,
        packet_alloc: load_symbol(&lib, b"av_packet_alloc\0")?,
        packet_unref: load_symbol(&lib, b"av_packet_unref\0")?,
        packet_free: load_symbol(&lib, b"av_packet_free\0")?,
        dict_get: load_symbol(&lib, b"av_dict_get\0")?,
        codec_get_name: load_symbol(&lib, b"avcodec_get_name\0")?,
        codec_alloc_context3: load_symbol(&lib, b"avcodec_alloc_context3\0")?,
        codec_free_context: load_symbol(&lib, b"avcodec_free_context\0")?,
        parameters_to_context: load_symbol(&lib, b"avcodec_parameters_to_context\0")?,
        opt_get_image_size: load_symbol(&lib, b"av_opt_get_image_size\0")?,
        opt_get_pixel_fmt: load_symbol(&lib, b"av_opt_get_pixel_fmt\0")?,
        get_pix_fmt_name: load_symbol(&lib, b"av_get_pix_fmt_name\0")?,
        opt_get_int: load_symbol(&lib, b"av_opt_get_int\0")?,
        opt_get_chlayout: load_symbol(&lib, b"av_opt_get_chlayout\0")?,
        channel_layout_uninit: load_symbol(&lib, b"av_channel_layout_uninit\0")?,
        packet_side_data_get: load_optional_symbol(&lib, b"av_packet_side_data_get\0"),
        stream_get_side_data: load_optional_symbol(&lib, b"av_stream_get_side_data\0"),
        _lib: lib,
    })
}

fn load_api() -> Result<&'static Api, AvformatError> {
    API.get_or_init(|| {
        let mut last = AvformatError::Unavailable("no libavformat library found".to_owned());
        for name in LIBRARIES {
            match try_load_library(name) {
                Ok(api) => return Ok(api),
                Err(err) => last = err,
            }
        }
        Err(last)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether runtime-loaded `libavformat` is available with a verified ABI.
#[must_use]
pub fn available() -> bool {
    load_api().is_ok()
}

struct StreamFields {
    codecpar: *const AvCodecParametersHead,
    time_base: AvRational,
    start_time: i64,
    duration: i64,
    disposition: c_int,
    metadata: *const c_void,
}

struct ProbedCodecParams {
    width: u32,
    height: u32,
    pix_fmt_hw_nv12: Option<bool>,
    sample_rate: u32,
    channels: u8,
}

impl Default for ProbedCodecParams {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            pix_fmt_hw_nv12: None,
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

fn normalize_audio_params(rate: i64, ch_ok: c_int, nb_channels: c_int) -> (u32, u8) {
    let sample_rate = if rate <= 0 {
        48_000
    } else {
        u32::try_from(rate.clamp(8_000, 384_000)).unwrap_or(48_000)
    };
    let channels = if ch_ok < 0 || nb_channels <= 0 {
        2
    } else {
        u8::try_from(nb_channels.clamp(1, 8)).unwrap_or(2)
    };
    (sample_rate, channels)
}

impl Api {
    /// # Safety
    /// `stream` must be a valid `AVStream` belonging to an open `AVFormatContext`.
    unsafe fn read_stream(stream: *const c_void) -> StreamFields {
        // SAFETY: `AvStreamHead` layout (with `av_class`, `disposition` at 64) was verified at load.
        let s = unsafe { &*stream.cast::<AvStreamHead>() };
        StreamFields {
            codecpar: s.codecpar,
            time_base: s.time_base,
            start_time: s.start_time,
            duration: s.duration,
            disposition: s.disposition,
            metadata: s.metadata,
        }
    }

    /// # Safety
    /// `fmt_ctx` must be a valid `AVFormatContext`.
    unsafe fn format_times(&self, fmt_ctx: *const AvFormatContextHead) -> (i64, i64) {
        let base = fmt_ctx.cast::<u8>();
        // SAFETY: `start_time_offset` and `duration_offset` are derived from the live
        // `AVFormatContext` `"packetsize"` AVOption offset and are 8-byte aligned.
        unsafe {
            let start = base
                .add(self.layout.start_time_offset)
                .cast::<i64>()
                .read_unaligned();
            let dur = base
                .add(self.layout.duration_offset)
                .cast::<i64>()
                .read_unaligned();
            (start, dur)
        }
    }

    fn codec_name(&self, codec_id: c_int) -> String {
        // SAFETY: pure lookup returning a static C string or null.
        let ptr = unsafe { (self.codec_get_name)(codec_id) };
        if ptr.is_null() {
            return "unknown".to_owned();
        }
        // SAFETY: `avcodec_get_name` returns a NUL-terminated static ASCII string.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    /// # Safety
    /// `metadata` may be null or a valid `AVDictionary` pointer.
    unsafe fn dict_tag(&self, metadata: *const c_void, key: &CStr) -> Option<String> {
        if metadata.is_null() {
            return None;
        }
        // SAFETY: `key` is static NUL-terminated ASCII and `metadata` is valid.
        let entry = unsafe { (self.dict_get)(metadata, key.as_ptr(), ptr::null(), 0) };
        if entry.is_null() {
            return None;
        }
        // SAFETY: `entry` is non-null; `value` is a NUL-terminated C string when non-null.
        let val_ptr = unsafe { (*entry).value };
        if val_ptr.is_null() {
            return None;
        }
        // SAFETY: valid C string owned by the dictionary.
        let raw = unsafe { CStr::from_ptr(val_ptr) }.to_bytes();
        crate::mp4::label(raw)
    }

    /// Probes video geometry/pixel-format compatibility and audio parameters by
    /// copying `codecpar` into a temporary `AVCodecContext` and querying via `AVOptions`.
    ///
    /// # Safety
    /// `codecpar` must point to a valid `AVCodecParameters` owned by `fmt_ctx`.
    unsafe fn probe_codec_params(
        &self,
        codecpar: *const AvCodecParametersHead,
    ) -> ProbedCodecParams {
        // SAFETY: allocates a temporary AVCodecContext, copies parameters into it,
        // queries options, and frees it immediately.
        unsafe {
            let mut ctx = (self.codec_alloc_context3)(ptr::null());
            if ctx.is_null() {
                return ProbedCodecParams::default();
            }
            if (self.parameters_to_context)(ctx, codecpar) < 0 {
                (self.codec_free_context)(&raw mut ctx);
                return ProbedCodecParams::default();
            }
            let (mut w, mut h) = (0 as c_int, 0 as c_int);
            let _ =
                (self.opt_get_image_size)(ctx, c"video_size".as_ptr(), 0, &raw mut w, &raw mut h);
            let mut pix_fmt = -1 as c_int;
            let pix_ok =
                (self.opt_get_pixel_fmt)(ctx, c"pixel_format".as_ptr(), 0, &raw mut pix_fmt);
            let pix_fmt_hw_nv12 = (pix_ok >= 0 && pix_fmt >= 0).then(|| {
                let ptr = (self.get_pix_fmt_name)(pix_fmt);
                if ptr.is_null() {
                    return false;
                }
                matches!(
                    CStr::from_ptr(ptr).to_bytes(),
                    b"yuv420p" | b"yuvj420p" | b"nv12"
                )
            });
            let mut rate = 0i64;
            let _ = (self.opt_get_int)(ctx, c"ar".as_ptr(), 0, &raw mut rate);
            let mut ch = AvChannelLayout {
                order: 0,
                nb_channels: 0,
                mask: 0,
                opaque: ptr::null_mut(),
            };
            let ch_ok = (self.opt_get_chlayout)(ctx, c"ch_layout".as_ptr(), 0, &raw mut ch);
            let nb_channels = ch.nb_channels;
            if ch_ok >= 0 {
                (self.channel_layout_uninit)(&raw mut ch);
            }
            (self.codec_free_context)(&raw mut ctx);
            let (sample_rate, channels) = normalize_audio_params(rate, ch_ok, nb_channels);
            ProbedCodecParams {
                width: u32::try_from(w.max(0)).unwrap_or(0),
                height: u32::try_from(h.max(0)).unwrap_or(0),
                pix_fmt_hw_nv12,
                sample_rate,
                channels,
            }
        }
    }

    /// # Safety
    /// `stream` and `codecpar` must be valid pointers owned by `fmt_ctx`.
    unsafe fn stream_orientation(
        &self,
        stream: *const c_void,
        codecpar: *const AvCodecParametersHead,
    ) -> Orientation {
        let matrix_bytes: Option<&[u8]> = if self.layout.coded_side_data_at_32 {
            self.packet_side_data_get.and_then(|get_sd| {
                // SAFETY: `coded_side_data` and `nb_coded_side_data` live at offsets 32/40 on lavc >= 61.
                unsafe {
                    let full = &*codecpar.cast::<AvCodecParametersSideDataHead>();
                    if full.coded_side_data.is_null() || full.nb_coded_side_data <= 0 {
                        return None;
                    }
                    let sd = get_sd(
                        full.coded_side_data,
                        full.nb_coded_side_data,
                        AV_PKT_DATA_DISPLAYMATRIX,
                    );
                    if sd.is_null() || (*sd).data.is_null() || (*sd).size < 36 {
                        return None;
                    }
                    Some(slice::from_raw_parts((*sd).data.cast_const(), 36))
                }
            })
        } else {
            self.stream_get_side_data.and_then(|get_sd| {
                let mut size = 0usize;
                // SAFETY: `stream` is valid; `av_stream_get_side_data` returns a slice owned by it.
                let ptr = unsafe { get_sd(stream, AV_PKT_DATA_DISPLAYMATRIX, &raw mut size) };
                if ptr.is_null() || size < 36 {
                    None
                } else {
                    // SAFETY: `size >= 36` verified above.
                    Some(unsafe { slice::from_raw_parts(ptr, 36) })
                }
            })
        };
        let Some(bytes) = matrix_bytes else {
            return Orientation::Normal;
        };
        let mut matrix = [0i32; 9];
        for (slot, chunk) in matrix.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *slot = i32::from_ne_bytes(*chunk);
        }
        orientation_from_matrix(matrix)
    }
}

struct IoBridge<R> {
    reader: R,
    len: Option<i64>,
}

unsafe extern "C" fn io_read_packet<R: Read + Seek>(
    opaque: *mut c_void,
    buf: *mut u8,
    buf_size: c_int,
) -> c_int {
    if opaque.is_null() || buf.is_null() || buf_size <= 0 {
        return -libc::EINVAL;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opaque` points to a live `IoBridge<R>` owned by `AvformatDemuxer`,
        // and FFmpeg only calls this callback while a `&mut self` method is active.
        let bridge = unsafe { &mut *opaque.cast::<IoBridge<R>>() };
        // SAFETY: `buf` is writable for `buf_size` bytes as guaranteed by `AVIOContext`.
        let dst = unsafe { slice::from_raw_parts_mut(buf, buf_size as usize) };
        match bridge.reader.read(dst) {
            Ok(0) => AVERROR_EOF,
            Ok(n) => c_int::try_from(n).unwrap_or(buf_size),
            Err(_) => -libc::EIO,
        }
    }));
    result.unwrap_or(-libc::EIO)
}

unsafe extern "C" fn io_seek<R: Read + Seek>(
    opaque: *mut c_void,
    offset: i64,
    whence: c_int,
) -> i64 {
    if opaque.is_null() {
        return -i64::from(libc::EINVAL);
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opaque` points to a live `IoBridge<R>` owned by `AvformatDemuxer`.
        let bridge = unsafe { &mut *opaque.cast::<IoBridge<R>>() };
        if (whence & AVSEEK_SIZE) != 0 {
            return bridge.len.unwrap_or(-1);
        }
        let mode = whence & !AVSEEK_FORCE;
        let seek_from = match mode {
            libc::SEEK_SET => match u64::try_from(offset) {
                Ok(pos) => SeekFrom::Start(pos),
                Err(_) => return -i64::from(libc::EINVAL),
            },
            libc::SEEK_CUR => SeekFrom::Current(offset),
            libc::SEEK_END => SeekFrom::End(offset),
            _ => return -i64::from(libc::EINVAL),
        };
        match bridge.reader.seek(seek_from) {
            Ok(pos) => i64::try_from(pos).unwrap_or(-i64::from(libc::EIO)),
            Err(_) => -i64::from(libc::EIO),
        }
    }));
    result.unwrap_or(-i64::from(libc::EIO))
}

/// Video stream metadata discovered by [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct AvformatVideoInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub nal_codec: Option<Codec>,
    pub width: u32,
    pub height: u32,
    pub hw_nv12_compatible: bool,
    pub orientation: Orientation,
    pub nal_length_size: u8,
    pub parameter_sets_annex_b: Vec<u8>,
    pub duration: Duration,
}

/// Audio stream metadata discovered by [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct AvformatAudioInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub sample_rate: u32,
    pub channels: u8,
    pub language: Option<String>,
    pub title: Option<String>,
}

/// One compressed video or audio packet read from [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct DemuxPacket {
    pub stream_index: usize,
    pub pts: Duration,
    pub dts: Duration,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Fallback container demuxer backed by runtime-loaded `libavformat` over any
/// seekable Rust stream.
pub struct AvformatDemuxer<R: Read + Seek + Send + 'static> {
    api: &'static Api,
    fmt_ctx: *mut AvFormatContextHead,
    avio_ctx: *mut AvIoContextHead,
    packet: *mut AvPacketHead,
    io_bridge: *mut IoBridge<R>,
    video: Option<AvformatVideoInfo>,
    audio: Vec<AvformatAudioInfo>,
    stream_time_bases: Vec<AvRational>,
    origin_us: i64,
    duration: Duration,
}

// SAFETY: `AvformatDemuxer` owns its FFmpeg contexts and `IoBridge<R>` exclusively.
unsafe impl<R: Read + Seek + Send + 'static> Send for AvformatDemuxer<R> {}

impl<R: Read + Seek + Send + 'static> AvformatDemuxer<R> {
    /// Opens a container from `reader` and discovers its best video stream and
    /// all audio streams.
    ///
    /// # Errors
    /// When `libavformat` is unavailable, probing fails, or no video stream exists.
    pub fn open(reader: R) -> Result<Self, AvformatError> {
        let demuxer = Self::open_inner(reader)?;
        if demuxer.video.is_none() {
            return Err(AvformatError::NoVideoTrack);
        }
        Ok(demuxer)
    }

    /// Opens an audio-only (or mixed) container from `reader`, succeeding when
    /// at least one audio stream is present even without video.
    ///
    /// # Errors
    /// When `libavformat` is unavailable, probing fails, or no audio stream exists.
    pub fn open_audio_only(reader: R) -> Result<Self, AvformatError> {
        let demuxer = Self::open_inner(reader)?;
        if demuxer.audio.is_empty() {
            return Err(AvformatError::NoAudioTrack);
        }
        Ok(demuxer)
    }

    fn open_inner(mut reader: R) -> Result<Self, AvformatError> {
        let api = load_api()?;
        let len = match reader.seek(SeekFrom::End(0)) {
            Ok(pos) => i64::try_from(pos).ok(),
            Err(_) => None,
        };
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|err| AvformatError::Io(err.to_string()))?;

        let io_bridge = Box::into_raw(Box::new(IoBridge { reader, len }));
        let mut demuxer = Self {
            api,
            fmt_ctx: ptr::null_mut(),
            avio_ctx: ptr::null_mut(),
            packet: ptr::null_mut(),
            io_bridge,
            video: None,
            audio: Vec::new(),
            stream_time_bases: Vec::new(),
            origin_us: 0,
            duration: Duration::ZERO,
        };
        demuxer.attach_avio_and_probe()?;
        Ok(demuxer)
    }

    fn attach_avio_and_probe(&mut self) -> Result<(), AvformatError> {
        self.alloc_avio()?;
        self.open_and_probe()?;
        self.inspect_streams();
        Ok(())
    }

    fn alloc_avio(&mut self) -> Result<(), AvformatError> {
        let api = self.api;
        // SAFETY: allocates an FFmpeg-owned AVIO buffer, freed via avio_ctx->buffer in Drop.
        let io_buf = unsafe { (api.av_malloc)(AVIO_BUFFER_BYTES) }.cast::<u8>();
        if io_buf.is_null() {
            return Err(AvformatError::Call {
                what: "av_malloc",
                code: -libc::ENOMEM,
            });
        }
        // SAFETY: `io_buf` has `AVIO_BUFFER_BYTES` bytes; `io_bridge` outlives `avio_ctx`.
        let avio_ctx = unsafe {
            (api.avio_alloc_context)(
                io_buf,
                c_int::try_from(AVIO_BUFFER_BYTES).unwrap_or(32_768),
                0,
                self.io_bridge.cast(),
                Some(io_read_packet::<R>),
                None,
                Some(io_seek::<R>),
            )
        };
        if avio_ctx.is_null() {
            let mut raw = io_buf.cast::<c_void>();
            // SAFETY: `io_buf` was allocated with `av_malloc`.
            unsafe { (api.av_freep)((&raw mut raw).cast()) };
            return Err(AvformatError::Call {
                what: "avio_alloc_context",
                code: -libc::ENOMEM,
            });
        }
        self.avio_ctx = avio_ctx;
        Ok(())
    }

    fn open_and_probe(&mut self) -> Result<(), AvformatError> {
        let api = self.api;
        // SAFETY: allocates an empty AVFormatContext and binds our custom AVIOContext.
        let fmt_ctx = unsafe { (api.alloc_context)() };
        if fmt_ctx.is_null() {
            return Err(AvformatError::Call {
                what: "avformat_alloc_context",
                code: -libc::ENOMEM,
            });
        }
        // SAFETY: `fmt_ctx` is freshly allocated and `self.avio_ctx` is valid.
        unsafe { (*fmt_ctx).pb = self.avio_ctx };
        self.fmt_ctx = fmt_ctx;

        // SAFETY: `self.fmt_ctx` has custom `pb` attached; on failure `avformat_open_input`
        // frees `fmt_ctx` and nulls the pointer while leaving `self.avio_ctx` to `Drop`.
        let opened = unsafe {
            (api.open_input)(
                &raw mut self.fmt_ctx,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            )
        };
        if opened < 0 {
            return Err(AvformatError::Call {
                what: "avformat_open_input",
                code: opened,
            });
        }
        // SAFETY: `self.fmt_ctx` is open.
        let probed = unsafe { (api.find_stream_info)(self.fmt_ctx, ptr::null_mut()) };
        if probed < 0 {
            return Err(AvformatError::Call {
                what: "avformat_find_stream_info",
                code: probed,
            });
        }
        // SAFETY: allocates an empty AVPacket reused by `read_packet`.
        self.packet = unsafe { (api.packet_alloc)() };
        if self.packet.is_null() {
            return Err(AvformatError::Call {
                what: "av_packet_alloc",
                code: -libc::ENOMEM,
            });
        }
        Ok(())
    }

    fn inspect_streams(&mut self) {
        let api = self.api;
        // SAFETY: `self.fmt_ctx` is open and probed.
        let (nb_streams, streams_ptr, fmt_start, fmt_dur) = unsafe {
            let head = &*self.fmt_ctx;
            let (st, dur) = api.format_times(self.fmt_ctx);
            (head.nb_streams as usize, head.streams, st, dur)
        };
        let count = nb_streams.min(MAX_STREAMS);
        if streams_ptr.is_null() || count == 0 {
            return;
        }
        let mut best_dur = if fmt_dur > 0 && fmt_dur != AV_NOPTS_VALUE {
            Duration::from_micros(fmt_dur.cast_unsigned())
        } else {
            Duration::ZERO
        };
        // SAFETY: `streams_ptr` has `nb_streams` elements owned by `self.fmt_ctx`.
        let streams = unsafe { slice::from_raw_parts(streams_ptr, count) };
        let best_video = self.pick_best_video_index(streams);
        self.stream_time_bases.reserve(count);
        let mut stream_starts = Vec::with_capacity(count);
        for (idx, &stream) in streams.iter().enumerate() {
            stream_starts.push(self.inspect_single_stream(idx, stream, best_video, &mut best_dur));
        }
        self.origin_us = resolve_origin_us(fmt_start, &stream_starts);
        self.duration = best_dur;
        if let Some(video) = &mut self.video
            && video.duration.is_zero()
        {
            video.duration = best_dur;
        }
    }

    fn inspect_single_stream(
        &mut self,
        idx: usize,
        stream: *mut c_void,
        best_video: Option<usize>,
        best_dur: &mut Duration,
    ) -> Option<i64> {
        if stream.is_null() {
            self.stream_time_bases.push(AvRational { num: 1, den: 1 });
            return None;
        }
        // SAFETY: `stream` is non-null and owned by `self.fmt_ctx`.
        let fields = unsafe { Api::read_stream(stream) };
        self.stream_time_bases.push(fields.time_base);
        if let Some(dur) = rescale_duration(fields.duration, fields.time_base) {
            *best_dur = (*best_dur).max(dur);
        }
        if fields.codecpar.is_null() || (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) != 0 {
            return None;
        }
        // SAFETY: `fields.codecpar` is non-null.
        let par = unsafe { &*fields.codecpar };
        if Some(idx) == best_video && par.codec_type == AVMEDIA_TYPE_VIDEO {
            self.video = Some(self.build_video_info(idx, stream, &fields, par, *best_dur));
        } else if par.codec_type == AVMEDIA_TYPE_AUDIO {
            self.audio.push(self.build_audio_info(idx, &fields, par));
        }
        rescale_to_us(fields.start_time, fields.time_base)
    }

    fn pick_best_video_index(&self, streams: &[*mut c_void]) -> Option<usize> {
        // SAFETY: `self.fmt_ctx` is open.
        let best = unsafe {
            (self.api.find_best_stream)(
                self.fmt_ctx,
                AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            )
        };
        if let Ok(idx) = usize::try_from(best)
            && let Some(&stream) = streams.get(idx)
            && !stream.is_null()
        {
            // SAFETY: `stream` is valid.
            let fields = unsafe { Api::read_stream(stream) };
            if (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) == 0 {
                return Some(idx);
            }
        }
        streams.iter().enumerate().find_map(|(idx, &stream)| {
            if stream.is_null() {
                return None;
            }
            // SAFETY: `stream` is valid.
            let fields = unsafe { Api::read_stream(stream) };
            if fields.codecpar.is_null() || (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) != 0
            {
                return None;
            }
            // SAFETY: `fields.codecpar` is valid.
            let par = unsafe { &*fields.codecpar };
            (par.codec_type == AVMEDIA_TYPE_VIDEO).then_some(idx)
        })
    }

    fn build_video_info(
        &self,
        stream_index: usize,
        stream: *const c_void,
        fields: &StreamFields,
        par: &AvCodecParametersHead,
        fallback_dur: Duration,
    ) -> AvformatVideoInfo {
        let codec_name = self.api.codec_name(par.codec_id);
        let nal_codec = match codec_name.as_str() {
            "h264" => Some(Codec::H264),
            "hevc" => Some(Codec::H265),
            _ => None,
        };
        // SAFETY: `fields.codecpar` and `stream` are valid.
        let probed = unsafe { self.api.probe_codec_params(fields.codecpar) };
        // SAFETY: `stream` and `fields.codecpar` are valid.
        let orientation = unsafe { self.api.stream_orientation(stream, fields.codecpar) };
        let extradata = extradata_slice(par);
        let (nal_length_size, parameter_sets_annex_b) = parse_nal_extradata(nal_codec, extradata);
        let sps_ok = nal_codec.and_then(|c| annex_b_is_8bit_420(c, &parameter_sets_annex_b));
        let hw_nv12_compatible = probed.pix_fmt_hw_nv12 != Some(false) && sps_ok != Some(false);
        let duration = rescale_duration(fields.duration, fields.time_base).unwrap_or(fallback_dur);
        AvformatVideoInfo {
            stream_index,
            codec_name,
            nal_codec,
            width: probed.width,
            height: probed.height,
            hw_nv12_compatible,
            orientation,
            nal_length_size,
            parameter_sets_annex_b,
            duration,
        }
    }

    fn build_audio_info(
        &self,
        stream_index: usize,
        fields: &StreamFields,
        par: &AvCodecParametersHead,
    ) -> AvformatAudioInfo {
        let codec_name = self.api.codec_name(par.codec_id);
        // SAFETY: `fields.codecpar` is valid.
        let probed = unsafe { self.api.probe_codec_params(fields.codecpar) };
        // SAFETY: `fields.metadata` is null or valid `AVDictionary`.
        let language = unsafe { self.api.dict_tag(fields.metadata, c"language") };
        // SAFETY: `fields.metadata` is null or valid `AVDictionary`.
        let title = unsafe { self.api.dict_tag(fields.metadata, c"title") };
        AvformatAudioInfo {
            stream_index,
            codec_name,
            sample_rate: probed.sample_rate,
            channels: probed.channels,
            language,
            title,
        }
    }

    /// Primary video stream metadata, if present.
    #[must_use]
    pub fn video(&self) -> Option<&AvformatVideoInfo> {
        self.video.as_ref()
    }

    /// All discovered audio streams, in container order.
    #[must_use]
    pub fn audio_tracks(&self) -> &[AvformatAudioInfo] {
        &self.audio
    }

    /// Container or longest-stream duration.
    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Shared reference to the underlying Rust stream (for example, to poll
    /// `HttpReader::buffering`).
    #[must_use]
    pub fn reader(&self) -> &R {
        // SAFETY: `self.io_bridge` is live for `&self` and no FFmpeg callback runs during `&self`.
        unsafe { &(*self.io_bridge).reader }
    }

    /// Converts a raw H.264/H.265 packet into Annex B for hardware decoders.
    ///
    /// # Errors
    /// When a length-prefixed NAL unit is truncated or malformed.
    pub fn video_packet_to_annex_b(
        &self,
        raw: &[u8],
        include_parameter_sets: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), AvformatError> {
        out.clear();
        let Some(video) = &self.video else {
            return Err(AvformatError::NoVideoTrack);
        };
        if include_parameter_sets && !video.parameter_sets_annex_b.is_empty() {
            out.extend_from_slice(&video.parameter_sets_annex_b);
        }
        if video.nal_codec.is_some() && video.nal_length_size > 0 {
            length_prefixed_to_annex_b(raw, video.nal_length_size, out)
                .map_err(|_| AvformatError::InvalidPacket("malformed length-prefixed NAL"))?;
        } else {
            out.extend_from_slice(raw);
        }
        Ok(())
    }

    /// Reads the next compressed packet from any stream, returning `Ok(None)` at EOF.
    ///
    /// # Errors
    /// When reading fails or a packet exceeds size bounds.
    pub fn read_packet(&mut self) -> Result<Option<DemuxPacket>, AvformatError> {
        // SAFETY: `self.fmt_ctx` is open and `self.packet` is owned.
        unsafe { (self.api.packet_unref)(self.packet) };
        // SAFETY: `self.fmt_ctx` is open and `self.packet` is unreferenced.
        let status = unsafe { (self.api.read_frame)(self.fmt_ctx, self.packet) };
        if status == AVERROR_EOF {
            return Ok(None);
        }
        if status < 0 {
            return Err(AvformatError::Call {
                what: "av_read_frame",
                code: status,
            });
        }
        let parsed = self.copy_current_packet();
        // SAFETY: release FFmpeg's buffer ref immediately after copying.
        unsafe { (self.api.packet_unref)(self.packet) };
        parsed.map(Some)
    }

    fn copy_current_packet(&self) -> Result<DemuxPacket, AvformatError> {
        // SAFETY: `self.packet` was just populated by `av_read_frame`.
        let pkt = unsafe { &*self.packet };
        let stream_index = usize::try_from(pkt.stream_index)
            .map_err(|_| AvformatError::InvalidPacket("negative packet stream index"))?;
        let size = usize::try_from(pkt.size)
            .ok()
            .filter(|&n| n <= MAX_PACKET_BYTES)
            .ok_or(AvformatError::InvalidPacket("packet size out of bounds"))?;
        let data = if size == 0 || pkt.data.is_null() {
            Vec::new()
        } else {
            // SAFETY: `pkt.data` points to `size` readable bytes until `av_packet_unref`.
            unsafe { slice::from_raw_parts(pkt.data.cast_const(), size) }.to_vec()
        };
        let time_base = self
            .stream_time_bases
            .get(stream_index)
            .copied()
            .unwrap_or(AvRational {
                num: 1,
                den: AV_TIME_BASE as c_int,
            });
        let raw_ts = if pkt.pts == AV_NOPTS_VALUE {
            pkt.dts
        } else {
            pkt.pts
        };
        let pts = packet_timestamp(raw_ts, time_base, self.origin_us);
        let dts = packet_timestamp(pkt.dts, time_base, self.origin_us);
        Ok(DemuxPacket {
            stream_index,
            pts,
            dts,
            keyframe: (pkt.flags & AV_PKT_FLAG_KEY) != 0,
            data,
        })
    }

    /// Seeks the container to the nearest keyframe at or before `target`.
    ///
    /// # Errors
    /// When the container or underlying reader refuses the seek.
    pub fn seek(&mut self, target: Duration) -> Result<(), AvformatError> {
        let target_us = i64::try_from(target.as_micros())
            .unwrap_or(i64::MAX)
            .saturating_add(self.origin_us);
        // SAFETY: `self.fmt_ctx` is open; stream_index -1 uses AV_TIME_BASE microseconds.
        let mut status = unsafe {
            (self.api.seek_file)(
                self.fmt_ctx,
                -1,
                i64::MIN,
                target_us,
                target_us,
                AVSEEK_FLAG_BACKWARD,
            )
        };
        if status < 0 {
            // SAFETY: fallback seek when a demuxer implements only `av_seek_frame`.
            status =
                unsafe { (self.api.seek_frame)(self.fmt_ctx, -1, target_us, AVSEEK_FLAG_BACKWARD) };
        }
        if status < 0 {
            return Err(AvformatError::Call {
                what: "avformat_seek_file",
                code: status,
            });
        }
        Ok(())
    }

    fn stream_codecpar(&self, stream_index: usize) -> Option<*const AvCodecParametersHead> {
        // SAFETY: `self.fmt_ctx` is open.
        let head = unsafe { &*self.fmt_ctx };
        if stream_index >= head.nb_streams as usize || head.streams.is_null() {
            return None;
        }
        // SAFETY: `stream_index < head.nb_streams`.
        let stream = unsafe { *head.streams.add(stream_index) };
        if stream.is_null() {
            return None;
        }
        // SAFETY: `stream` is valid.
        let fields = unsafe { Api::read_stream(stream) };
        (!fields.codecpar.is_null()).then_some(fields.codecpar)
    }

    /// Opens a generic runtime `libavcodec` video decoder configured directly
    /// from the primary video stream's `AVCodecParameters`.
    ///
    /// # Errors
    /// When there is no video stream or `libavcodec` cannot open a decoder for it.
    #[cfg(feature = "video")]
    pub fn open_video_decoder(&self) -> Result<AvcodecVideo, AvcodecError> {
        let video = self
            .video
            .as_ref()
            .ok_or_else(|| AvcodecError::Unavailable("no video stream in container".to_owned()))?;
        let par = self.stream_codecpar(video.stream_index).ok_or_else(|| {
            AvcodecError::Unavailable("missing video AVCodecParameters".to_owned())
        })?;
        // SAFETY: `par` is non-null and owned by `self.fmt_ctx`.
        let codec_id = unsafe { (*par).codec_id };
        // SAFETY: `par` matches `self.api.avcodec_major` and stays valid during copy.
        unsafe { AvcodecVideo::open_from_parameters(codec_id, par.cast(), self.api.avcodec_major) }
    }

    /// Opens a generic runtime `libavcodec` audio decoder configured directly
    /// from audio track `audio_idx`'s `AVCodecParameters`.
    ///
    /// # Errors
    /// When `audio_idx` is out of range or `libavcodec` cannot open a decoder for it.
    #[cfg(feature = "audio")]
    pub fn open_audio_decoder(&self, audio_idx: usize) -> Result<AvcodecAudio, AvcodecError> {
        let info = self.audio.get(audio_idx).ok_or_else(|| {
            AvcodecError::Unavailable(format!("no audio stream {audio_idx} in container"))
        })?;
        let par = self.stream_codecpar(info.stream_index).ok_or_else(|| {
            AvcodecError::Unavailable("missing audio AVCodecParameters".to_owned())
        })?;
        // SAFETY: `par` is non-null and owned by `self.fmt_ctx`.
        let codec_id = unsafe { (*par).codec_id };
        // SAFETY: `par` matches `self.api.avcodec_major` and stays valid during copy.
        unsafe {
            AvcodecAudio::open_from_parameters(
                codec_id,
                par.cast(),
                self.api.avcodec_major,
                info.sample_rate,
                usize::from(info.channels),
            )
        }
    }
}

impl<R: Read + Seek + Send + 'static> Drop for AvformatDemuxer<R> {
    fn drop(&mut self) {
        // SAFETY: tears down FFmpeg objects in reverse ownership order before dropping
        // `IoBridge<R>` so custom AVIO callbacks can never run on freed memory.
        unsafe {
            (self.api.packet_free)(&raw mut self.packet);
            if !self.fmt_ctx.is_null() {
                (self.api.close_input)(&raw mut self.fmt_ctx);
            }
            if !self.avio_ctx.is_null() {
                let buf_ptr = &raw mut (*self.avio_ctx).buffer;
                (self.api.av_freep)(buf_ptr.cast());
                (self.api.avio_context_free)(&raw mut self.avio_ctx);
            }
            if !self.io_bridge.is_null() {
                drop(Box::from_raw(self.io_bridge));
                self.io_bridge = ptr::null_mut();
            }
        }
    }
}

fn extradata_slice(par: &AvCodecParametersHead) -> &[u8] {
    if par.extradata.is_null() || par.extradata_size <= 0 {
        return &[];
    }
    let len = (par.extradata_size as usize).min(1 << 20);
    // SAFETY: `par.extradata` holds at least `par.extradata_size` readable bytes.
    unsafe { slice::from_raw_parts(par.extradata.cast_const(), len) }
}

fn parse_nal_extradata(nal_codec: Option<Codec>, extradata: &[u8]) -> (u8, Vec<u8>) {
    match nal_codec {
        Some(Codec::H264) if extradata.len() >= 7 && extradata[0] == 1 => {
            parse_avcc(extradata).map_or((0, Vec::new()), |(len_sz, _, annex_b)| (len_sz, annex_b))
        }
        Some(Codec::H265) if extradata.len() >= 23 && extradata[0] == 1 => {
            parse_hvcc(extradata).map_or((0, Vec::new()), |(len_sz, _, annex_b)| (len_sz, annex_b))
        }
        Some(Codec::H264 | Codec::H265)
            if extradata.starts_with(&[0, 0, 1]) || extradata.starts_with(&[0, 0, 0, 1]) =>
        {
            (0, extradata.to_vec())
        }
        _ => (0, Vec::new()),
    }
}

fn rescale_to_us(ts: i64, tb: AvRational) -> Option<i64> {
    if ts == AV_NOPTS_VALUE || tb.num <= 0 || tb.den <= 0 {
        return None;
    }
    let scaled = i128::from(ts)
        .checked_mul(i128::from(tb.num))?
        .checked_mul(i128::from(AV_TIME_BASE))?
        / i128::from(tb.den);
    i64::try_from(scaled).ok()
}

fn rescale_duration(ticks: i64, tb: AvRational) -> Option<Duration> {
    if ticks <= 0 || ticks == AV_NOPTS_VALUE || tb.num <= 0 || tb.den <= 0 {
        return None;
    }
    let nanos = (u128::from(ticks.cast_unsigned())
        .saturating_mul(u128::from(tb.num.cast_unsigned()))
        .saturating_mul(1_000_000_000))
        / u128::from(tb.den.cast_unsigned());
    Some(Duration::from_nanos(
        u64::try_from(nanos).unwrap_or(u64::MAX),
    ))
}

fn resolve_origin_us(fmt_start: i64, stream_starts: &[Option<i64>]) -> i64 {
    if fmt_start != AV_NOPTS_VALUE {
        return fmt_start;
    }
    stream_starts.iter().flatten().copied().min().unwrap_or(0)
}

fn packet_timestamp(ts: i64, time_base: AvRational, origin_us: i64) -> Duration {
    let Some(us) = rescale_to_us(ts, time_base) else {
        return Duration::ZERO;
    };
    Duration::from_micros(us.saturating_sub(origin_us).max(0).cast_unsigned())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn soname_list_pins_explicit_major_versions() {
        assert_ne!(LIBRARIES.as_slice(), [""; 0]);
        for name in LIBRARIES {
            let major = name
                .strip_prefix("libavformat.so.")
                .and_then(|suffix| suffix.parse::<u32>().ok());
            assert!(
                major.is_some_and(|ver| (60..=63).contains(&ver)),
                "unexpected unpinned libavformat SONAME: {name}"
            );
        }
    }

    #[test]
    fn abi_version_gate_accepts_verified_majors_and_rejects_unknown() {
        for lavf in 60..=63 {
            let lavc = lavf;
            let layout =
                format_layout_for_abi(lavf, lavc, 61, Some(64), Some(120)).expect("lavf 60..=63");
            assert_eq!(layout.start_time_offset, 96);
            assert_eq!(layout.duration_offset, 104);
            assert_eq!(layout.coded_side_data_at_32, lavc >= 61);
        }
        for bad_lavf in [0, 58, 59, 64, 99] {
            assert!(matches!(
                format_layout_for_abi(bad_lavf, 61, 60, Some(64), Some(120)),
                Err(AvformatError::Unavailable(_))
            ));
        }
        assert!(matches!(
            format_layout_for_abi(60, 59, 58, Some(64), Some(120)),
            Err(AvformatError::Unavailable(_))
        ));
        assert!(matches!(
            format_layout_for_abi(60, 60, 57, Some(64), Some(120)),
            Err(AvformatError::Unavailable(_))
        ));
        assert!(matches!(
            format_layout_for_abi(63, 63, 61, Some(56), Some(120)),
            Err(AvformatError::Unavailable(_))
        ));
        assert!(matches!(
            format_layout_for_abi(63, 63, 61, Some(64), Some(72)),
            Err(AvformatError::Unavailable(_))
        ));
        assert!(matches!(
            format_layout_for_abi(63, 63, 61, None, Some(120)),
            Err(AvformatError::Unavailable(_))
        ));
    }

    #[test]
    fn normalize_audio_params_defaults_unknown_values_without_clamping_to_8khz_mono() {
        assert_eq!(normalize_audio_params(0, 0, 0), (48_000, 2));
        assert_eq!(normalize_audio_params(-1, -1, 0), (48_000, 2));
        assert_eq!(normalize_audio_params(44_100, 0, 6), (44_100, 6));
        assert_eq!(normalize_audio_params(1_000, 0, 12), (8_000, 8));
        assert_eq!(normalize_audio_params(999_999, -22, 1), (384_000, 2));
    }

    #[test]
    fn container_origin_keeps_video_and_audio_timestamps_aligned() {
        let tb = AvRational { num: 1, den: 1_000 };
        let origin = resolve_origin_us(
            AV_NOPTS_VALUE,
            &[Some(36_000_000_000), Some(36_000_500_000)],
        );
        assert_eq!(origin, 36_000_000_000);
        assert_eq!(packet_timestamp(36_000_000, tb, origin), Duration::ZERO);
        assert_eq!(
            packet_timestamp(36_000_500, tb, origin),
            Duration::from_millis(500)
        );
        // Earlier container origin is preserved across mismatched streams.
        let explicit = resolve_origin_us(10_000_000, &[Some(10_000_000), Some(10_500_000)]);
        assert_eq!(explicit, 10_000_000);
        assert_eq!(
            packet_timestamp(10_500, tb, explicit),
            Duration::from_millis(500)
        );
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn struct_heads_match_64bit_linux_abi() {
        assert_eq!(std::mem::offset_of!(AvFormatContextHead, pb), 32);
        assert_eq!(std::mem::offset_of!(AvFormatContextHead, nb_streams), 44);
        assert_eq!(std::mem::offset_of!(AvFormatContextHead, streams), 48);

        assert_eq!(std::mem::offset_of!(AvIoContextHead, buffer), 8);
        assert_eq!(std::mem::offset_of!(AvIoContextHead, buffer_size), 16);

        assert_eq!(std::mem::offset_of!(AvStreamHead, codecpar), 16);
        assert_eq!(std::mem::offset_of!(AvStreamHead, time_base), 32);
        assert_eq!(std::mem::offset_of!(AvStreamHead, start_time), 40);
        assert_eq!(std::mem::offset_of!(AvStreamHead, duration), 48);
        assert_eq!(std::mem::offset_of!(AvStreamHead, disposition), 64);
        assert_eq!(std::mem::offset_of!(AvStreamHead, metadata), 80);

        assert_eq!(
            std::mem::offset_of!(AvCodecParametersSideDataHead, coded_side_data),
            32
        );
        assert_eq!(
            std::mem::offset_of!(AvCodecParametersSideDataHead, nb_coded_side_data),
            40
        );

        assert_eq!(std::mem::offset_of!(AvPacketHead, pts), 8);
        assert_eq!(std::mem::offset_of!(AvPacketHead, dts), 16);
        assert_eq!(std::mem::offset_of!(AvPacketHead, data), 24);
        assert_eq!(std::mem::offset_of!(AvPacketHead, size), 32);
        assert_eq!(std::mem::offset_of!(AvPacketHead, stream_index), 36);
        assert_eq!(std::mem::offset_of!(AvPacketHead, flags), 40);

        assert_eq!(std::mem::offset_of!(AvOptionHead, offset), 16);
        assert_eq!(std::mem::offset_of!(AvPacketSideData, size), 8);
        assert_eq!(std::mem::offset_of!(AvPacketSideData, kind), 16);
        assert_eq!(std::mem::offset_of!(AvDictionaryEntry, value), 8);
    }

    #[test]
    fn rejects_invalid_container_bytes_cleanly() {
        if !available() {
            return;
        }
        let err = AvformatDemuxer::open(Cursor::new(b"not a container at all".to_vec()));
        assert!(err.is_err());
    }

    #[cfg(all(feature = "video", feature = "audio"))]
    fn ffmpeg_clip(args: &[&str], out: &std::path::Path) -> bool {
        std::process::Command::new("ffmpeg")
            .args(["-y", "-hide_banner", "-loglevel", "error", "-threads", "1"])
            .args(args)
            .args(["-threads", "1"])
            .arg(out)
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn demuxes_and_decodes_avi_mpeg4_mp2_and_seeks() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let avi = dir.path().join("clip.avi");
        if !ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.4:size=64x48:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.4",
                "-c:v",
                "mpeg4",
                "-c:a",
                "mp2",
            ],
            &avi,
        ) {
            return;
        }
        let file = std::fs::File::open(&avi).expect("open avi");
        let mut demuxer = AvformatDemuxer::open(file).expect("open avi via libavformat");
        let video = demuxer.video().expect("video stream").clone();
        assert_eq!(video.codec_name, "mpeg4");
        assert_eq!((video.width, video.height), (64, 48));
        assert!(video.nal_codec.is_none());
        assert_eq!(demuxer.audio_tracks().len(), 1);
        assert_eq!(demuxer.audio_tracks()[0].codec_name, "mp2");

        let av_video = demuxer.open_video_decoder().expect("open mpeg4 decoder");
        let mut cpu =
            crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (video.width, video.height))
                .expect("cpu decoder")
                .with_auto_resize(true);
        let mut audio = crate::audio::AudioDecoder::from_avcodec(
            demuxer.open_audio_decoder(0).expect("open mp2 decoder"),
        );

        let audio_stream = demuxer.audio_tracks()[0].stream_index;
        let mut decoded_frames = 0usize;
        let mut pcm = Vec::new();
        while let Some(pkt) = demuxer.read_packet().expect("read packet") {
            if pkt.stream_index == video.stream_index {
                let pts_us = u64::try_from(pkt.pts.as_micros()).unwrap_or(0);
                let _ = crate::decode::Decoder::feed(&mut cpu, pts_us, &pkt.data).expect("feed");
                while let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                    decoded_frames += 1;
                    crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                }
            } else if pkt.stream_index == audio_stream {
                audio.decode(&pkt.data, &mut pcm).expect("mp2 decode");
            }
        }
        crate::decode::Decoder::flush(&mut cpu).expect("flush");
        while let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("drain") {
            decoded_frames += 1;
            crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
        }
        assert!(decoded_frames >= 5, "decoded {decoded_frames} frames");
        assert!(!pcm.is_empty(), "expected decoded MP2 audio samples");

        // Seek back to start and confirm packets decode cleanly again.
        demuxer.seek(Duration::ZERO).expect("seek to start");
        cpu.reset();
        let mut after_seek = 0usize;
        while let Some(pkt) = demuxer.read_packet().expect("read after seek") {
            if pkt.stream_index == video.stream_index {
                let pts_us = u64::try_from(pkt.pts.as_micros()).unwrap_or(0);
                let _ = crate::decode::Decoder::feed(&mut cpu, pts_us, &pkt.data).expect("feed");
                if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                    after_seek += 1;
                    crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                    break;
                }
            }
        }
        assert!(after_seek >= 1, "expected decoded frame after seek");
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn demuxes_flv_h264_to_annex_b() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let flv = dir.path().join("clip.flv");
        if !ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x48:d=0.2:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100:duration=0.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ],
            &flv,
        ) {
            return;
        }
        let mut demuxer =
            AvformatDemuxer::open(std::fs::File::open(&flv).expect("flv")).expect("open flv");
        let video = demuxer.video().expect("flv video").clone();
        assert_eq!(video.nal_codec, Some(Codec::H264));
        assert!(video.hw_nv12_compatible);
        assert_eq!(video.nal_length_size, 4);
        assert_ne!(video.parameter_sets_annex_b, [] as [u8; 0]);
        let mut annex_b = Vec::new();
        while let Some(pkt) = demuxer.read_packet().expect("flv pkt") {
            if pkt.stream_index == video.stream_index {
                demuxer
                    .video_packet_to_annex_b(&pkt.data, true, &mut annex_b)
                    .expect("annex b");
                assert!(crate::nal::units(&annex_b).count() >= 3);
                break;
            }
        }
        assert_ne!(annex_b, [] as [u8; 0]);
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn demuxes_ts_hevc_with_multichannel_audio() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let ts = dir.path().join("clip.ts");
        if !ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x48:d=0.2:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.2",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=mono:d=0.2",
                "-filter_complex",
                "[1:a][2:a][2:a][2:a][2:a][2:a]join=inputs=6:channel_layout=5.1[a]",
                "-map",
                "0:v",
                "-map",
                "[a]",
                "-c:v",
                "libx265",
                "-x265-params",
                "log-level=none:pools=none:frame-threads=1",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "ac3",
            ],
            &ts,
        ) {
            return;
        }
        let mut demuxer =
            AvformatDemuxer::open(std::fs::File::open(&ts).expect("ts")).expect("open ts");
        let video = demuxer.video().expect("ts video").clone();
        assert_eq!(video.nal_codec, Some(Codec::H265));
        assert!(video.hw_nv12_compatible);
        let av_video = demuxer.open_video_decoder().expect("hevc decoder");
        let mut cpu = crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (64, 48))
            .expect("cpu")
            .with_auto_resize(true);
        let mut audio = crate::audio::AudioDecoder::from_avcodec(
            demuxer.open_audio_decoder(0).expect("ac3 decoder"),
        );
        let audio_stream = demuxer.audio_tracks()[0].stream_index;
        let mut got_video = false;
        let mut pcm = Vec::new();
        while let Some(pkt) = demuxer.read_packet().expect("ts pkt") {
            if pkt.stream_index == video.stream_index {
                let _ = crate::decode::Decoder::feed(&mut cpu, 0, &pkt.data).expect("feed");
                if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                    got_video = true;
                    crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                }
            } else if pkt.stream_index == audio_stream {
                audio.decode(&pkt.data, &mut pcm).expect("ac3 decode");
            }
        }
        crate::decode::Decoder::flush(&mut cpu).expect("flush");
        if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("drain") {
            got_video = true;
            crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
        }
        assert!(got_video, "expected HEVC frame from MPEG-TS");
        assert_eq!(audio.channels(), 2);
        assert_ne!(pcm, [] as [f32; 0]);
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn decodes_10bit_422_444_and_gbrp_pixel_formats_into_bgrx() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, encoder, pix_fmt) in [
            ("422p10.mkv", "libx264", "yuv422p10le"),
            ("444p10.mkv", "libx264", "yuv444p10le"),
            ("420p12.mkv", "libx265", "yuv420p12le"),
            ("gbrp.mkv", "libx264rgb", "gbrp"),
        ] {
            let path = dir.path().join(name);
            let mut args = vec![
                "-f",
                "lavfi",
                "-i",
                "color=c=green:s=64x48:d=0.12:r=25",
                "-c:v",
                encoder,
                "-pix_fmt",
                pix_fmt,
            ];
            if encoder == "libx265" {
                args.extend(["-x265-params", "log-level=none:pools=none:frame-threads=1"]);
            }
            if !ffmpeg_clip(&args, &path) {
                continue;
            }
            let mut demuxer =
                AvformatDemuxer::open(std::fs::File::open(&path).expect("open")).expect("demux");
            let video = demuxer.video().expect("video");
            assert!(
                !video.hw_nv12_compatible,
                "{name} ({pix_fmt}) must not be marked NV12 hardware compatible"
            );
            let v_stream = video.stream_index;
            let av_video = demuxer.open_video_decoder().expect("decoder");
            let mut cpu = crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (64, 48))
                .expect("cpu")
                .with_auto_resize(true);
            let mut got = false;
            while let Some(pkt) = demuxer.read_packet().expect("pkt") {
                if pkt.stream_index == v_stream {
                    let _ = crate::decode::Decoder::feed(&mut cpu, 0, &pkt.data).expect("feed");
                    if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                        got = true;
                        let crate::decode::DecodeBuffers::Shm(bufs) =
                            crate::decode::Decoder::buffers(&cpu)
                        else {
                            panic!("expected shm buffers");
                        };
                        let shm = &bufs[slot];
                        assert_eq!((shm.width, shm.height), (64, 48));
                        let mut bytes = vec![0u8; (shm.stride * shm.height) as usize];
                        shm.read_into(&mut bytes).expect("read shm");
                        assert!(bytes.as_chunks::<4>().0.iter().all(|px| px[3] == 0xff));
                        // Green frame must have G channel well above R and B.
                        assert!(
                            bytes[1] > bytes[0] && bytes[1] > bytes[2],
                            "{name}: got {:?}",
                            &bytes[..4]
                        );
                        crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                        break;
                    }
                }
            }
            if !got {
                crate::decode::Decoder::flush(&mut cpu).expect("flush");
                got = crate::decode::Decoder::take(&mut cpu)
                    .expect("drain")
                    .is_some();
            }
            assert!(got, "expected decoded frame for {name} ({pix_fmt})");
        }
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn open_audio_only_demuxes_and_decodes_ogg_audio() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let ogg = dir.path().join("tone.ogg");
        if !ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.3",
                "-c:a",
                "libopus",
            ],
            &ogg,
        ) {
            return;
        }
        assert!(matches!(
            AvformatDemuxer::open(std::fs::File::open(&ogg).expect("open")),
            Err(AvformatError::NoVideoTrack)
        ));
        let mut demuxer =
            AvformatDemuxer::open_audio_only(std::fs::File::open(&ogg).expect("open"))
                .expect("open audio only");
        assert!(demuxer.video().is_none());
        assert_eq!(demuxer.audio_tracks().len(), 1);
        let mut audio = crate::audio::AudioDecoder::from_avcodec(
            demuxer.open_audio_decoder(0).expect("opus decoder"),
        );
        let stream_idx = demuxer.audio_tracks()[0].stream_index;
        let mut pcm = Vec::new();
        while let Some(pkt) = demuxer.read_packet().expect("pkt") {
            if pkt.stream_index == stream_idx {
                audio.decode(&pkt.data, &mut pcm).expect("decode opus");
            }
        }
        assert!(!pcm.is_empty(), "expected PCM samples from audio-only OGG");
    }

    #[test]
    #[cfg(all(feature = "video", feature = "audio"))]
    fn discovers_and_decodes_multiple_audio_tracks_with_language_tags() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let ts = dir.path().join("dual_audio.ts");
        if !ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x48:d=0.2:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:sample_rate=48000:duration=0.2",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "2:a",
                "-metadata:s:a:0",
                "language=eng",
                "-metadata:s:a:1",
                "language=spa",
                "-c:v",
                "mpeg2video",
                "-c:a",
                "mp2",
            ],
            &ts,
        ) {
            return;
        }
        let demuxer =
            AvformatDemuxer::open(std::fs::File::open(&ts).expect("open ts")).expect("open ts");
        assert_eq!(demuxer.audio_tracks().len(), 2);
        assert_eq!(demuxer.audio_tracks()[0].language.as_deref(), Some("eng"));
        assert_eq!(demuxer.audio_tracks()[1].language.as_deref(), Some("spa"));
        assert!(demuxer.open_audio_decoder(0).is_ok());
        assert!(demuxer.open_audio_decoder(1).is_ok());
        assert!(demuxer.open_audio_decoder(2).is_err());
    }
}
