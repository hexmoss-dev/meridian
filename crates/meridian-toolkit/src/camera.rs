//! Camera portal access (`org.freedesktop.portal.Camera`) and PipeWire camera
//! capture with direct [`FramePusher`] preview presentation.
//!
//! Requires the `video` Cargo feature.
//!
//! ```no_run
//! use meridian_toolkit::camera::{self, CameraAccess};
//!
//! async fn probe() {
//!     let _cameras = camera::list(CameraAccess::Auto).await;
//! }
//! ```

use std::{collections::HashMap, io, os::fd::OwnedFd, time::Duration};

use meridian_media::live::{EncodedFrame, LiveCodecError, LiveVideoEncoder};
use zbus::zvariant::{OwnedFd as ZbusOwnedFd, Value};

pub use meridian_pipewire::{
    CameraColorMatrix, CameraConfig, CameraDevice, CameraFrame, CameraFrameData,
    CameraFrameRelease, CameraPixelFormat, CameraPixels, CameraPlane, CameraStream, PipeWireError,
};

use crate::{
    error::ArcError,
    image::{ColorEncoding, FramePusher, OwnedDmabuf, OwnedDmabufPlane, YuvMatrix},
    portal::{self, Answer, PortalError},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CAMERA_INTERFACE: &str = "org.freedesktop.portal.Camera";

/// Why camera discovery, portal permission, or PipeWire streaming failed.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum CameraError {
    #[error(transparent)]
    Portal(#[from] PortalError),
    #[error("camera access was declined by the user")]
    Declined,
    #[error("D-Bus error requesting camera PipeWire remote: {0}")]
    Bus(#[source] ArcError),
    #[error("camera PipeWire error: {0}")]
    PipeWire(#[source] ArcError),
}

/// How camera access connects to PipeWire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CameraAccess {
    /// Uses `org.freedesktop.portal.Camera` when running inside a sandbox
    /// and connects directly to PipeWire when unsandboxed.
    #[default]
    Auto,
    /// Always requests access through `org.freedesktop.portal.Camera`.
    PortalOnly,
    /// Always connects directly to the session PipeWire daemon.
    DirectPipeWire,
}

/// Requests camera permission via `org.freedesktop.portal.Camera::AccessCamera`
/// and opens a PipeWire remote file descriptor via `OpenPipeWireRemote`.
///
/// # Errors
/// When the user declines camera access or the desktop portal is unreachable.
pub async fn request_portal_fd() -> Result<OwnedFd, CameraError> {
    let (answer, _results) = portal::request(
        CAMERA_INTERFACE,
        "AccessCamera",
        HashMap::new(),
        |_parent, options| (options,),
    )
    .await?;
    if answer == Answer::Declined {
        return Err(CameraError::Declined);
    }
    let bus = meridian_loop::bus::session()
        .await
        .map_err(|error| CameraError::Bus(ArcError::new(error)))?;
    let empty: HashMap<&str, Value<'_>> = HashMap::new();
    let reply = bus
        .call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some(CAMERA_INTERFACE),
            "OpenPipeWireRemote",
            &(empty,),
        )
        .await
        .map_err(|error| CameraError::Bus(ArcError::new(error)))?;
    let fd: ZbusOwnedFd = reply
        .body()
        .deserialize()
        .map_err(|error| CameraError::Bus(ArcError::new(error)))?;
    Ok(OwnedFd::from(fd))
}

/// Resolves an optional PipeWire remote fd according to `access`.
///
/// # Errors
/// When portal camera access is required and fails or is declined.
pub async fn resolve_pipewire_fd(access: CameraAccess) -> Result<Option<OwnedFd>, CameraError> {
    match access {
        CameraAccess::DirectPipeWire => Ok(None),
        CameraAccess::PortalOnly => Ok(Some(request_portal_fd().await?)),
        CameraAccess::Auto => {
            if portal::sandboxed() {
                Ok(Some(request_portal_fd().await?))
            } else {
                Ok(None)
            }
        }
    }
}

/// Enumerates available PipeWire camera devices using `access`.
///
/// # Errors
/// When portal access is declined or PipeWire enumeration fails.
pub async fn list(access: CameraAccess) -> Result<Vec<CameraDevice>, CameraError> {
    let fd = resolve_pipewire_fd(access).await?;
    list_on_fd(fd).await
}

/// Enumerates available PipeWire camera devices over an optional already-resolved
/// portal PipeWire fd (avoiding a second portal prompt when listing then opening).
///
/// # Errors
/// When PipeWire enumeration fails.
pub async fn list_on_fd(portal_fd: Option<OwnedFd>) -> Result<Vec<CameraDevice>, CameraError> {
    meridian_loop::off_thread(move || meridian_pipewire::list_cameras(portal_fd))
        .await
        .map_err(|_| CameraError::PipeWire(ArcError::new(PipeWireError::ThreadEnded)))?
        .map_err(|error| CameraError::PipeWire(ArcError::new(error)))
}

/// Opens a PipeWire [`CameraStream`] off the UI main loop using `access` (populating
/// `config.portal_fd` automatically when portal access is used).
///
/// # Errors
/// When portal access is declined or starting the PipeWire camera stream fails.
pub async fn open(
    access: CameraAccess,
    mut config: CameraConfig,
    on_frame: impl FnMut(CameraFrame) + Send + 'static,
) -> Result<CameraStream, CameraError> {
    if config.portal_fd.is_none() {
        config.portal_fd = resolve_pipewire_fd(access).await?;
    }
    meridian_loop::off_thread(move || CameraStream::start(config, on_frame))
        .await
        .map_err(|_| CameraError::PipeWire(ArcError::new(PipeWireError::ThreadEnded)))?
        .map_err(|error| CameraError::PipeWire(ArcError::new(error)))
}

/// Presents one [`CameraFrame`] into a toolkit [`FramePusher`] (zero-copy DMABUF
/// when available, or CPU-converted opaque ARGB8888 pixels for preview `PiP`).
///
/// Returns `false` if the sink has been dropped or the frame could not be converted.
pub fn push_frame(pusher: &FramePusher, frame: CameraFrame) -> bool {
    let release = frame.release;
    match frame.data {
        CameraFrameData::Dmabuf {
            fourcc,
            modifier,
            planes,
            color_matrix,
            full_range,
        } => {
            let owned_planes: Vec<OwnedDmabufPlane> = planes
                .into_iter()
                .map(|p| OwnedDmabufPlane {
                    fd: p.fd,
                    offset: p.offset,
                    stride: p.stride,
                })
                .collect();
            let matrix = match color_matrix {
                CameraColorMatrix::Bt601 => YuvMatrix::Bt601,
                CameraColorMatrix::Bt709 => YuvMatrix::Bt709,
                CameraColorMatrix::Bt2020 => YuvMatrix::Bt2020,
            };
            let dmabuf = OwnedDmabuf {
                width: frame.width,
                height: frame.height,
                fourcc,
                modifier,
                planes: owned_planes,
                encoding: ColorEncoding { matrix, full_range },
            };
            pusher.push_dmabuf(dmabuf, None, move || drop(release))
        }
        CameraFrameData::Pixels {
            format,
            stride,
            color_matrix,
            full_range,
            bytes,
        } => {
            let Some((out_stride, argb)) = pixels_to_argb8888_with_color(
                format,
                frame.width,
                frame.height,
                stride,
                color_matrix,
                full_range,
                &bytes,
            ) else {
                return false;
            };
            pusher.push_pixels(frame.width, frame.height, out_stride, argb)
        }
    }
}

/// Encodes one [`CameraFrame`] (CPU `Pixels` or linear `Dmabuf`) with `encoder`.
///
/// Accepts `&CameraFrame` so callers can also pass the same frame to
/// [`push_frame`] for local self-view preview. When the camera negotiates
/// a tiled DMABUF that cannot be read linearly on the CPU, set
/// `CameraConfig::prefer_cpu = true` to negotiate shared memory instead.
///
/// # Errors
/// When the frame size differs from `encoder.size()`, the frame is a non-linear
/// DMABUF, mapping fails, or encoding fails.
pub fn encode_frame(
    encoder: &mut LiveVideoEncoder,
    frame: &CameraFrame,
) -> Result<EncodedFrame, LiveCodecError> {
    if (frame.width, frame.height) != encoder.size() {
        return Err(LiveCodecError::InvalidDimensions(frame.width, frame.height));
    }
    let pts = Duration::from_nanos(frame.pts_ns);
    match &frame.data {
        CameraFrameData::Pixels {
            format,
            stride,
            bytes,
            ..
        } => encode_camera_pixels(encoder, *format, *stride, bytes, pts),
        CameraFrameData::Dmabuf { .. } => {
            let Some(pixels) = frame.read_linear_pixels()? else {
                return Err(LiveCodecError::Io(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "camera DMABUF is non-linear or uses an unsupported pixel format; set CameraConfig::prefer_cpu = true",
                )));
            };
            encode_camera_pixels(encoder, pixels.format, pixels.stride, &pixels.bytes, pts)
        }
    }
}

