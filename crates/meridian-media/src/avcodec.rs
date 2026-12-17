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

#[cfg(feature = "audio")]
pub use audio::AvcodecAudio;

use std::{
    ffi::{CStr, c_char, c_int, c_uint, c_void},
    ptr,
    sync::OnceLock,
};

#[cfg(feature = "video")]
use crate::planes::{Chroma, Colour, Plane, Planes, Siting};

const LIBRARIES: [&str; 6] = [
    "libavcodec.so.63",
    "libavcodec.so.62",
    "libavcodec.so.61",
    "libavcodec.so.60",
    "libavcodec.so.59",
    "libavcodec.so.58",
];

#[cfg(feature = "video")]
const MAX_DIMENSION: u32 = 16_384;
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

#[cfg(feature = "video")]
struct PixFmts(Vec<(c_int, PixSpec)>);

#[cfg(feature = "video")]
const PIX_SPECS: &[(&CStr, PixSpec)] = &[
    (
        c"yuv420p",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"yuvj420p",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 8,
            full_range: true,
        },
    ),
    (
        c"yuv420p9le",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 9,
            full_range: false,
        },
    ),
    (
        c"yuv420p10le",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 10,
            full_range: false,
        },
    ),
    (
        c"yuv420p12le",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 12,
            full_range: false,
        },
    ),
    (
        c"yuv420p14le",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 14,
            full_range: false,
        },
    ),
    (
        c"yuv420p16le",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 16,
            full_range: false,
        },
    ),
    (
        c"yuva420p",
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"yuv422p",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"yuvj422p",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 8,
            full_range: true,
        },
    ),
    (
        c"yuv422p9le",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 9,
            full_range: false,
        },
    ),
    (
        c"yuv422p10le",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 10,
            full_range: false,
        },
    ),
    (
        c"yuv422p12le",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 12,
            full_range: false,
        },
    ),
    (
        c"yuv422p14le",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 14,
            full_range: false,
        },
    ),
    (
        c"yuv422p16le",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 16,
            full_range: false,
        },
    ),
    (
        c"yuva422p",
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"yuv444p",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"yuvj444p",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 8,
            full_range: true,
        },
    ),
    (
        c"yuv444p9le",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 9,
            full_range: false,
        },
    ),
    (
        c"yuv444p10le",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 10,
            full_range: false,
        },
    ),
    (
        c"yuv444p12le",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 12,
            full_range: false,
        },
    ),
    (
        c"yuv444p14le",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 14,
            full_range: false,
        },
    ),
    (
        c"yuv444p16le",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 16,
            full_range: false,
        },
    ),
    (
        c"yuva444p",
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 8,
            full_range: false,
        },
    ),
    (
        c"gray",
        PixSpec::PlanarYuv {
            layout: Chroma::Mono,
            depth: 8,
            full_range: true,
        },
    ),
    (
        c"gray10le",
        PixSpec::PlanarYuv {
            layout: Chroma::Mono,
            depth: 10,
            full_range: true,
        },
    ),
    (
        c"gray12le",
        PixSpec::PlanarYuv {
            layout: Chroma::Mono,
            depth: 12,
            full_range: true,
        },
    ),
    (
        c"gray16le",
        PixSpec::PlanarYuv {
            layout: Chroma::Mono,
            depth: 16,
            full_range: true,
        },
    ),
    (
        c"nv12",
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: false,
        },
    ),
    (
        c"nv21",
        PixSpec::SemiPlanar {
            swap_uv: true,
            msb_u16: false,
        },
    ),
    (
        c"p010le",
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: true,
        },
    ),
    (
        c"p012le",
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: true,
        },
    ),
    (
        c"p016le",
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: true,
        },
    ),
    (c"gbrp", PixSpec::PlanarGbr { depth: 8 }),
    (c"gbrp10le", PixSpec::PlanarGbr { depth: 10 }),
    (c"gbrp12le", PixSpec::PlanarGbr { depth: 12 }),
    (c"gbrp16le", PixSpec::PlanarGbr { depth: 16 }),
    (c"gbrap", PixSpec::PlanarGbr { depth: 8 }),
    (c"rgb24", PixSpec::PackedRgb(PackedRgbLayout::Rgb24)),
    (c"bgr24", PixSpec::PackedRgb(PackedRgbLayout::Bgr24)),
    (c"rgba", PixSpec::PackedRgb(PackedRgbLayout::Rgba)),
    (c"rgb0", PixSpec::PackedRgb(PackedRgbLayout::Rgba)),
    (c"bgra", PixSpec::PackedRgb(PackedRgbLayout::Bgra)),
    (c"bgr0", PixSpec::PackedRgb(PackedRgbLayout::Bgra)),
    (c"argb", PixSpec::PackedRgb(PackedRgbLayout::Argb)),
    (c"0rgb", PixSpec::PackedRgb(PackedRgbLayout::Argb)),
    (c"abgr", PixSpec::PackedRgb(PackedRgbLayout::Abgr)),
    (c"0bgr", PixSpec::PackedRgb(PackedRgbLayout::Abgr)),
];

