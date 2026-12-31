//! Runtime-loaded `libavcodec`: software video decoders (H.264 plus arbitrary
//! codecs opened by name or from `AVCodecParameters` across 8/10/12/16-bit YUV,
//! NV12/P010, and planar/packed RGB pixel formats, `video` feature) and audio
//! decoders for codecs no other backend in the build handles (`audio` feature).

#![expect(
    unsafe_code,
    reason = "libavcodec is loaded dynamically through its C ABI via libloading"
)]

#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "video")]
pub(crate) mod vaapi;
#[cfg(feature = "video")]
mod video;

#[cfg(feature = "audio")]
pub use self::audio::AvcodecAudio;
#[cfg(feature = "video")]
pub use self::video::{AvcodecH264, AvcodecPicture, AvcodecVideo, PackedRgbLayout, h264_available};

use std::{
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    ptr,
    sync::OnceLock,
};

#[cfg(all(test, feature = "video"))]
use self::video::{
    MAX_DIMENSION, PIX_SPECS, PixSpec, resolve_pix_spec, slice_packed_rgb_plane, slice_plane,
    validated_dimensions,
};
#[cfg(feature = "video")]
use self::video::{PixFmts, resolve_pix_fmts};
#[cfg(all(test, feature = "video"))]
use crate::planes::Chroma;

const LIBRARIES: [&str; 6] = [
    "libavcodec.so.63",
    "libavcodec.so.62",
    "libavcodec.so.61",
    "libavcodec.so.60",
    "libavcodec.so.59",
    "libavcodec.so.58",
];

/// Maximum input packet size accepted by `av_new_packet` (64 MiB).
const MAX_PACKET_BYTES: usize = 64 << 20;
const AV_NOPTS_VALUE: i64 = i64::MIN;
const AVERROR_EOF: c_int =
    -((b'E' as c_int) | ((b'O' as c_int) << 8) | ((b'F' as c_int) << 16) | ((b' ' as c_int) << 24));

#[derive(Debug, Clone, thiserror::Error)]
pub enum AvcodecError {
    #[error("libavcodec is unavailable: {0}")]
    Unavailable(String),
    #[error("libavcodec {what} failed (code {code})")]
    Call { what: &'static str, code: c_int },
    #[error("unsupported decoded pixel or sample format ({0}) or invalid dimensions")]
    UnsupportedFrame(c_int),
}

#[repr(C)]
struct AvPacketHead {
    buf: *mut c_void,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
}

/// Outcome of submitting one packet to [`AvcodecH264::send_packet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendStatus {
    /// The decoder accepted the packet.
    Accepted,
    /// The decoder's internal output queue is full; drain with [`AvcodecH264::receive_frame`]
    /// and resubmit the same packet.
    Full,
}

#[repr(C)]
struct AvFrameHeadV60 {
    data: [*mut u8; 8],
    linesize: [c_int; 8],
    extended_data: *mut *mut u8,
    width: c_int,
    height: c_int,
    nb_samples: c_int,
    format: c_int,
    pict_type: c_int,
    sample_aspect_ratio: [c_int; 2],
    pts: i64,
}

#[repr(C)]
struct AvFrameHeadV59 {
    data: [*mut u8; 8],
    linesize: [c_int; 8],
    extended_data: *mut *mut u8,
    width: c_int,
    height: c_int,
    nb_samples: c_int,
    format: c_int,
    key_frame: c_int,
    pict_type: c_int,
    sample_aspect_ratio: [c_int; 2],
    pts: i64,
}

/// Leading `AVCodecParameters` fields unchanged across `libavcodec` 57..=63.
#[repr(C)]
pub(crate) struct AvCodecParametersHead {
    pub codec_type: c_int,
    pub codec_id: c_int,
    pub codec_tag: u32,
    pub extradata: *mut u8,
    pub extradata_size: c_int,
}

/// `AVChannelLayout` (`libavutil` 57.24 and later).
#[repr(C)]
pub(crate) struct AvChannelLayout {
    pub order: c_int,
    pub nb_channels: c_int,
    pub mask: u64,
    pub opaque: *mut c_void,
}