fn encode_camera_pixels(
    encoder: &mut LiveVideoEncoder,
    format: CameraPixelFormat,
    stride: u32,
    bytes: &[u8],
    pts: Duration,
) -> Result<EncodedFrame, LiveCodecError> {
    let (width, height) = encoder.size();
    let stride_usize = stride as usize;
    match format {
        CameraPixelFormat::Nv12 => encoder.encode_nv12(bytes, stride_usize, height as usize, pts),
        CameraPixelFormat::I420 => {
            if stride_usize < width as usize {
                return Err(LiveCodecError::ShortInput(width, height));
            }
            let y_len = stride_usize.saturating_mul(height as usize);
            let uv_stride = stride_usize.div_ceil(2);
            let uv_len = uv_stride.saturating_mul((height as usize).div_ceil(2));
            let total = y_len.saturating_add(uv_len.saturating_mul(2));
            if bytes.len() < total {
                return Err(LiveCodecError::ShortInput(width, height));
            }
            let y = &bytes[..y_len];
            let u = &bytes[y_len..y_len + uv_len];
            let v = &bytes[y_len + uv_len..y_len + uv_len * 2];
            encoder.encode_i420(y, u, v, stride_usize, uv_stride, pts)
        }
        CameraPixelFormat::Rgba | CameraPixelFormat::Rgbx => {
            encoder.encode_rgba(bytes, stride_usize, pts)
        }
        CameraPixelFormat::Bgra | CameraPixelFormat::Bgrx => {
            encoder.encode_bgra(bytes, stride_usize, pts)
        }
        CameraPixelFormat::Yuy2 => {
            let (nv12_stride, nv12) =
                convert_yuy2_to_nv12(bytes, width as usize, height as usize, stride_usize)
                    .ok_or(LiveCodecError::ShortInput(width, height))?;
            encoder.encode_nv12(&nv12, nv12_stride, height as usize, pts)
        }
    }
}