/// Channel ordering of packed 24- or 32-bit RGB frames from `libavcodec`.
#[cfg(feature = "video")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedRgbLayout {
    Rgb24,
    Bgr24,
    Rgba,
    Bgra,
    Argb,
    Abgr,
}

#[cfg(feature = "video")]
impl PackedRgbLayout {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb24 | Self::Bgr24 => 3,
            Self::Rgba | Self::Bgra | Self::Argb | Self::Abgr => 4,
        }
    }
}

/// Decoded picture yielded by [`AvcodecVideo::receive_picture`].
#[cfg(feature = "video")]
#[derive(Debug, Clone, Copy)]
pub enum AvcodecPicture<'a> {
    Yuv(Planes<'a>),
    SemiPlanar {
        luma: Plane<'a>,
        uv: Plane<'a>,
        swap_uv: bool,
        /// MSB-aligned 16-bit samples (`p010le`, `p012le`, `p016le`).
        msb_u16: bool,
        colour: Colour,
    },
    PlanarGbr {
        green: Plane<'a>,
        blue: Plane<'a>,
        red: Plane<'a>,
        depth: u8,
    },
    PackedRgb {
        plane: Plane<'a>,
        layout: PackedRgbLayout,
        flipped: bool,
    },
}

#[cfg(feature = "video")]
impl AvcodecPicture<'_> {
    #[must_use]
    pub const fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Yuv(planes) => (planes.luma.width, planes.luma.height),
            Self::SemiPlanar { luma, .. } => (luma.width, luma.height),
            Self::PlanarGbr { green, .. } => (green.width, green.height),
            Self::PackedRgb { plane, .. } => (plane.width, plane.height),
        }
    }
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