/// `AVBufferRef` (`libavutil` 57 and later, where `size` is `size_t`).
#[repr(C)]
pub(crate) struct AvBufferRefHead {
    pub buffer: *mut c_void,
    pub data: *mut u8,
    pub size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameLayout {
    V59,
    V60,
}

fn frame_layout_for_abi(
    avcodec_major: u32,
    avutil_major: u32,
) -> Result<FrameLayout, AvcodecError> {
    if !(58..=63).contains(&avcodec_major) {
        return Err(AvcodecError::Unavailable(format!(
            "unsupported libavcodec ABI major {avcodec_major}"
        )));
    }
    match avutil_major {
        56..=59 => Ok(FrameLayout::V59),
        60..=61 => Ok(FrameLayout::V60),
        _ => Err(AvcodecError::Unavailable(format!(
            "unsupported libavutil ABI major {avutil_major}"
        ))),
    }
}

struct Api {
    _lib: libloading::Library,
    avcodec_major: u32,
    frame_layout: FrameLayout,
    #[cfg(feature = "video")]
    pix: PixFmts,
    #[cfg(feature = "video")]
    vaapi: Result<vaapi::VaapiApi, AvcodecError>,
    #[cfg(feature = "audio")]
    audio: Result<audio::AudioApi, AvcodecError>,
    find_decoder: unsafe extern "C" fn(c_int) -> *const c_void,
    find_decoder_by_name: unsafe extern "C" fn(*const c_char) -> *const c_void,
    alloc_context3: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    parameters_to_context: unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int,
    open2: unsafe extern "C" fn(*mut c_void, *const c_void, *mut *mut c_void) -> c_int,
    send_packet: unsafe extern "C" fn(*mut c_void, *const AvPacketHead) -> c_int,
    receive_frame: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    flush_buffers: unsafe extern "C" fn(*mut c_void),
    free_context: unsafe extern "C" fn(*mut *mut c_void),
    packet_alloc: unsafe extern "C" fn() -> *mut AvPacketHead,
    new_packet: unsafe extern "C" fn(*mut AvPacketHead, c_int) -> c_int,
    packet_unref: unsafe extern "C" fn(*mut AvPacketHead),
    packet_free: unsafe extern "C" fn(*mut *mut AvPacketHead),
    frame_alloc: unsafe extern "C" fn() -> *mut c_void,
    frame_unref: unsafe extern "C" fn(*mut c_void),
    frame_free: unsafe extern "C" fn(*mut *mut c_void),
    #[cfg(feature = "video")]
    frame_get_plane_buffer: unsafe extern "C" fn(*const c_void, c_int) -> *const AvBufferRefHead,
    #[cfg(feature = "video")]
    opt_get_int: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut i64) -> c_int,
}

// SAFETY: `Api` holds function pointers resolved from a process-lifetime shared library.
unsafe impl Send for Api {}
// SAFETY: all resolved C entry points are safe to invoke concurrently on independent contexts.
unsafe impl Sync for Api {}

impl Api {
    #[cfg(feature = "video")]
    fn has_decoder(&self, name: &CStr) -> bool {
        // SAFETY: `name` is a valid NUL-terminated C string.
        !unsafe { (self.find_decoder_by_name)(name.as_ptr()) }.is_null()
    }
}

static API: OnceLock<Result<Api, AvcodecError>> = OnceLock::new();

fn load_symbol<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Result<T, AvcodecError> {
    // SAFETY: caller provides the exact C function pointer signature for `name`.
    let sym =
        unsafe { lib.get::<T>(name) }.map_err(|err| AvcodecError::Unavailable(err.to_string()))?;
    Ok(*sym)
}