fn convert_yuy2_to_nv12(
    src: &[u8],
    width: usize,
    height: usize,
    src_stride: usize,
) -> Option<(usize, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let pairs_ceil = width.div_ceil(2);
    let min_src_stride = pairs_ceil.checked_mul(4)?;
    if src_stride < min_src_stride || src.len() < src_stride.checked_mul(height)? {
        return None;
    }
    let nv12_stride = pairs_ceil.checked_mul(2)?;
    let uv_h = height.div_ceil(2);
    let y_len = nv12_stride.checked_mul(height)?;
    let uv_len = nv12_stride.checked_mul(uv_h)?;
    let mut out = vec![0u8; y_len.checked_add(uv_len)?];
    for row in 0..height {
        let src_row = &src[row * src_stride..row * src_stride + min_src_stride];
        let y_dst = &mut out[row * nv12_stride..row * nv12_stride + width];
        for pair in 0..(width / 2) {
            y_dst[pair * 2] = src_row[pair * 4];
            y_dst[pair * 2 + 1] = src_row[pair * 4 + 2];
        }
        if !width.is_multiple_of(2) {
            let pair = width / 2;
            y_dst[pair * 2] = src_row[pair * 4];
        }
    }
    let uv_dst = &mut out[y_len..];
    for uv_row in 0..uv_h {
        let row0 = uv_row * 2;
        let row1 = (row0 + 1).min(height - 1);
        let r0 = &src[row0 * src_stride..row0 * src_stride + min_src_stride];
        let r1 = &src[row1 * src_stride..row1 * src_stride + min_src_stride];
        let dst_row = &mut uv_dst[uv_row * nv12_stride..(uv_row + 1) * nv12_stride];
        for pair in 0..pairs_ceil {
            let u = (u16::from(r0[pair * 4 + 1]) + u16::from(r1[pair * 4 + 1])).div_ceil(2);
            let v = (u16::from(r0[pair * 4 + 3]) + u16::from(r1[pair * 4 + 3])).div_ceil(2);
            dst_row[pair * 2] = u as u8;
            dst_row[pair * 2 + 1] = v as u8;
        }
    }
    Some((nv12_stride, out))
}