#[cfg(feature = "video")]
fn resolve_pix_fmts(lib: &libloading::Library) -> Result<PixFmts, AvcodecError> {
    let get_pix_fmt: unsafe extern "C" fn(*const c_char) -> c_int =
        load_symbol(lib, b"av_get_pix_fmt\0")?;
    let mut entries = Vec::with_capacity(PIX_SPECS.len());
    for &(name, spec) in PIX_SPECS {
        // SAFETY: `name` is a static NUL-terminated ASCII pixel format name.
        let id = unsafe { get_pix_fmt(name.as_ptr()) };
        if id >= 0 {
            entries.push((id, spec));
        }
    }
    Ok(PixFmts(entries))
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

/// Whether `libavcodec` with its native `"h264"` software decoder can be loaded.
#[cfg(feature = "video")]
#[must_use]
pub fn h264_available() -> bool {
    load_api().is_ok_and(|api| api.has_decoder(c"h264"))
}

/// Generic software video decoder backed by runtime-loaded `libavcodec`.
///
/// Supports arbitrary codecs opened by name or from an `AVCodecParameters`
/// stream (`avcodec_find_decoder` + `avcodec_parameters_to_context`) and yields
/// planar YUV (8..=16-bit 4:2:0/4:2:2/4:4:4/gray), semi-planar NV12/NV21/P010,
/// planar GBRP, and packed RGB frames.
#[cfg(feature = "video")]
pub struct AvcodecVideo {
    session: Session,
}

#[cfg(feature = "video")]
impl AvcodecVideo {
    /// Opens the `libavcodec` decoder named `name` (for example `c"h264"`,
    /// `c"hevc"`, `c"vp9"`, `c"av1"`).
    ///
    /// # Errors
    /// When `libavcodec` or decoder `name` cannot be loaded or opened.
    pub fn open_by_name(name: &CStr) -> Result<Self, AvcodecError> {
        Ok(Self {
            session: Session::open(name, |_, _| Ok(()))?,
        })
    }

    /// Opens the decoder for `codec_id` configured with `codecpar`.
    ///
    /// # Safety
    /// `codecpar` must point to a valid `AVCodecParameters` matching `avcodec_major`.
    pub(crate) unsafe fn open_from_parameters(
        codec_id: c_int,
        codecpar: *const c_void,
        avcodec_major: u32,
    ) -> Result<Self, AvcodecError> {
        Ok(Self {
            // SAFETY: upheld by caller.
            session: unsafe { Session::open_from_parameters(codec_id, codecpar, avcodec_major)? },
        })
    }

    /// Submits one encoded packet with presentation timestamp `pts`.
    ///
    /// # Errors
    /// When `libavcodec` rejects the packet or allocation fails.
    pub fn send_packet(&mut self, pts: i64, picture: &[u8]) -> Result<SendStatus, AvcodecError> {
        self.session.send(pts, picture)
    }

    /// Enters drain mode so buffered reordered frames can be pulled with
    /// [`Self::receive_picture`].
    ///
    /// # Errors
    /// When `libavcodec` rejects the drain signal.
    pub fn send_eof(&mut self) -> Result<(), AvcodecError> {
        self.session.send_eof()
    }

    /// Resets internal decoder buffers (for example after a seek).
    pub fn flush(&mut self) {
        self.session.flush();
    }

    /// Pulls at most one decoded picture in any supported pixel format and
    /// passes it to `on_frame`.
    ///
    /// # Errors
    /// When `libavcodec` returns a decode error or an unsupported pixel format.
    pub fn receive_picture<T, E>(
        &mut self,
        fallback_pts: i64,
        on_frame: impl FnOnce(&AvcodecPicture<'_>, i64) -> Result<T, E>,
    ) -> Result<Option<Result<T, E>>, AvcodecError> {
        if !self.session.receive()? {
            return Ok(None);
        }
        let res = emit_current_picture(&self.session, fallback_pts, on_frame);
        self.session.unref_frame();
        res.map(Some)
    }
}

/// Software H.264 decoder backed by runtime-loaded `libavcodec`'s native `"h264"`
/// decoder (supporting Baseline, Main, High, High 10, 8x8dct, scaling lists, and B-frames).
#[cfg(feature = "video")]
pub struct AvcodecH264 {
    video: AvcodecVideo,
}

#[cfg(feature = "video")]
impl AvcodecH264 {
    /// Opens `libavcodec`'s native `"h264"` software decoder.
    ///
    /// # Errors
    /// When `libavcodec` or its native `"h264"` decoder cannot be loaded or opened.
    pub fn new() -> Result<Self, AvcodecError> {
        Ok(Self {
            video: AvcodecVideo::open_by_name(c"h264")?,
        })
    }

    /// Submits one Annex B H.264 packet with presentation timestamp `pts`.
    ///
    /// Returns [`SendStatus::Full`] without consuming the packet if internal
    /// decoded frames must be drained with [`Self::receive_frame`] first.
    ///
    /// # Errors
    /// When `libavcodec` rejects the packet or allocation fails.
    pub fn send_packet(&mut self, pts: i64, picture: &[u8]) -> Result<SendStatus, AvcodecError> {
        self.video.send_packet(pts, picture)
    }

    /// Enters drain mode so buffered reordered frames (e.g. B-frames) can be
    /// pulled with [`Self::receive_frame`].
    ///
    /// # Errors
    /// When `libavcodec` rejects the drain signal.
    pub fn send_eof(&mut self) -> Result<(), AvcodecError> {
        self.video.send_eof()
    }

    /// Pulls at most one decoded planar YUV picture and passes its planes and PTS to `on_frame`.
    ///
    /// Automatically calls `avcodec_flush_buffers` once EOF is reached so the
    /// decoder can accept new packets after draining.
    ///
    /// # Errors
    /// When `libavcodec` returns a decode error or a non-YUV/unsupported frame layout.
    pub fn receive_frame<T, E>(
        &mut self,
        fallback_pts: i64,
        on_frame: impl FnOnce(&Planes<'_>, i64) -> Result<T, E>,
    ) -> Result<Option<Result<T, E>>, AvcodecError> {
        if !self.video.session.receive()? {
            return Ok(None);
        }
        let head = self.video.session.frame_fields();
        let res = match build_picture(&self.video.session.api.pix, &head, None) {
            Ok((AvcodecPicture::Yuv(planes), pts)) => {
                let resolved_pts = if pts == AV_NOPTS_VALUE {
                    fallback_pts
                } else {
                    pts
                };
                Ok(on_frame(&planes, resolved_pts))
            }
            Ok(_) => Err(AvcodecError::UnsupportedFrame(head.format)),
            Err(err) => Err(err),
        };
        self.video.session.unref_frame();
        res.map(Some)
    }
}

#[cfg(feature = "video")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PixSpec {
    PlanarYuv {
        layout: Chroma,
        depth: u8,
        full_range: bool,
    },
    SemiPlanar {
        swap_uv: bool,
        msb_u16: bool,
    },
    PlanarGbr {
        depth: u8,
    },
    PackedRgb(PackedRgbLayout),
}

#[cfg(feature = "video")]
fn emit_current_picture<T, E>(
    session: &Session,
    fallback_pts: i64,
    on_frame: impl FnOnce(&AvcodecPicture<'_>, i64) -> Result<T, E>,
) -> Result<Result<T, E>, AvcodecError> {
    let head = session.frame_fields();
    let plane0_buf = frame_plane_buffer(session, 0);
    let (picture, raw_pts) = build_picture(&session.api.pix, &head, plane0_buf)?;
    let pts = if raw_pts == AV_NOPTS_VALUE {
        fallback_pts
    } else {
        raw_pts
    };
    Ok(on_frame(&picture, pts))
}

#[cfg(feature = "video")]
fn frame_plane_buffer(session: &Session, plane: c_int) -> Option<(*const u8, usize)> {
    // SAFETY: `session.frame` is a valid decoded `AVFrame` until `av_frame_unref`.
    let buf = unsafe { (session.api.frame_get_plane_buffer)(session.frame.cast_const(), plane) };
    if buf.is_null() {
        return None;
    }
    // SAFETY: `buf` is a non-null `AVBufferRef` owned by `session.frame`.
    let (data, size) = unsafe { ((*buf).data.cast_const(), (*buf).size) };
    (!data.is_null()).then_some((data, size))
}

#[cfg(feature = "video")]
fn build_picture<'a>(
    pix: &PixFmts,
    head: &FrameFields,
    plane0_buf: Option<(*const u8, usize)>,
) -> Result<(AvcodecPicture<'a>, i64), AvcodecError> {
    let dims = validated_dimensions(head.width, head.height, head.format)?;
    let picture = match resolve_pix_spec(pix, head.format)? {
        PixSpec::PlanarYuv {
            layout,
            depth,
            full_range,
        } => build_planar_yuv(head, dims, layout, depth, full_range)?,
        PixSpec::SemiPlanar { swap_uv, msb_u16 } => {
            build_semi_planar(head, dims, swap_uv, msb_u16)?
        }
        PixSpec::PlanarGbr { depth } => build_planar_gbr(head, dims, depth)?,
        PixSpec::PackedRgb(layout) => {
            let (plane, flipped) = slice_packed_rgb_plane(
                head.data[0],
                head.linesize[0],
                dims,
                layout.bytes_per_pixel(),
                head.format,
                plane0_buf,
            )?;
            AvcodecPicture::PackedRgb {
                plane,
                layout,
                flipped,
            }
        }
    };
    Ok((picture, head.pts))
}

#[cfg(feature = "video")]
fn build_planar_yuv<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    layout: Chroma,
    depth: u8,
    full_range: bool,
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if depth > 8 { 2usize } else { 1usize };
    let luma = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
    )?;
    let chroma = slice_chroma_planes(head, (width, height), layout, bps)?;
    Ok(AvcodecPicture::Yuv(Planes {
        luma,
        chroma,
        layout,
        depth,
        siting: Siting::Left,
        colour: default_colour(height, full_range),
    }))
}

