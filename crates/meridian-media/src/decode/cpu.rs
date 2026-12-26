//! Decoding H.264 (openh264) and H.265 (libde265) on the CPU into
//! shared-memory XRGB8888 buffers, for clients without hardware decode or
//! linear dmabuf support.

#![expect(unsafe_code, reason = "memfd buffers are mapped with mmap")]

use std::{
    collections::VecDeque,
    io,
    os::fd::{AsRawFd, OwnedFd},
    ptr,
};

use rustix::{
    event::PollFlags,
    fs::{MemfdFlags, ftruncate, memfd_create},
};

use crate::{
    avcodec::{AvcodecPicture, AvcodecVideo, PackedRgbLayout, SendStatus},
    container::VideoCodec,
    cpu::Openh264Decoder,
    dav1d::{Dav1d, Dav1dError},
    de265::De265,
    nal::{self, Codec},
    planes::{Chroma, Colour, Plane, Planes},
    vpx::{VpxCodec, VpxDecoder},
};

use super::{DecodeBuffers, DecodeError, Decoder, Fed, ShmBuffer};

const BUFFERS: usize = 4;
/// Maximum video side allocated for CPU shm buffers (16K), bounding per-slot
/// memory before `memfd_create` / `mmap`.
const MAX_FRAME_DIM: u32 = 16_384;
/// Maximum bytes per decoded shm buffer (256 MiB).
const MAX_SHM_BYTES: usize = 256 << 20;

struct Mapped {
    at: *mut u8,
    length: usize,
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: mapped with `self.length` in `allocate_shm_buffers`.
        unsafe { libc::munmap(self.at.cast(), self.length) };
    }
}

enum Backend {
    Avcodec(AvcodecVideo),
    H264Openh264(Box<Openh264Decoder>),
    H265(De265),
    Av1(Dav1d),
    Vpx(VpxDecoder),
}

struct SlotPool {
    device: &'static str,
    size: (u32, u32),
    auto_resize: bool,
    buffers: Vec<ShmBuffer>,
    mapped: Vec<Mapped>,
    free: Vec<usize>,
    done: VecDeque<(usize, u64)>,
}

impl SlotPool {
    fn new(size: (u32, u32), device: &'static str) -> Result<Self, DecodeError> {
        let (buffers, mapped) = allocate_shm_buffers(size, device)?;
        Ok(Self {
            device,
            size,
            auto_resize: false,
            buffers,
            mapped,
            free: (0..BUFFERS).rev().collect(),
            done: VecDeque::new(),
        })
    }

    fn can_accept_frame(&self) -> bool {
        if self.auto_resize {
            self.free.len() == BUFFERS && self.done.is_empty()
        } else {
            !self.free.is_empty()
        }
    }

    fn prepare_slot(&mut self, actual: (u32, u32)) -> Result<Option<usize>, DecodeError> {
        if actual != self.size {
            if !self.auto_resize {
                return Err(DecodeError::SizeChanged);
            }
            if self.free.len() != BUFFERS || !self.done.is_empty() {
                return Ok(None);
            }
            let (buffers, mapped) = allocate_shm_buffers(actual, self.device)?;
            self.size = actual;
            self.buffers = buffers;
            self.mapped = mapped;
            self.free = (0..BUFFERS).rev().collect();
        }
        Ok(self.free.last().copied())
    }

    fn write_planes(&mut self, planes: &Planes<'_>, pts: u64) -> Result<bool, DecodeError> {
        let actual = (planes.luma.width, planes.luma.height);
        let Some(index) = self.prepare_slot(actual)? else {
            return Ok(false);
        };
        let mapped = &self.mapped[index];
        // SAFETY: buffer is in `self.free`, so the caller is not reading it,
        // and the mapping covers `mapped.length` bytes.
        let target = unsafe { std::slice::from_raw_parts_mut(mapped.at, mapped.length) };
        yuv_planes_to_bgrx(planes, target, self.size)?;
        self.free.pop();
        self.done.push_back((index, pts));
        Ok(true)
    }

