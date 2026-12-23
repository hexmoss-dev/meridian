use std::{
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    ptr, slice,
    sync::OnceLock,
};

use crate::{
    avcodec::{AvChannelLayout, AvCodecParametersHead},
    mp4::{Orientation, orientation_from_matrix},
};

use super::AvformatError;

pub(super) const LIBRARIES: [&str; 4] = [
    "libavformat.so.63",
    "libavformat.so.62",
    "libavformat.so.61",
    "libavformat.so.60",
];

pub(super) const AVIO_BUFFER_BYTES: usize = 32 << 10;
pub(super) const MAX_PACKET_BYTES: usize = 64 << 20;
pub(super) const MAX_STREAMS: usize = 256;
pub(super) const AV_NOPTS_VALUE: i64 = i64::MIN;
pub(super) const AV_TIME_BASE: i64 = 1_000_000;
pub(super) const AVMEDIA_TYPE_VIDEO: c_int = 0;
pub(super) const AVMEDIA_TYPE_AUDIO: c_int = 1;
pub(super) const AV_PKT_FLAG_KEY: c_int = 0x0001;
pub(super) const AV_DISPOSITION_ATTACHED_PIC: c_int = 0x0400;
const AV_PKT_DATA_DISPLAYMATRIX: c_int = 5;
pub(super) const AVSEEK_SIZE: c_int = 0x10000;
pub(super) const AVSEEK_FORCE: c_int = 0x20000;
pub(super) const AVSEEK_FLAG_BACKWARD: c_int = 1;
pub(super) const AVERROR_EOF: c_int =
    -((b'E' as c_int) | ((b'O' as c_int) << 8) | ((b'F' as c_int) << 16) | ((b' ' as c_int) << 24));

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct AvRational {
    pub(super) num: c_int,
    pub(super) den: c_int,
}

/// Leading `AVFormatContext` fields, unchanged across `libavformat` 59..=63.
#[repr(C)]
pub(super) struct AvFormatContextHead {
    av_class: *const c_void,
    iformat: *const c_void,
    oformat: *const c_void,
    priv_data: *mut c_void,
    pub(super) pb: *mut AvIoContextHead,
    ctx_flags: c_int,
    pub(super) nb_streams: c_uint,
    pub(super) streams: *mut *mut c_void,
}

/// Leading `AVIOContext` fields, unchanged across `libavformat` 59..=63.
#[repr(C)]
pub(super) struct AvIoContextHead {
    av_class: *const c_void,
    pub(super) buffer: *mut u8,
    pub(super) buffer_size: c_int,
}

/// Leading `AVStream` fields for `libavformat` 60..=63 (with `av_class`).
#[repr(C)]
pub(super) struct AvStreamHead {
    av_class: *const c_void,
    index: c_int,
    id: c_int,
    pub(super) codecpar: *mut AvCodecParametersHead,
    priv_data: *mut c_void,
    pub(super) time_base: AvRational,
    pub(super) start_time: i64,
    pub(super) duration: i64,
    nb_frames: i64,
    pub(super) disposition: c_int,
    discard: c_int,
    sample_aspect_ratio: AvRational,
    pub(super) metadata: *mut c_void,
}

/// Leading `AVCodecParameters` including `coded_side_data` (`libavcodec` 61..=63).
#[repr(C)]
pub(super) struct AvCodecParametersSideDataHead {
    head: AvCodecParametersHead,
    pub(super) coded_side_data: *const AvPacketSideData,
    pub(super) nb_coded_side_data: c_int,
}

#[repr(C)]
pub(super) struct AvPacketSideData {
    pub(super) data: *mut u8,
    pub(super) size: usize,
    pub(super) kind: c_int,
}

/// Leading `AVPacket` fields unchanged across `libavcodec` 60..=63.
#[repr(C)]
pub(super) struct AvPacketHead {
    buf: *mut c_void,
    pub(super) pts: i64,
    pub(super) dts: i64,
    pub(super) data: *mut u8,
    pub(super) size: c_int,
    pub(super) stream_index: c_int,
    pub(super) flags: c_int,
}