#[cfg(feature = "video")]
fn build_semi_planar<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    swap_uv: bool,
    msb_u16: bool,
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if msb_u16 { 2usize } else { 1usize };
    let luma = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
    )?;
    let uv = slice_plane(
        head.data[1],
        head.linesize[1],
        width.div_ceil(2),
        height.div_ceil(2),
        bps * 2,
        head.format,
    )?;
    Ok(AvcodecPicture::SemiPlanar {
        luma,
        uv,
        swap_uv,
        msb_u16,
        colour: default_colour(height, false),
    })
}

#[cfg(feature = "video")]
fn build_planar_gbr<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    depth: u8,
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if depth > 8 { 2usize } else { 1usize };
    let green = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
    )?;
    let blue = slice_plane(
        head.data[1],
        head.linesize[1],
        width,
        height,
        bps,
        head.format,
    )?;
    let red = slice_plane(
        head.data[2],
        head.linesize[2],
        width,
        height,
        bps,
        head.format,
    )?;
    Ok(AvcodecPicture::PlanarGbr {
        green,
        blue,
        red,
        depth,
    })
}

#[cfg(feature = "video")]
fn default_colour(height: u32, full_range: bool) -> Colour {
    Colour {
        full_range,
        // BT.709 for HD (>= 720p), BT.601 for SD.
        matrix: if height >= 720 { 1 } else { 6 },
        ..Colour::default()
    }
}