    fn write_picture(
        &mut self,
        picture: &AvcodecPicture<'_>,
        pts: u64,
    ) -> Result<bool, DecodeError> {
        let actual = picture.dimensions();
        let Some(index) = self.prepare_slot(actual)? else {
            return Ok(false);
        };
        let mapped = &self.mapped[index];
        // SAFETY: buffer is in `self.free`, so the caller is not reading it,
        // and the mapping covers `mapped.length` bytes.
        let target = unsafe { std::slice::from_raw_parts_mut(mapped.at, mapped.length) };
        avcodec_picture_to_bgrx(picture, target, self.size)?;
        self.free.pop();
        self.done.push_back((index, pts));
        Ok(true)
    }

    fn clear_queued(&mut self) {
        while let Some((slot, _)) = self.done.pop_front() {
            if !self.free.contains(&slot) {
                self.free.push(slot);
            }
        }
    }
}

pub struct CpuDecoder {
    backend: Backend,
    slots: SlotPool,
}

impl CpuDecoder {
    /// Creates an openh264 CPU decoder outputting `size` XRGB8888 shared-memory
    /// buffers.
    ///
    /// # Errors
    /// When openh264 or shared-memory allocation fails.
    pub fn new(size: (u32, u32)) -> Result<Self, DecodeError> {
        Self::open(Codec::H264, size)
    }

    /// Creates a CPU decoder for `codec` (native `libavcodec` H.264 falling back to
    /// openh264 for H.264, libde265 for H.265, dav1d for AV1, libvpx for VP8/VP9,
    /// falling back to runtime `libavcodec` when a dedicated codec library is absent)
    /// outputting `size` XRGB8888 shared-memory buffers.
    ///
    /// # Errors
    /// When the CPU library or shared-memory allocation fails.
    pub fn open(codec: impl Into<VideoCodec>, size: (u32, u32)) -> Result<Self, DecodeError> {
        let (backend, device) = match codec.into() {
            VideoCodec::H264 => match AvcodecVideo::open_by_name(c"h264") {
                Ok(dec) => (Backend::Avcodec(dec), "libavcodec"),
                Err(err) => {
                    tracing::debug!(%err, "libavcodec H.264 unavailable, falling back to openh264");
                    (
                        Backend::H264Openh264(Box::new(Openh264Decoder::new()?)),
                        "openh264",
                    )
                }
            },
            VideoCodec::H265 => match De265::new() {
                Ok(dec) => (Backend::H265(dec), "libde265"),
                Err(err) => match AvcodecVideo::open_by_name(c"hevc") {
                    Ok(dec) => (Backend::Avcodec(dec), "libavcodec"),
                    Err(_) => return Err(err.into()),
                },
            },
            VideoCodec::Av1 => {
                match Dav1d::with_limit(4, u32::try_from(MAX_SHM_BYTES / 4).unwrap_or(u32::MAX)) {
                    Ok(dec) => (Backend::Av1(dec), "dav1d"),
                    Err(err) => match AvcodecVideo::open_by_name(c"libdav1d")
                        .or_else(|_| AvcodecVideo::open_by_name(c"libaom-av1"))
                    {
                        Ok(dec) => (Backend::Avcodec(dec), "libavcodec"),
                        Err(_) => return Err(err.into()),
                    },
                }
            }
            VideoCodec::Vp8 => match VpxDecoder::new(VpxCodec::Vp8) {
                Ok(dec) => (Backend::Vpx(dec), "libvpx"),
                Err(err) => match AvcodecVideo::open_by_name(c"vp8") {
                    Ok(dec) => (Backend::Avcodec(dec), "libavcodec"),
                    Err(_) => return Err(err.into()),
                },
            },
            VideoCodec::Vp9 => match VpxDecoder::new(VpxCodec::Vp9) {
                Ok(dec) => (Backend::Vpx(dec), "libvpx"),
                Err(err) => match AvcodecVideo::open_by_name(c"vp9") {
                    Ok(dec) => (Backend::Avcodec(dec), "libavcodec"),
                    Err(_) => return Err(err.into()),
                },
            },
        };
        let slots = SlotPool::new(size, device)?;
        Ok(Self { backend, slots })
    }