fn try_load_library(name: &str) -> Result<Api, AvcodecError> {
    // SAFETY: loading a standard system shared library by soname.
    let lib = unsafe { libloading::Library::new(name) }
        .map_err(|err| AvcodecError::Unavailable(err.to_string()))?;
    let avcodec_version: unsafe extern "C" fn() -> c_uint =
        load_symbol(&lib, b"avcodec_version\0")?;
    let avutil_version: unsafe extern "C" fn() -> c_uint = load_symbol(&lib, b"avutil_version\0")?;
    // SAFETY: pure version queries.
    let (avcodec_major, avutil_major) =
        unsafe { (avcodec_version() >> 16, avutil_version() >> 16) };
    let frame_layout = frame_layout_for_abi(avcodec_major, avutil_major)?;
    Ok(Api {
        avcodec_major,
        frame_layout,
        #[cfg(feature = "video")]
        pix: resolve_pix_fmts(&lib)?,
        #[cfg(feature = "video")]
        vaapi: vaapi::VaapiApi::load(&lib),
        #[cfg(feature = "audio")]
        audio: audio::AudioApi::load(&lib),
        find_decoder: load_symbol(&lib, b"avcodec_find_decoder\0")?,
        find_decoder_by_name: load_symbol(&lib, b"avcodec_find_decoder_by_name\0")?,
        alloc_context3: load_symbol(&lib, b"avcodec_alloc_context3\0")?,
        parameters_to_context: load_symbol(&lib, b"avcodec_parameters_to_context\0")?,
        open2: load_symbol(&lib, b"avcodec_open2\0")?,
        send_packet: load_symbol(&lib, b"avcodec_send_packet\0")?,
        receive_frame: load_symbol(&lib, b"avcodec_receive_frame\0")?,
        flush_buffers: load_symbol(&lib, b"avcodec_flush_buffers\0")?,
        free_context: load_symbol(&lib, b"avcodec_free_context\0")?,
        packet_alloc: load_symbol(&lib, b"av_packet_alloc\0")?,
        new_packet: load_symbol(&lib, b"av_new_packet\0")?,
        packet_unref: load_symbol(&lib, b"av_packet_unref\0")?,
        packet_free: load_symbol(&lib, b"av_packet_free\0")?,
        frame_alloc: load_symbol(&lib, b"av_frame_alloc\0")?,
        frame_unref: load_symbol(&lib, b"av_frame_unref\0")?,
        frame_free: load_symbol(&lib, b"av_frame_free\0")?,
        #[cfg(feature = "video")]
        frame_get_plane_buffer: load_symbol(&lib, b"av_frame_get_plane_buffer\0")?,
        #[cfg(feature = "video")]
        opt_get_int: load_symbol(&lib, b"av_opt_get_int\0")?,
        _lib: lib,
    })
}

fn load_api() -> Result<&'static Api, AvcodecError> {
    API.get_or_init(|| {
        let mut last = AvcodecError::Unavailable("no libavcodec library found".to_owned());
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

/// One opened `libavcodec` decoder with the packet and frame it reuses.
struct Session {
    api: &'static Api,
    ctx: *mut c_void,
    packet: *mut AvPacketHead,
    frame: *mut c_void,
}

// SAFETY: `Session` owns its decoder context, packet, and frame exclusively.
unsafe impl Send for Session {}

/// The leading `AVFrame` fields both supported `libavutil` layouts share.
#[cfg_attr(
    not(all(feature = "video", feature = "audio")),
    expect(
        dead_code,
        reason = "video reads the picture fields, audio the sample fields"
    )
)]
struct FrameFields {
    data: [*mut u8; 8],
    data_ptr: *const *mut u8,
    linesize: [c_int; 8],
    extended_data: *mut *mut u8,
    width: c_int,
    height: c_int,
    nb_samples: c_int,
    format: c_int,
    pts: i64,
}

impl Session {
    /// Opens the native decoder `name`; `configure` runs on the allocated
    /// context before `avcodec_open2`.
    fn open(
        name: &CStr,
        configure: impl FnOnce(&Api, *mut c_void) -> Result<(), AvcodecError>,
    ) -> Result<Self, AvcodecError> {
        let api = load_api()?;
        // SAFETY: `name` is a valid NUL-terminated C string.
        let codec = unsafe { (api.find_decoder_by_name)(name.as_ptr()) };
        if codec.is_null() {
            return Err(AvcodecError::Unavailable(format!(
                "missing '{}' decoder",
                name.to_string_lossy()
            )));
        }
        Self::open_codec(api, codec, configure)
    }