#[repr(C)]
pub(super) struct AvDictionaryEntry {
    key: *mut c_char,
    pub(super) value: *mut c_char,
}

#[repr(C)]
pub(super) struct AvOptionHead {
    name: *const c_char,
    help: *const c_char,
    pub(super) offset: c_int,
    kind: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FormatAbiLayout {
    pub(super) start_time_offset: usize,
    pub(super) duration_offset: usize,
    pub(super) coded_side_data_at_32: bool,
}

pub(super) fn format_layout_for_abi(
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

pub(super) type ReadPacketFn = unsafe extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int;
pub(super) type WritePacketFn = unsafe extern "C" fn(*mut c_void, *const u8, c_int) -> c_int;
pub(super) type SeekFn = unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64;

pub(super) struct Api {
    _lib: libloading::Library,
    pub(super) avcodec_major: u32,
    layout: FormatAbiLayout,
    pub(super) alloc_context: unsafe extern "C" fn() -> *mut AvFormatContextHead,
    pub(super) open_input: unsafe extern "C" fn(
        *mut *mut AvFormatContextHead,
        *const c_char,
        *const c_void,
        *mut *mut c_void,
    ) -> c_int,
    pub(super) close_input: unsafe extern "C" fn(*mut *mut AvFormatContextHead),
    pub(super) find_stream_info:
        unsafe extern "C" fn(*mut AvFormatContextHead, *mut *mut c_void) -> c_int,
    pub(super) find_best_stream: unsafe extern "C" fn(
        *mut AvFormatContextHead,
        c_int,
        c_int,
        c_int,
        *mut *const c_void,
        c_int,
    ) -> c_int,
    pub(super) read_frame:
        unsafe extern "C" fn(*mut AvFormatContextHead, *mut AvPacketHead) -> c_int,
    pub(super) seek_file:
        unsafe extern "C" fn(*mut AvFormatContextHead, c_int, i64, i64, i64, c_int) -> c_int,
    pub(super) seek_frame:
        unsafe extern "C" fn(*mut AvFormatContextHead, c_int, i64, c_int) -> c_int,
    pub(super) avio_alloc_context: unsafe extern "C" fn(
        *mut u8,
        c_int,
        c_int,
        *mut c_void,
        Option<ReadPacketFn>,
        Option<WritePacketFn>,
        Option<SeekFn>,
    ) -> *mut AvIoContextHead,
    pub(super) avio_context_free: unsafe extern "C" fn(*mut *mut AvIoContextHead),
    pub(super) av_malloc: unsafe extern "C" fn(usize) -> *mut c_void,
    pub(super) av_freep: unsafe extern "C" fn(*mut c_void),
    pub(super) packet_alloc: unsafe extern "C" fn() -> *mut AvPacketHead,
    pub(super) packet_unref: unsafe extern "C" fn(*mut AvPacketHead),
    pub(super) packet_free: unsafe extern "C" fn(*mut *mut AvPacketHead),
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

pub(super) fn load_api() -> Result<&'static Api, AvformatError> {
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

pub(super) struct StreamFields {
    pub(super) codecpar: *const AvCodecParametersHead,
    pub(super) time_base: AvRational,
    pub(super) start_time: i64,
    pub(super) duration: i64,
    pub(super) disposition: c_int,
    pub(super) metadata: *const c_void,
}

pub(super) struct ProbedCodecParams {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pix_fmt_hw_nv12: Option<bool>,
    pub(super) sample_rate: u32,
    pub(super) channels: u8,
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

pub(super) fn normalize_audio_params(rate: i64, ch_ok: c_int, nb_channels: c_int) -> (u32, u8) {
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
    pub(super) unsafe fn read_stream(stream: *const c_void) -> StreamFields {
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
    pub(super) unsafe fn format_times(&self, fmt_ctx: *const AvFormatContextHead) -> (i64, i64) {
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

    pub(super) fn codec_name(&self, codec_id: c_int) -> String {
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
    pub(super) unsafe fn dict_tag(&self, metadata: *const c_void, key: &CStr) -> Option<String> {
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
    pub(super) unsafe fn probe_codec_params(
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
    pub(super) unsafe fn stream_orientation(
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