    /// Wraps an already-opened [`AvcodecVideo`] decoder (for example one opened
    /// from an `AVCodecParameters` stream) into a [`Decoder`] with shared-memory
    /// XRGB8888 output buffers.
    ///
    /// # Errors
    /// When shared-memory buffer allocation fails.
    pub fn from_avcodec(decoder: AvcodecVideo, size: (u32, u32)) -> Result<Self, DecodeError> {
        let initial = (size.0.max(2), size.1.max(2));
        let slots = SlotPool::new(initial, "libavcodec")?;
        Ok(Self {
            backend: Backend::Avcodec(decoder),
            slots,
        })
    }

    /// Reallocates internal shared-memory buffers automatically when a decoded
    /// frame's dimensions differ from the initial or previous size, instead of
    /// returning [`DecodeError::SizeChanged`].
    #[must_use]
    pub fn with_auto_resize(mut self, enabled: bool) -> Self {
        self.slots.auto_resize = enabled;
        self
    }

    /// Resets internal decoder buffers and drops queued output slots (used on seek).
    pub fn reset(&mut self) {
        match &mut self.backend {
            Backend::Avcodec(decoder) => decoder.flush(),
            Backend::H265(decoder) => decoder.reset(),
            Backend::Av1(decoder) => decoder.flush(),
            Backend::Vpx(decoder) => {
                if let Err(error) = decoder.reset() {
                    tracing::warn!(%error, "failed to reset VPX decoder");
                }
            }
            Backend::H264Openh264(decoder) => {
                if let Err(error) = decoder.reset() {
                    tracing::warn!(%error, "failed to reset OpenH264 decoder");
                }
            }
        }
        self.slots.clear_queued();
    }

    fn drain_avcodec(&mut self, fallback_pts: u64) -> Result<bool, DecodeError> {
        let Backend::Avcodec(decoder) = &mut self.backend else {
            return Ok(false);
        };
        drain_avcodec_slots(decoder, &mut self.slots, fallback_pts)
    }

    fn drain_de265(&mut self) -> Result<bool, DecodeError> {
        let Backend::H265(decoder) = &mut self.backend else {
            return Ok(false);
        };
        let mut produced = false;
        while self.slots.can_accept_frame() {
            let Some(picture) = decoder.picture()? else {
                break;
            };
            let planes = picture.planes();
            let pts = u64::try_from(picture.pts()).unwrap_or(0);
            if self.slots.write_planes(&planes, pts)? {
                produced = true;
            }
        }
        Ok(produced)
    }
}