    /// Opens the decoder for `codec_id` and copies stream parameters from `codecpar`.
    ///
    /// # Safety
    /// `codecpar` must point to a valid `AVCodecParameters` created by a
    /// library whose `libavcodec` ABI major version equals `avcodec_major`.
    unsafe fn open_from_parameters(
        codec_id: c_int,
        codecpar: *const c_void,
        avcodec_major: u32,
    ) -> Result<Self, AvcodecError> {
        let api = load_api()?;
        if api.avcodec_major != avcodec_major {
            return Err(AvcodecError::Unavailable(format!(
                "libavcodec ABI mismatch: loaded {}, demuxer {}",
                api.avcodec_major, avcodec_major
            )));
        }
        if codecpar.is_null() {
            return Err(AvcodecError::Call {
                what: "avcodec_parameters_to_context",
                code: -libc::EINVAL,
            });
        }
        // SAFETY: pure lookup by AVCodecID.
        let codec = unsafe { (api.find_decoder)(codec_id) };
        if codec.is_null() {
            return Err(AvcodecError::Unavailable(format!(
                "missing decoder for codec id {codec_id}"
            )));
        }
        Self::open_codec(api, codec, |api, ctx| {
            // SAFETY: `ctx` is an unopened AVCodecContext and `codecpar` matches `api.avcodec_major`.
            let copied = unsafe { (api.parameters_to_context)(ctx, codecpar) };
            if copied < 0 {
                return Err(AvcodecError::Call {
                    what: "avcodec_parameters_to_context",
                    code: copied,
                });
            }
            Ok(())
        })
    }

    fn open_codec(
        api: &'static Api,
        codec: *const c_void,
        configure: impl FnOnce(&Api, *mut c_void) -> Result<(), AvcodecError>,
    ) -> Result<Self, AvcodecError> {
        // SAFETY: `codec` is non-null.
        let ctx = unsafe { (api.alloc_context3)(codec) };
        if ctx.is_null() {
            return Err(AvcodecError::Call {
                what: "avcodec_alloc_context3",
                code: -libc::ENOMEM,
            });
        }
        let mut session = Self {
            api,
            ctx,
            packet: ptr::null_mut(),
            frame: ptr::null_mut(),
        };
        configure(api, ctx)?;
        // SAFETY: `ctx` was allocated for `codec` and is not yet opened.
        let opened = unsafe { (api.open2)(ctx, codec, ptr::null_mut()) };
        if opened < 0 {
            return Err(AvcodecError::Call {
                what: "avcodec_open2",
                code: opened,
            });
        }
        // SAFETY: allocates an empty AVPacket and an empty AVFrame.
        (session.packet, session.frame) = unsafe { ((api.packet_alloc)(), (api.frame_alloc)()) };
        if session.packet.is_null() || session.frame.is_null() {
            return Err(AvcodecError::Call {
                what: "av_packet_alloc/av_frame_alloc",
                code: -libc::ENOMEM,
            });
        }
        Ok(session)
    }