/// Converts a CPU-mapped camera frame to premultiplied opaque ARGB8888 (`BGRA` in
/// memory) ready for [`FramePusher::push_pixels`], assuming full-range BT.601 for YUV.
pub fn pixels_to_argb8888(
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    stride: u32,
    bytes: &[u8],
) -> Option<(u32, Vec<u8>)> {
    pixels_to_argb8888_with_color(
        format,
        width,
        height,
        stride,
        CameraColorMatrix::Bt601,
        true,
        bytes,
    )
}

/// Converts a CPU-mapped camera frame to premultiplied opaque ARGB8888 (`BGRA` in
/// memory) using the negotiated `color_matrix` and `full_range`.
pub fn pixels_to_argb8888_with_color(
    format: CameraPixelFormat,
    width: u32,
    height: u32,
    stride: u32,
    color_matrix: CameraColorMatrix,
    full_range: bool,
    bytes: &[u8],
) -> Option<(u32, Vec<u8>)> {
    let w = width as usize;
    let h = height as usize;
    let src_stride = stride as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let out_stride = width.checked_mul(4)?;
    let out_len = (out_stride as usize).checked_mul(h)?;
    let mut out = vec![0u8; out_len];
    let coeff = yuv_coeff(color_matrix, full_range);

    match format {
        CameraPixelFormat::Bgra | CameraPixelFormat::Bgrx => {
            if src_stride < w.checked_mul(4)? || bytes.len() < src_stride.checked_mul(h)? {
                return None;
            }
            for row in 0..h {
                let src = &bytes[row * src_stride..row * src_stride + w * 4];
                let dst = &mut out[row * w * 4..(row + 1) * w * 4];
                dst.copy_from_slice(src);
                for px in dst.as_chunks_mut::<4>().0 {
                    px[3] = 0xff;
                }
            }
        }
        CameraPixelFormat::Rgba | CameraPixelFormat::Rgbx => {
            if src_stride < w.checked_mul(4)? || bytes.len() < src_stride.checked_mul(h)? {
                return None;
            }
            for row in 0..h {
                let src = &bytes[row * src_stride..row * src_stride + w * 4];
                let dst = &mut out[row * w * 4..(row + 1) * w * 4];
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0.iter_mut())
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 0xff;
                }
            }
        }
        CameraPixelFormat::Nv12 => {
            convert_nv12_to_bgrx(w, h, src_stride, bytes, &coeff, &mut out)?;
        }
        CameraPixelFormat::I420 => {
            convert_i420_to_bgrx(w, h, src_stride, bytes, &coeff, &mut out)?;
        }
        CameraPixelFormat::Yuy2 => {
            convert_yuy2_to_bgrx(w, h, src_stride, bytes, &coeff, &mut out)?;
        }
    }
    Some((out_stride, out))
}

fn convert_nv12_to_bgrx(
    w: usize,
    h: usize,
    src_stride: usize,
    bytes: &[u8],
    coeff: &YuvCoeff,
    out: &mut [u8],
) -> Option<()> {
    let y_len = src_stride.checked_mul(h)?;
    let uv_rows = h.div_ceil(2);
    let uv_row_bytes = w.div_ceil(2).checked_mul(2)?;
    if src_stride < w
        || src_stride < uv_row_bytes
        || bytes.len() < y_len.checked_add(src_stride.checked_mul(uv_rows)?)?
    {
        return None;
    }
    let uv = &bytes[y_len..];
    for row in 0..h {
        let y_row = &bytes[row * src_stride..row * src_stride + w];
        let uv_start = (row / 2) * src_stride;
        let uv_row = &uv[uv_start..uv_start + uv_row_bytes];
        let dst = &mut out[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let uv_at = (col / 2) * 2;
            write_yuv_to_bgrx(
                &mut dst[col * 4..col * 4 + 4],
                y_row[col],
                uv_row[uv_at],
                uv_row[uv_at + 1],
                coeff,
            );
        }
    }
    Some(())
}