fn allocate_shm_buffers(
    size: (u32, u32),
    device: &'static str,
) -> Result<(Vec<ShmBuffer>, Vec<Mapped>), DecodeError> {
    if size.0 == 0 || size.1 == 0 || size.0 > MAX_FRAME_DIM || size.1 > MAX_FRAME_DIM {
        return Err(DecodeError::TooLarge(
            (size.0 as usize).saturating_mul(size.1 as usize),
            (MAX_FRAME_DIM as usize) * (MAX_FRAME_DIM as usize),
        ));
    }
    let stride = size
        .0
        .checked_mul(4)
        .ok_or(DecodeError::TooLarge(usize::MAX, MAX_SHM_BYTES))?;
    let length = (stride as usize)
        .checked_mul(size.1 as usize)
        .filter(|&len| len <= MAX_SHM_BYTES)
        .ok_or(DecodeError::TooLarge(usize::MAX, MAX_SHM_BYTES))?;
    let mut buffers = Vec::with_capacity(BUFFERS);
    let mut mapped = Vec::with_capacity(BUFFERS);
    for _ in 0..BUFFERS {
        let fd: OwnedFd = memfd_create("meridian-media-cpu", MemfdFlags::CLOEXEC)
            .map_err(|error| failed(device, "creating a shared buffer", io::Error::from(error)))?;
        ftruncate(&fd, length as u64)
            .map_err(|error| failed(device, "sizing a shared buffer", io::Error::from(error)))?;
        // SAFETY: mapping the freshly truncated memfd for `length` bytes.
        let at = unsafe {
            libc::mmap(
                ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if at == libc::MAP_FAILED {
            return Err(failed(
                device,
                "mapping a shared buffer",
                io::Error::last_os_error(),
            ));
        }
        mapped.push(Mapped {
            at: at.cast(),
            length,
        });
        buffers.push(ShmBuffer {
            fd,
            width: size.0,
            height: size.1,
            stride,
        });
    }
    Ok((buffers, mapped))
}

fn failed(device: &'static str, what: &'static str, error: io::Error) -> DecodeError {
    DecodeError::Device {
        what,
        device: device.to_owned(),
        error,
    }
}

fn sample_u8(plane: &Plane<'_>, row: usize, col: usize, shift: u8) -> i32 {
    if shift == 0 {
        i32::from(plane.samples[row * plane.stride + col])
    } else {
        let at = row * plane.stride + col * 2;
        let sample = u16::from_le_bytes([plane.samples[at], plane.samples[at + 1]]);
        i32::from((sample >> shift).min(255))
    }
}

struct YuvCoefficients {
    luma_offset: i32,
    luma_scale: i32,
    red_from_v: i32,
    green_from_u: i32,
    green_from_v: i32,
    blue_from_u: i32,
}

fn yuv_coefficients(colour: Colour) -> YuvCoefficients {
    let (luma_offset, luma_scale) = if colour.full_range {
        (0, 256)
    } else {
        (16, 298)
    };
    let (red_from_v, green_from_u, green_from_v, blue_from_u) =
        match (colour.matrix, colour.full_range) {
            (1 | 2, false) => (459, 55, 136, 541),
            (1 | 2, true) => (403, 48, 120, 475),
            (9 | 10, false) => (430, 48, 167, 548),
            (9 | 10, true) => (377, 42, 146, 482),
            (_, false) => (409, 100, 208, 516),
            (_, true) => (359, 88, 183, 454),
        };
    YuvCoefficients {
        luma_offset,
        luma_scale,
        red_from_v,
        green_from_u,
        green_from_v,
        blue_from_u,
    }
}

fn validate_plane_bounds(
    plane: &Plane<'_>,
    rows: usize,
    cols: usize,
    bytes_per_sample: usize,
) -> Result<(), DecodeError> {
    if rows == 0 || cols == 0 {
        return Ok(());
    }
    let row_bytes = cols
        .checked_mul(bytes_per_sample)
        .ok_or(DecodeError::SizeChanged)?;
    let last_end = (rows - 1)
        .checked_mul(plane.stride)
        .and_then(|off| off.checked_add(row_bytes))
        .ok_or(DecodeError::SizeChanged)?;
    if last_end > plane.samples.len() {
        return Err(DecodeError::SizeChanged);
    }
    Ok(())
}

fn yuv_planes_to_bgrx(
    planes: &Planes<'_>,
    target: &mut [u8],
    expected: (u32, u32),
) -> Result<(), DecodeError> {
    let actual = (planes.luma.width, planes.luma.height);
    if actual != expected || !(8..=16).contains(&planes.depth) {
        return Err(DecodeError::SizeChanged);
    }
    let width = actual.0 as usize;
    let height = actual.1 as usize;
    let required_dst = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(DecodeError::SizeChanged)?;
    if target.len() < required_dst {
        return Err(DecodeError::SizeChanged);
    }
    let shift = planes.depth.saturating_sub(8);
    let bytes_per_sample = if shift == 0 { 1 } else { 2 };
    let (sub_x, sub_y) = match planes.layout {
        Chroma::Half => (1usize, 1usize),
        Chroma::HalfWidth => (1, 0),
        Chroma::Full | Chroma::Mono => (0, 0),
    };
    validate_plane_bounds(&planes.luma, height, width, bytes_per_sample)?;
    if let Some([u, v]) = &planes.chroma {
        let chroma_rows = ((height.saturating_sub(1)) >> sub_y) + 1;
        let chroma_cols = ((width.saturating_sub(1)) >> sub_x) + 1;
        validate_plane_bounds(u, chroma_rows, chroma_cols, bytes_per_sample)?;
        validate_plane_bounds(v, chroma_rows, chroma_cols, bytes_per_sample)?;
    }
    let coeff = yuv_coefficients(planes.colour);
    if width == 0 || height == 0 {
        return Ok(());
    }
    if shift == 0
        && planes.layout == Chroma::Half
        && let Some([u, v]) = &planes.chroma
    {
        yuv420_8bit_to_bgrx(&planes.luma, u, v, target, (width, height), &coeff);
        return Ok(());
    }
    yuv_planes_to_bgrx_generic(
        planes,
        target,
        (width, height),
        shift,
        (sub_x, sub_y),
        &coeff,
    );
    Ok(())
}

fn yuv420_8bit_to_bgrx(
    luma: &Plane<'_>,
    u: &Plane<'_>,
    v: &Plane<'_>,
    target: &mut [u8],
    (width, height): (usize, usize),
    coeff: &YuvCoefficients,
) {
    let pairs = width / 2;
    let chroma_cols = width.div_ceil(2);
    let row_bytes = width * 4;
    for row in 0..height {
        let y_off = row * luma.stride;
        let y_row = &luma.samples[y_off..y_off + width];
        let chroma_row = row >> 1;
        let u_off = chroma_row * u.stride;
        let u_row = &u.samples[u_off..u_off + chroma_cols];
        let v_off = chroma_row * v.stride;
        let v_row = &v.samples[v_off..v_off + chroma_cols];
        let dst_row = &mut target[row * row_bytes..(row + 1) * row_bytes];
        for (((y_pair, &u_sample), &v_sample), dst_pair) in y_row
            .as_chunks::<2>()
            .0
            .iter()
            .zip(&u_row[..pairs])
            .zip(&v_row[..pairs])
            .zip(dst_row.as_chunks_mut::<8>().0.iter_mut())
        {
            let cb = i32::from(u_sample) - 128;
            let cr = i32::from(v_sample) - 128;
            let r_off = coeff.red_from_v * cr + 128;
            let g_off = 128 - coeff.green_from_u * cb - coeff.green_from_v * cr;
            let b_off = coeff.blue_from_u * cb + 128;

            let base0 = coeff.luma_scale * (i32::from(y_pair[0]) - coeff.luma_offset);
            let base1 = coeff.luma_scale * (i32::from(y_pair[1]) - coeff.luma_offset);

            dst_pair[0] = ((base0 + b_off) >> 8).clamp(0, 255) as u8;
            dst_pair[1] = ((base0 + g_off) >> 8).clamp(0, 255) as u8;
            dst_pair[2] = ((base0 + r_off) >> 8).clamp(0, 255) as u8;
            dst_pair[3] = 0xff;
            dst_pair[4] = ((base1 + b_off) >> 8).clamp(0, 255) as u8;
            dst_pair[5] = ((base1 + g_off) >> 8).clamp(0, 255) as u8;
            dst_pair[6] = ((base1 + r_off) >> 8).clamp(0, 255) as u8;
            dst_pair[7] = 0xff;
        }
        if width & 1 != 0 {
            let last_col = width - 1;
            let cb = i32::from(u_row[pairs]) - 128;
            let cr = i32::from(v_row[pairs]) - 128;
            let base = coeff.luma_scale * (i32::from(y_row[last_col]) - coeff.luma_offset) + 128;
            let at = last_col * 4;
            dst_row[at] = ((base + coeff.blue_from_u * cb) >> 8).clamp(0, 255) as u8;
            dst_row[at + 1] = ((base - coeff.green_from_u * cb - coeff.green_from_v * cr) >> 8)
                .clamp(0, 255) as u8;
            dst_row[at + 2] = ((base + coeff.red_from_v * cr) >> 8).clamp(0, 255) as u8;
            dst_row[at + 3] = 0xff;
        }
    }
}

fn yuv_planes_to_bgrx_generic(
    planes: &Planes<'_>,
    target: &mut [u8],
    (width, height): (usize, usize),
    shift: u8,
    (sub_x, sub_y): (usize, usize),
    coeff: &YuvCoefficients,
) {
    for row in 0..height {
        let dst_row = &mut target[row * width * 4..(row + 1) * width * 4];
        let chroma_row = row >> sub_y;
        for col in 0..width {
            let luma = sample_u8(&planes.luma, row, col, shift) - coeff.luma_offset;
            let (cb, cr) = if let Some([u, v]) = &planes.chroma {
                let chroma_col = col >> sub_x;
                (
                    sample_u8(u, chroma_row, chroma_col, shift) - 128,
                    sample_u8(v, chroma_row, chroma_col, shift) - 128,
                )
            } else {
                (0, 0)
            };
            let base = coeff.luma_scale * luma + 128;
            let red = ((base + coeff.red_from_v * cr) >> 8).clamp(0, 255) as u8;
            let green = ((base - coeff.green_from_u * cb - coeff.green_from_v * cr) >> 8)
                .clamp(0, 255) as u8;
            let blue = ((base + coeff.blue_from_u * cb) >> 8).clamp(0, 255) as u8;
            let at = col * 4;
            dst_row[at] = blue;
            dst_row[at + 1] = green;
            dst_row[at + 2] = red;
            dst_row[at + 3] = 0xff;
        }
    }
}

fn avcodec_picture_to_bgrx(
    picture: &AvcodecPicture<'_>,
    target: &mut [u8],
    expected: (u32, u32),
) -> Result<(), DecodeError> {
    match picture {
        AvcodecPicture::Yuv(planes) => yuv_planes_to_bgrx(planes, target, expected),
        AvcodecPicture::SemiPlanar {
            luma,
            uv,
            swap_uv,
            msb_u16,
            colour,
        } => semi_planar_to_bgrx(luma, uv, *swap_uv, *msb_u16, *colour, target, expected),
        AvcodecPicture::PlanarGbr {
            green,
            blue,
            red,
            depth,
        } => planar_gbr_to_bgrx(green, blue, red, *depth, target, expected),
        AvcodecPicture::PackedRgb {
            plane,
            layout,
            flipped,
        } => packed_rgb_to_bgrx(plane, *layout, *flipped, target, expected),
    }
}

fn validate_bgrx_target(
    actual: (u32, u32),
    expected: (u32, u32),
    target: &[u8],
) -> Result<(usize, usize), DecodeError> {
    if actual != expected {
        return Err(DecodeError::SizeChanged);
    }
    let width = actual.0 as usize;
    let height = actual.1 as usize;
    let required = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or(DecodeError::SizeChanged)?;
    if target.len() < required {
        return Err(DecodeError::SizeChanged);
    }
    Ok((width, height))
}

fn semi_planar_to_bgrx(
    luma: &Plane<'_>,
    uv: &Plane<'_>,
    swap_uv: bool,
    msb_u16: bool,
    colour: Colour,
    target: &mut [u8],
    expected: (u32, u32),
) -> Result<(), DecodeError> {
    let (width, height) = validate_bgrx_target((luma.width, luma.height), expected, target)?;
    let bps = if msb_u16 { 2usize } else { 1usize };
    let chroma_w = width.div_ceil(2);
    let chroma_h = height.div_ceil(2);
    validate_plane_bounds(luma, height, width, bps)?;
    validate_plane_bounds(uv, chroma_h, chroma_w, bps * 2)?;
    let coeff = yuv_coefficients(colour);
    for row in 0..height {
        let y_off = row * luma.stride;
        let uv_off = (row >> 1) * uv.stride;
        let dst_row = &mut target[row * width * 4..(row + 1) * width * 4];
        for col in 0..width {
            let y_val = if msb_u16 {
                let at = y_off + col * 2;
                i32::from(u16::from_le_bytes([luma.samples[at], luma.samples[at + 1]]) >> 8)
            } else {
                i32::from(luma.samples[y_off + col])
            };
            let c_idx = col >> 1;
            let (u_val, v_val) = if msb_u16 {
                let at = uv_off + c_idx * 4;
                let a = i32::from(u16::from_le_bytes([uv.samples[at], uv.samples[at + 1]]) >> 8);
                let b =
                    i32::from(u16::from_le_bytes([uv.samples[at + 2], uv.samples[at + 3]]) >> 8);
                if swap_uv { (b, a) } else { (a, b) }
            } else {
                let at = uv_off + c_idx * 2;
                let a = i32::from(uv.samples[at]);
                let b = i32::from(uv.samples[at + 1]);
                if swap_uv { (b, a) } else { (a, b) }
            };
            let cb = u_val - 128;
            let cr = v_val - 128;
            let base = coeff.luma_scale * (y_val - coeff.luma_offset) + 128;
            let at = col * 4;
            dst_row[at] = ((base + coeff.blue_from_u * cb) >> 8).clamp(0, 255) as u8;
            dst_row[at + 1] = ((base - coeff.green_from_u * cb - coeff.green_from_v * cr) >> 8)
                .clamp(0, 255) as u8;
            dst_row[at + 2] = ((base + coeff.red_from_v * cr) >> 8).clamp(0, 255) as u8;
            dst_row[at + 3] = 0xff;
        }
    }
    Ok(())
}

fn planar_gbr_to_bgrx(
    green: &Plane<'_>,
    blue: &Plane<'_>,
    red: &Plane<'_>,
    depth: u8,
    target: &mut [u8],
    expected: (u32, u32),
) -> Result<(), DecodeError> {
    if !(8..=16).contains(&depth) {
        return Err(DecodeError::SizeChanged);
    }
    let (width, height) = validate_bgrx_target((green.width, green.height), expected, target)?;
    let shift = depth.saturating_sub(8);
    let bps = if shift == 0 { 1usize } else { 2usize };
    validate_plane_bounds(green, height, width, bps)?;
    validate_plane_bounds(blue, height, width, bps)?;
    validate_plane_bounds(red, height, width, bps)?;
    for row in 0..height {
        let dst_row = &mut target[row * width * 4..(row + 1) * width * 4];
        for col in 0..width {
            let at = col * 4;
            dst_row[at] = sample_u8(blue, row, col, shift) as u8;
            dst_row[at + 1] = sample_u8(green, row, col, shift) as u8;
            dst_row[at + 2] = sample_u8(red, row, col, shift) as u8;
            dst_row[at + 3] = 0xff;
        }
    }
    Ok(())
}

fn packed_rgb_to_bgrx(
    plane: &Plane<'_>,
    layout: PackedRgbLayout,
    flipped: bool,
    target: &mut [u8],
    expected: (u32, u32),
) -> Result<(), DecodeError> {
    let (width, height) = validate_bgrx_target((plane.width, plane.height), expected, target)?;
    let bpp = layout.bytes_per_pixel();
    validate_plane_bounds(plane, height, width, bpp)?;
    for row in 0..height {
        let src_row_idx = if flipped { height - 1 - row } else { row };
        let src_off = src_row_idx * plane.stride;
        let src_row = &plane.samples[src_off..src_off + width * bpp];
        let dst_row = &mut target[row * width * 4..(row + 1) * width * 4];
        for col in 0..width {
            let s = &src_row[col * bpp..col * bpp + bpp];
            let (b, g, r) = match layout {
                PackedRgbLayout::Rgb24 | PackedRgbLayout::Rgba => (s[2], s[1], s[0]),
                PackedRgbLayout::Bgr24 | PackedRgbLayout::Bgra => (s[0], s[1], s[2]),
                PackedRgbLayout::Argb => (s[3], s[2], s[1]),
                PackedRgbLayout::Abgr => (s[1], s[2], s[3]),
            };
            let at = col * 4;
            dst_row[at] = b;
            dst_row[at + 1] = g;
            dst_row[at + 2] = r;
            dst_row[at + 3] = 0xff;
        }
    }
    Ok(())
}

fn drain_avcodec_slots(
    decoder: &mut AvcodecVideo,
    slots: &mut SlotPool,
    fallback_pts: u64,
) -> Result<bool, DecodeError> {
    let fallback_i64 = i64::try_from(fallback_pts).unwrap_or(i64::MAX);
    let mut produced = false;
    while slots.can_accept_frame() {
        let Some(wrote) = decoder.receive_picture(fallback_i64, |picture, out_pts| {
            let out_number = u64::try_from(out_pts).unwrap_or(fallback_pts);
            slots.write_picture(picture, out_number)
        })?
        else {
            break;
        };
        if wrote? {
            produced = true;
        }
    }
    Ok(produced)
}

fn feed_avcodec(
    decoder: &mut AvcodecVideo,
    slots: &mut SlotPool,
    number: u64,
    picture: &[u8],
) -> Result<Fed, DecodeError> {
    drain_avcodec_slots(decoder, slots, number)?;
    if !slots.can_accept_frame() {
        return Ok(Fed::Full);
    }
    let pts = i64::try_from(number).unwrap_or(i64::MAX);
    if decoder.send_packet(pts, picture)? == SendStatus::Full {
        drain_avcodec_slots(decoder, slots, number)?;
        if !slots.can_accept_frame() || decoder.send_packet(pts, picture)? == SendStatus::Full {
            return Ok(Fed::Full);
        }
    }
    drain_avcodec_slots(decoder, slots, number)?;
    Ok(Fed::Accepted)
}

fn feed_vpx(
    decoder: &mut VpxDecoder,
    slots: &mut SlotPool,
    number: u64,
    picture: &[u8],
) -> Result<Fed, DecodeError> {
    if !slots.can_accept_frame() {
        return Ok(Fed::Full);
    }
    let mut produced = false;
    let mut write_err: Option<DecodeError> = None;
    decoder.decode_each(picture, |planes| {
        if write_err.is_some() {
            return Ok(());
        }
        match slots.write_planes(planes, number) {
            Ok(true) => produced = true,
            Ok(false) => {}
            Err(err) => write_err = Some(err),
        }
        Ok(())
    })?;
    if let Some(err) = write_err {
        return Err(err);
    }
    Ok(if produced {
        Fed::Accepted
    } else {
        Fed::Skipped
    })
}

impl Decoder for CpuDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }

    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }

    fn feed(&mut self, number: u64, picture: &[u8]) -> Result<Fed, DecodeError> {
        match &mut self.backend {
            Backend::Avcodec(decoder) => feed_avcodec(decoder, &mut self.slots, number, picture),
            Backend::H264Openh264(decoder) => {
                if !self.slots.can_accept_frame() {
                    return Ok(Fed::Full);
                }
                match decoder
                    .decode_planes(picture, |planes| self.slots.write_planes(planes, number))?
                {
                    Some(Ok(true)) => Ok(Fed::Accepted),
                    Some(Ok(false)) => Ok(Fed::Full),
                    Some(Err(error)) => Err(error),
                    None => Ok(Fed::Skipped),
                }
            }
            Backend::H265(decoder) => {
                if !self.slots.can_accept_frame() {
                    return Ok(Fed::Full);
                }
                let pts = i64::try_from(number).unwrap_or(i64::MAX);
                for unit in nal::units(picture) {
                    decoder.push_pts(unit, pts)?;
                }
                self.drain_de265()?;
                Ok(Fed::Accepted)
            }
            Backend::Av1(decoder) => {
                if !self.slots.can_accept_frame() {
                    return Ok(Fed::Full);
                }
                match decoder.decode(picture) {
                    Ok(frame) => {
                        self.slots.write_planes(&frame.planes(), number)?;
                        Ok(Fed::Accepted)
                    }
                    Err(Dav1dError::NoPicture) => Ok(Fed::Skipped),
                    Err(err) => Err(DecodeError::Dav1d(err)),
                }
            }
            Backend::Vpx(decoder) => feed_vpx(decoder, &mut self.slots, number, picture),
        }
    }

    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Shm(&self.slots.buffers)
    }

    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        if self.slots.done.is_empty() {
            self.drain_avcodec(0)?;
            self.drain_de265()?;
        }
        Ok(self.slots.done.pop_front())
    }

    fn give_back(&mut self, buffer: usize) -> Result<(), DecodeError> {
        if buffer < self.slots.mapped.len()
            && !self.slots.free.contains(&buffer)
            && !self.slots.done.iter().any(|(slot, _)| *slot == buffer)
        {
            self.slots.free.push(buffer);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DecodeError> {
        match &mut self.backend {
            Backend::Avcodec(decoder) => {
                decoder.send_eof()?;
                self.drain_avcodec(0)?;
            }
            Backend::H265(decoder) => {
                decoder.flush()?;
                self.drain_de265()?;
            }
            Backend::Av1(decoder) => {
                while self.slots.can_accept_frame() {
                    let Some(frame) = decoder.drain_picture()? else {
                        break;
                    };
                    self.slots.write_planes(&frame.planes(), 0)?;
                }
            }
            Backend::H264Openh264(_) | Backend::Vpx(_) => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