    fn send(&mut self, pts: i64, bytes: &[u8]) -> Result<SendStatus, AvcodecError> {
        if bytes.is_empty() {
            return Ok(SendStatus::Accepted);
        }
        if bytes.len() > MAX_PACKET_BYTES {
            return Err(AvcodecError::Call {
                what: "packet too large",
                code: -libc::EINVAL,
            });
        }
        let len = c_int::try_from(bytes.len()).map_err(|_| AvcodecError::Call {
            what: "packet length overflow",
            code: -libc::EINVAL,
        })?;
        // SAFETY: `self.packet` is owned and unreferenced between calls.
        unsafe {
            (self.api.packet_unref)(self.packet);
            let alloc = (self.api.new_packet)(self.packet, len);
            if alloc < 0 {
                return Err(AvcodecError::Call {
                    what: "av_new_packet",
                    code: alloc,
                });
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), (*self.packet).data, bytes.len());
            (*self.packet).pts = pts;
            (*self.packet).dts = AV_NOPTS_VALUE;
        }
        // SAFETY: `self.ctx` is open and `self.packet` holds `bytes`.
        let sent = unsafe { (self.api.send_packet)(self.ctx, self.packet) };
        // SAFETY: release our reference to packet buffer immediately.
        unsafe { (self.api.packet_unref)(self.packet) };
        if sent == -libc::EAGAIN {
            return Ok(SendStatus::Full);
        }
        if sent < 0 {
            return Err(AvcodecError::Call {
                what: "avcodec_send_packet",
                code: sent,
            });
        }
        Ok(SendStatus::Accepted)
    }

    #[cfg(feature = "video")]
    fn send_eof(&mut self) -> Result<(), AvcodecError> {
        // SAFETY: sending NULL packet enters libavcodec drain mode.
        let sent = unsafe { (self.api.send_packet)(self.ctx, ptr::null()) };
        if sent < 0 && sent != AVERROR_EOF {
            return Err(AvcodecError::Call {
                what: "avcodec_send_packet(flush)",
                code: sent,
            });
        }
        Ok(())
    }

    /// Fills `self.frame` with the next decoded frame, returning `false` when
    /// none is ready. At EOF the decoder is flushed so it accepts new packets.
    fn receive(&mut self) -> Result<bool, AvcodecError> {
        // SAFETY: `self.ctx` is open and `self.frame` is valid.
        let got = unsafe { (self.api.receive_frame)(self.ctx, self.frame) };
        if got == -libc::EAGAIN {
            return Ok(false);
        }
        if got == AVERROR_EOF {
            self.flush();
            return Ok(false);
        }
        if got < 0 {
            return Err(AvcodecError::Call {
                what: "avcodec_receive_frame",
                code: got,
            });
        }
        Ok(true)
    }

    fn flush(&mut self) {
        // SAFETY: resets the open decoder's internal state.
        unsafe { (self.api.flush_buffers)(self.ctx) };
    }

    fn unref_frame(&mut self) {
        // SAFETY: releases the buffers of the frame filled by `receive`.
        unsafe { (self.api.frame_unref)(self.frame) };
    }

    #[cfg(feature = "video")]
    fn ctx_opt_int(&self, name: &CStr) -> Option<i64> {
        let mut value = 0i64;
        // SAFETY: `self.ctx` is an open `AVCodecContext` (an AVOptions-enabled struct)
        // and `name` is a valid NUL-terminated C string.
        let status = unsafe { (self.api.opt_get_int)(self.ctx, name.as_ptr(), 0, &raw mut value) };
        (status >= 0).then_some(value)
    }

    fn frame_fields(&self) -> FrameFields {
        // SAFETY: `self.frame` was just filled by `avcodec_receive_frame` and matches
        // the `libavutil` major version verified at load time.
        unsafe {
            match self.api.frame_layout {
                FrameLayout::V60 => {
                    let f = &*self.frame.cast::<AvFrameHeadV60>();
                    FrameFields {
                        data: f.data,
                        data_ptr: (&raw const f.data).cast(),
                        linesize: f.linesize,
                        extended_data: f.extended_data,
                        width: f.width,
                        height: f.height,
                        nb_samples: f.nb_samples,
                        format: f.format,
                        pts: f.pts,
                    }
                }
                FrameLayout::V59 => {
                    let f = &*self.frame.cast::<AvFrameHeadV59>();
                    FrameFields {
                        data: f.data,
                        data_ptr: (&raw const f.data).cast(),
                        linesize: f.linesize,
                        extended_data: f.extended_data,
                        width: f.width,
                        height: f.height,
                        nb_samples: f.nb_samples,
                        format: f.format,
                        pts: f.pts,
                    }
                }
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: frees the libavcodec objects owned by `self`; each free
        // function ignores a null pointer.
        unsafe {
            (self.api.frame_free)(&raw mut self.frame);
            (self.api.packet_free)(&raw mut self.packet);
            (self.api.free_context)(&raw mut self.ctx);
        }
    }
}

#[cfg(test)]
mod tests;
