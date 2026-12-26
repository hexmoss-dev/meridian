use std::ffi::{CStr, c_char, c_int, c_void};

use crate::planes::{Chroma, Colour, Plane, Planes, Siting};

use super::{
    AV_NOPTS_VALUE, AvcodecError, FrameFields, SendStatus, Session, load_api, load_symbol,
};

pub(super) const MAX_DIMENSION: u32 = 16_384;

pub(super) struct PixFmts(pub(super) Vec<(c_int, PixSpec)>);

pub(super) const PIX_SPECS: &[(&CStr, PixSpec)] = &[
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedRgbLayout {
    Rgb24,
    Bgr24,
    Rgba,
    Bgra,
    Argb,
    Abgr,
}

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

pub(super) fn resolve_pix_fmts(lib: &libloading::Library) -> Result<PixFmts, AvcodecError> {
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

/// Whether `libavcodec` with its native `"h264"` software decoder can be loaded.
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
pub struct AvcodecVideo {
    session: Session,
}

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
pub struct AvcodecH264 {
    video: AvcodecVideo,
}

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
        let plane_bufs = frame_plane_buffers(&self.video.session);
        let metadata = FrameColourMetadata::from_session(&self.video.session);
        let res = match build_picture(&self.video.session.api.pix, &head, plane_bufs, metadata) {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PixSpec {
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

fn emit_current_picture<T, E>(
    session: &Session,
    fallback_pts: i64,
    on_frame: impl FnOnce(&AvcodecPicture<'_>, i64) -> Result<T, E>,
) -> Result<Result<T, E>, AvcodecError> {
    let head = session.frame_fields();
    let plane_bufs = frame_plane_buffers(session);
    let metadata = FrameColourMetadata::from_session(session);
    let (picture, raw_pts) = build_picture(&session.api.pix, &head, plane_bufs, metadata)?;
    let pts = if raw_pts == AV_NOPTS_VALUE {
        fallback_pts
    } else {
        raw_pts
    };
    Ok(on_frame(&picture, pts))
}

fn frame_plane_buffers(session: &Session) -> [Option<(*const u8, usize)>; 3] {
    [
        frame_plane_buffer(session, 0),
        frame_plane_buffer(session, 1),
        frame_plane_buffer(session, 2),
    ]
}

#[derive(Clone, Copy, Default)]
struct FrameColourMetadata {
    primaries: Option<i64>,
    transfer: Option<i64>,
    colorspace: Option<i64>,
    color_range: Option<i64>,
    chroma_location: Option<i64>,
}

impl FrameColourMetadata {
    fn from_session(session: &Session) -> Self {
        Self {
            primaries: session.ctx_opt_int(c"color_primaries"),
            transfer: session.ctx_opt_int(c"color_trc"),
            colorspace: session.ctx_opt_int(c"colorspace"),
            color_range: session.ctx_opt_int(c"color_range"),
            chroma_location: session.ctx_opt_int(c"chroma_sample_location"),
        }
    }

    fn resolve(self, height: u32, format_full_range: bool) -> (Colour, Siting) {
        let fallback = default_colour(height, format_full_range);
        let primaries = self
            .primaries
            .and_then(|val| u8::try_from(val).ok())
            .filter(|&val| val != 0 && val != 2)
            .unwrap_or(fallback.primaries);
        let transfer = self
            .transfer
            .and_then(|val| u8::try_from(val).ok())
            .filter(|&val| val != 0 && val != 2)
            .unwrap_or(fallback.transfer);
        let matrix = self
            .colorspace
            .and_then(|val| u8::try_from(val).ok())
            .filter(|&val| val != 2)
            .unwrap_or(fallback.matrix);
        // AVColorRange: 0 = unspecified, 1 = MPEG (limited), 2 = JPEG (full).
        let full_range = match self.color_range {
            Some(2) => true,
            Some(1) => false,
            _ => fallback.full_range,
        };
        // AVChromaLocation: 1 = left, 2 = center, 3 = topleft.
        let siting = match self.chroma_location {
            Some(2) => Siting::Centre,
            Some(3) => Siting::TopLeft,
            _ => Siting::Left,
        };
        (
            Colour {
                primaries,
                transfer,
                matrix,
                full_range,
            },
            siting,
        )
    }
}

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

fn build_picture<'a>(
    pix: &PixFmts,
    head: &FrameFields,
    plane_bufs: [Option<(*const u8, usize)>; 3],
    metadata: FrameColourMetadata,
) -> Result<(AvcodecPicture<'a>, i64), AvcodecError> {
    let dims = validated_dimensions(head.width, head.height, head.format)?;
    let picture = match resolve_pix_spec(pix, head.format)? {
        PixSpec::PlanarYuv {
            layout,
            depth,
            full_range,
        } => {
            let (colour, siting) = metadata.resolve(dims.1, full_range);
            build_planar_yuv(head, dims, layout, depth, colour, siting, plane_bufs)?
        }
        PixSpec::SemiPlanar { swap_uv, msb_u16 } => {
            let (colour, _) = metadata.resolve(dims.1, false);
            build_semi_planar(head, dims, swap_uv, msb_u16, colour, plane_bufs)?
        }
        PixSpec::PlanarGbr { depth } => build_planar_gbr(head, dims, depth, plane_bufs)?,
        PixSpec::PackedRgb(layout) => {
            let (plane, flipped) = slice_packed_rgb_plane(
                head.data[0],
                head.linesize[0],
                dims,
                layout.bytes_per_pixel(),
                head.format,
                plane_bufs[0],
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

fn build_planar_yuv<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    layout: Chroma,
    depth: u8,
    colour: Colour,
    siting: Siting,
    plane_bufs: [Option<(*const u8, usize)>; 3],
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if depth > 8 { 2usize } else { 1usize };
    let luma = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
        plane_bufs[0],
    )?;
    let chroma = slice_chroma_planes(head, (width, height), layout, bps, plane_bufs)?;
    Ok(AvcodecPicture::Yuv(Planes {
        luma,
        chroma,
        layout,
        depth,
        siting,
        colour,
    }))
}

fn build_semi_planar<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    swap_uv: bool,
    msb_u16: bool,
    colour: Colour,
    plane_bufs: [Option<(*const u8, usize)>; 3],
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if msb_u16 { 2usize } else { 1usize };
    let luma = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
        plane_bufs[0],
    )?;
    let uv = slice_plane(
        head.data[1],
        head.linesize[1],
        width.div_ceil(2),
        height.div_ceil(2),
        bps * 2,
        head.format,
        plane_bufs[1],
    )?;
    Ok(AvcodecPicture::SemiPlanar {
        luma,
        uv,
        swap_uv,
        msb_u16,
        colour,
    })
}

fn build_planar_gbr<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    depth: u8,
    plane_bufs: [Option<(*const u8, usize)>; 3],
) -> Result<AvcodecPicture<'a>, AvcodecError> {
    let bps = if depth > 8 { 2usize } else { 1usize };
    let green = slice_plane(
        head.data[0],
        head.linesize[0],
        width,
        height,
        bps,
        head.format,
        plane_bufs[0],
    )?;
    let blue = slice_plane(
        head.data[1],
        head.linesize[1],
        width,
        height,
        bps,
        head.format,
        plane_bufs[1],
    )?;
    let red = slice_plane(
        head.data[2],
        head.linesize[2],
        width,
        height,
        bps,
        head.format,
        plane_bufs[2],
    )?;
    Ok(AvcodecPicture::PlanarGbr {
        green,
        blue,
        red,
        depth,
    })
}

fn default_colour(height: u32, full_range: bool) -> Colour {
    Colour {
        full_range,
        // BT.709 for HD (>= 720p), BT.601 for SD.
        matrix: if height >= 720 { 1 } else { 6 },
        ..Colour::default()
    }
}

fn slice_chroma_planes<'a>(
    head: &FrameFields,
    (width, height): (u32, u32),
    layout: Chroma,
    bytes_per_sample: usize,
    plane_bufs: [Option<(*const u8, usize)>; 3],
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
        plane_bufs[1],
    )?;
    let v = slice_plane(
        head.data[2],
        head.linesize[2],
        cw,
        ch,
        bytes_per_sample,
        head.format,
        plane_bufs[2],
    )?;
    Ok(Some([u, v]))
}