#[cfg(feature = "video")]
fn slice_chroma_planes<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    layout: Chroma,
    bytes_per_sample: usize,
) -> Result<Option<[Plane<'a>; 2]>, AvcodecError> {
    if layout == Chroma::Mono {
        return Ok(None);
    }
    let (cw, ch) = match layout {
        Chroma::Half => (width.div_ceil(2), height.div_ceil(2)),
        Chroma::HalfWidth => (width.div_ceil(2), height),
        Chroma::Full | Chroma::Mono => (width, height),
    };
    let u = slice_plane(
        head.data[1],
        head.linesize[1],
        cw,
        ch,
        bytes_per_sample,
        head.format,
    )?;
    let v = slice_plane(
        head.data[2],
        head.linesize[2],
        cw,
        ch,
        bytes_per_sample,
        head.format,
    )?;
    Ok(Some([u, v]))
}

#[cfg(feature = "video")]
fn validated_dimensions(
    width_i: c_int,
    height_i: c_int,
    format: c_int,
) -> Result<(u32, u32), AvcodecError> {
    if format < 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let width = u32::try_from(width_i).map_err(|_| AvcodecError::UnsupportedFrame(format))?;
    let height = u32::try_from(height_i).map_err(|_| AvcodecError::UnsupportedFrame(format))?;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    Ok((width, height))
}

#[cfg(feature = "video")]
fn resolve_pix_spec(pix: &PixFmts, format: c_int) -> Result<PixSpec, AvcodecError> {
    if format < 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    pix.0
        .iter()
        .find_map(|&(id, spec)| (id == format).then_some(spec))
        .ok_or(AvcodecError::UnsupportedFrame(format))
}