fn convert_i420_to_bgrx(
    w: usize,
    h: usize,
    src_stride: usize,
    bytes: &[u8],
    coeff: &YuvCoeff,
    out: &mut [u8],
) -> Option<()> {
    let y_len = src_stride.checked_mul(h)?;
    let uv_stride = src_stride.div_ceil(2);
    let uv_rows = h.div_ceil(2);
    let uv_len = uv_stride.checked_mul(uv_rows)?;
    if src_stride < w || bytes.len() < y_len.checked_add(uv_len.checked_mul(2)?)? {
        return None;
    }
    let u_plane = &bytes[y_len..y_len + uv_len];
    let v_plane = &bytes[y_len + uv_len..y_len + uv_len * 2];
    for row in 0..h {
        let y_row = &bytes[row * src_stride..row * src_stride + w];
        let u_row = &u_plane[(row / 2) * uv_stride..];
        let v_row = &v_plane[(row / 2) * uv_stride..];
        let dst = &mut out[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let u = u_row.get(col / 2).copied().unwrap_or(128);
            let v = v_row.get(col / 2).copied().unwrap_or(128);
            write_yuv_to_bgrx(&mut dst[col * 4..col * 4 + 4], y_row[col], u, v, coeff);
        }
    }
    Some(())
}

fn convert_yuy2_to_bgrx(
    w: usize,
    h: usize,
    src_stride: usize,
    bytes: &[u8],
    coeff: &YuvCoeff,
    out: &mut [u8],
) -> Option<()> {
    let min_stride = w.div_ceil(2).checked_mul(4)?;
    if src_stride < min_stride || bytes.len() < src_stride.checked_mul(h)? {
        return None;
    }
    for row in 0..h {
        let src = &bytes[row * src_stride..row * src_stride + min_stride];
        let dst = &mut out[row * w * 4..(row + 1) * w * 4];
        for pair in 0..(w / 2) {
            let s = &src[pair * 4..pair * 4 + 4];
            write_yuv_to_bgrx(&mut dst[pair * 8..pair * 8 + 4], s[0], s[1], s[3], coeff);
            write_yuv_to_bgrx(
                &mut dst[pair * 8 + 4..pair * 8 + 8],
                s[2],
                s[1],
                s[3],
                coeff,
            );
        }
        if !w.is_multiple_of(2) {
            let pair = w / 2;
            let s = &src[pair * 4..pair * 4 + 4];
            write_yuv_to_bgrx(&mut dst[pair * 8..pair * 8 + 4], s[0], s[1], s[3], coeff);
        }
    }
    Some(())
}

struct YuvCoeff {
    y_offset: i32,
    y_scale: i32,
    r_v: i32,
    g_u: i32,
    g_v: i32,
    b_u: i32,
}

fn yuv_coeff(matrix: CameraColorMatrix, full_range: bool) -> YuvCoeff {
    let (y_offset, y_scale) = if full_range { (0, 256) } else { (16, 298) };
    let (r_v, g_u, g_v, b_u) = match (matrix, full_range) {
        (CameraColorMatrix::Bt709, false) => (459, 55, 136, 541),
        (CameraColorMatrix::Bt709, true) => (403, 48, 120, 475),
        (CameraColorMatrix::Bt2020, false) => (430, 48, 166, 548),
        (CameraColorMatrix::Bt2020, true) => (378, 42, 146, 482),
        (CameraColorMatrix::Bt601, false) => (409, 100, 208, 516),
        (CameraColorMatrix::Bt601, true) => (359, 88, 183, 454),
    };
    YuvCoeff {
        y_offset,
        y_scale,
        r_v,
        g_u,
        g_v,
        b_u,
    }
}

fn write_yuv_to_bgrx(dst: &mut [u8], luma: u8, u_chroma: u8, v_chroma: u8, coeff: &YuvCoeff) {
    let base = coeff.y_scale * (i32::from(luma) - coeff.y_offset) + 128;
    let cb = i32::from(u_chroma) - 128;
    let cr = i32::from(v_chroma) - 128;
    let red = ((base + coeff.r_v * cr) >> 8).clamp(0, 255) as u8;
    let green = ((base - coeff.g_u * cb - coeff.g_v * cr) >> 8).clamp(0, 255) as u8;
    let blue = ((base + coeff.b_u * cb) >> 8).clamp(0, 255) as u8;
    dst[0] = blue;
    dst[1] = green;
    dst[2] = red;
    dst[3] = 0xff;
}

#[cfg(test)]
mod tests;