pub(super) fn validated_dimensions(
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

pub(super) fn resolve_pix_spec(pix: &PixFmts, format: c_int) -> Result<PixSpec, AvcodecError> {
    if format < 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    pix.0
        .iter()
        .find_map(|&(id, spec)| (id == format).then_some(spec))
        .ok_or(AvcodecError::UnsupportedFrame(format))
}

pub(super) fn slice_packed_rgb_plane<'a>(
    ptr: *mut u8,
    stride_i: c_int,
    (width, height): (u32, u32),
    bytes_per_pixel: usize,
    format: c_int,
    plane_buf: Option<(*const u8, usize)>,
) -> Result<(Plane<'a>, bool), AvcodecError> {
    if stride_i >= 0 {
        let plane = slice_plane(
            ptr,
            stride_i,
            width,
            height,
            bytes_per_pixel,
            format,
            plane_buf,
        )?;
        return Ok((plane, false));
    }
    if ptr.is_null() || width == 0 || height == 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let stride = stride_i.unsigned_abs() as usize;
    let back_offset = stride
        .checked_mul((height as usize) - 1)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let (buf_data, _) = plane_buf.ok_or(AvcodecError::UnsupportedFrame(format))?;
    let base_addr = (ptr as usize)
        .checked_sub(back_offset)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    if base_addr < buf_data as usize {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    // SAFETY: `base_addr >= buf_data` keeps the subtracted pointer inside the
    // `AVBufferRef` allocation; `slice_bounded_plane` validates the full span.
    let top_row = unsafe { ptr.sub(back_offset).cast_const() };
    let plane = slice_bounded_plane(
        top_row,
        stride,
        width,
        height,
        bytes_per_pixel,
        format,
        plane_buf,
    )?;
    Ok((plane, true))
}

pub(super) fn slice_plane<'a>(
    ptr: *mut u8,
    stride_i: c_int,
    width: u32,
    height: u32,
    bytes_per_sample: usize,
    format: c_int,
    plane_buf: Option<(*const u8, usize)>,
) -> Result<Plane<'a>, AvcodecError> {
    if stride_i <= 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    slice_bounded_plane(
        ptr.cast_const(),
        stride_i as usize,
        width,
        height,
        bytes_per_sample,
        format,
        plane_buf,
    )
}

fn slice_bounded_plane<'a>(
    base_ptr: *const u8,
    stride: usize,
    width: u32,
    height: u32,
    bytes_per_sample: usize,
    format: c_int,
    plane_buf: Option<(*const u8, usize)>,
) -> Result<Plane<'a>, AvcodecError> {
    if base_ptr.is_null() || width == 0 || height == 0 {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    let row_bytes = (width as usize)
        .checked_mul(bytes_per_sample)
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    if stride < row_bytes {
        return Err(AvcodecError::UnsupportedFrame(format));
    }
    // Only the last row's active pixels must reside inside the buffer; trailing
    // stride padding after the final row is not required by FFmpeg allocations.
    let len = stride
        .checked_mul((height as usize) - 1)
        .and_then(|rows| rows.checked_add(row_bytes))
        .ok_or(AvcodecError::UnsupportedFrame(format))?;
    let (buf_data, buf_size) = plane_buf.ok_or(AvcodecError::UnsupportedFrame(format))?;
    let base_addr = base_ptr as usize;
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
    let samples = unsafe { std::slice::from_raw_parts(base_ptr, len) };
    Ok(Plane {
        samples,
        stride,
        width,
        height,
    })
}