#[cfg(feature = "video")]
fn slice_packed_rgb_plane<'a>(
    ptr: *mut u8,
    stride_i: c_int,
    (width, height): (u32, u32),
    bytes_per_pixel: usize,
    format: c_int,
    plane_buf: Option<(*const u8, usize)>,
) -> Result<(Plane<'a>, bool), AvcodecError> {
    if stride_i >= 0 {
        let plane = slice_plane(ptr, stride_i, width, height, bytes_per_pixel, format)?;
        return Ok((plane, false));
    }
    if ptr.is_null() {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let stride = stride_i.unsigned_abs() as usize;
    let row_bytes = (width as usize)
        .checked_mul(bytes_per_pixel)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    if stride < row_bytes {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let len = stride
        .checked_mul(height as usize)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let back_offset = stride
        .checked_mul((height as usize).saturating_sub(1))
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let (buf_data, buf_size) = plane_buf.ok_or(AvcodecError::UnsupportedFrame(format))?;
    let base_addr = (ptr as usize)
        .checked_sub(back_offset)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let buf_start = buf_data as usize;
    let buf_end = buf_start
        .checked_add(buf_size)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let needed_end = base_addr
        .checked_add(len)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    if base_addr < buf_start || needed_end > buf_end {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    // SAFETY: `base_addr..needed_end` lies within the frame's validated `AVBufferRef`.
    let samples = unsafe { std::slice::from_raw_parts(ptr.sub(back_offset).cast_const(), len) };
    Ok((
        Plane {
            samples,
            stride,
            width,
            height,
        },
        true,
    ))
}

#[cfg(feature = "video")]
fn slice_plane<'a>(
    ptr: *mut u8,
    stride_i: c_int,
    width: u32,
    height: u32,
    bytes_per_sample: usize,
    format: c_int,
) -> Result<Plane<'a>, AvcodecError> {
    if ptr.is_null() || stride_i <= 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let stride = stride_i as usize;
    let row_bytes = (width as usize)
        .checked_mul(bytes_per_sample)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    if stride < row_bytes {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let len = stride
        .checked_mul(height as usize)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    // SAFETY: `ptr` points to an `AVFrame` plane valid until `av_frame_unref`, with
    // `stride * height` readable bytes.
    let samples = unsafe { std::slice::from_raw_parts(ptr.cast_const(), len) };
    Ok(Plane {
        samples,
        stride,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "video")]
    fn sample_pix_fmts() -> PixFmts {
        let lookup = |name: &CStr| -> c_int {
            match name.to_bytes() {
                b"yuv420p" => 0,
                b"yuv422p10le" => 64,
                b"yuv444p10le" => 68,
                b"yuv420p12le" => 123,
                b"nv12" => 23,
                b"p010le" => 158,
                b"gbrp" => 71,
                b"rgb24" => 2,
                _ => -1,
            }
        };
        PixFmts(
            PIX_SPECS
                .iter()
                .filter_map(|&(name, spec)| {
                    let id = lookup(name);
                    (id >= 0).then_some((id, spec))
                })
                .collect(),
        )
    }

    #[test]
    #[cfg(feature = "video")]
    fn frame_validation_rejects_bad_dimensions_formats_and_planes() {
        let pix = sample_pix_fmts();
        assert_eq!(
            resolve_pix_spec(&pix, 64).expect("yuv422p10le"),
            PixSpec::PlanarYuv {
                layout: Chroma::HalfWidth,
                depth: 10,
                full_range: false,
            }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 68).expect("yuv444p10le"),
            PixSpec::PlanarYuv {
                layout: Chroma::Full,
                depth: 10,
                full_range: false,
            }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 123).expect("yuv420p12le"),
            PixSpec::PlanarYuv {
                layout: Chroma::Half,
                depth: 12,
                full_range: false,
            }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 23).expect("nv12"),
            PixSpec::SemiPlanar {
                swap_uv: false,
                msb_u16: false,
            }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 158).expect("p010le"),
            PixSpec::SemiPlanar {
                swap_uv: false,
                msb_u16: true,
            }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 71).expect("gbrp"),
            PixSpec::PlanarGbr { depth: 8 }
        );
        assert_eq!(
            resolve_pix_spec(&pix, 2).expect("rgb24"),
            PixSpec::PackedRgb(PackedRgbLayout::Rgb24)
        );
        assert!(matches!(
            resolve_pix_spec(&pix, 999),
            Err(AvcodecError::UnsupportedFrame(999))
        ));
        assert!(matches!(
            resolve_pix_spec(&pix, -1),
            Err(AvcodecError::UnsupportedFrame(-1))
        ));
        assert!(matches!(
            validated_dimensions(0, 16, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));
        assert!(matches!(
            validated_dimensions(-4, 16, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));
        assert!(matches!(
            validated_dimensions(MAX_DIMENSION.cast_signed() + 1, 16, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));

        let mut buf = [0u8; 32];
        assert!(matches!(
            slice_plane(ptr::null_mut(), 8, 8, 4, 1, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));
        assert!(matches!(
            slice_plane(buf.as_mut_ptr(), 0, 8, 4, 1, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));
        assert!(matches!(
            slice_plane(buf.as_mut_ptr(), 4, 8, 4, 1, 0),
            Err(AvcodecError::UnsupportedFrame(0))
        ));
        assert!(slice_plane(buf.as_mut_ptr(), 8, 8, 4, 1, 0).is_ok());
    }

    #[test]
    #[cfg(feature = "video")]
    fn packed_rgb_validates_bottom_up_negative_linesize_against_buffer_bounds() {
        let mut rgb = [0u8; 12]; // 2x2 BGR24, 6 bytes per row
        // SAFETY: `rgb` has 2 rows of 6 bytes; row 1 starts at offset 6.
        let bottom_row = unsafe { rgb.as_mut_ptr().add(6) };
        let (plane, flipped) = slice_packed_rgb_plane(
            bottom_row,
            -6,
            (2, 2),
            3,
            3,
            Some((rgb.as_ptr(), rgb.len())),
        )
        .expect("validated negative linesize succeeds");
        assert!(flipped);
        assert_eq!(plane.stride, 6);
        assert_eq!(plane.samples.len(), 12);
        assert!(slice_packed_rgb_plane(bottom_row, -6, (2, 2), 3, 3, None).is_err());
        assert!(
            slice_packed_rgb_plane(
                bottom_row,
                -6,
                (2, 2),
                3,
                3,
                Some((bottom_row.cast_const(), 6))
            )
            .is_err()
        );
    }

    #[test]
    fn soname_list_pins_explicit_major_versions() {
        assert_ne!(LIBRARIES.as_slice(), [""; 0]);
        for name in LIBRARIES {
            let major = name
                .strip_prefix("libavcodec.so.")
                .and_then(|suffix| suffix.parse::<u32>().ok());
            assert!(
                major.is_some_and(|ver| (58..=63).contains(&ver)),
                "unexpected unpinned libavcodec SONAME: {name}"
            );
        }
    }

    #[test]
    fn abi_version_gate_accepts_verified_majors_and_rejects_unknown() {
        for avcodec_major in 58..=63 {
            for avutil_major in 56..=59 {
                assert_eq!(
                    frame_layout_for_abi(avcodec_major, avutil_major).expect("verified v59 ABI"),
                    FrameLayout::V59
                );
            }
            for avutil_major in 60..=61 {
                assert_eq!(
                    frame_layout_for_abi(avcodec_major, avutil_major).expect("verified v60 ABI"),
                    FrameLayout::V60
                );
            }
        }
        for bad_avcodec in [0, 57, 64, 99] {
            assert!(matches!(
                frame_layout_for_abi(bad_avcodec, 60),
                Err(AvcodecError::Unavailable(_))
            ));
        }
        for bad_avutil in [0, 55, 62, 99] {
            assert!(matches!(
                frame_layout_for_abi(63, bad_avutil),
                Err(AvcodecError::Unavailable(_))
            ));
        }
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn packet_and_frame_heads_match_64bit_linux_abi() {
        assert_eq!(std::mem::offset_of!(AvPacketHead, buf), 0);
        assert_eq!(std::mem::offset_of!(AvPacketHead, pts), 8);
        assert_eq!(std::mem::offset_of!(AvPacketHead, dts), 16);
        assert_eq!(std::mem::offset_of!(AvPacketHead, data), 24);
        assert_eq!(std::mem::offset_of!(AvPacketHead, size), 32);

        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, data), 0);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, linesize), 64);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, extended_data), 96);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, width), 104);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, height), 108);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, nb_samples), 112);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, format), 116);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, key_frame), 120);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, pict_type), 124);
        assert_eq!(
            std::mem::offset_of!(AvFrameHeadV59, sample_aspect_ratio),
            128
        );
        assert_eq!(std::mem::offset_of!(AvFrameHeadV59, pts), 136);

        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, data), 0);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, linesize), 64);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, extended_data), 96);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, width), 104);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, height), 108);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, nb_samples), 112);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, format), 116);
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, pict_type), 120);
        assert_eq!(
            std::mem::offset_of!(AvFrameHeadV60, sample_aspect_ratio),
            124
        );
        assert_eq!(std::mem::offset_of!(AvFrameHeadV60, pts), 136);
    }
}
