use std::{
    ffi::c_int,
    os::fd::{BorrowedFd, OwnedFd},
};

use crate::{
    avcodec::{AvcodecError, video::validated_dimensions},
    gpu::{ColorEncoding, Planes},
};

// Matches AV_DRM_MAX_PLANES in libavutil/hwcontext_drm.h.
pub(crate) const AV_DRM_MAX_PLANES: usize = 4;

// Sentinel modifier (fourcc_mod_code(NONE, DRM_FORMAT_RESERVED)).
pub(crate) const DRM_FORMAT_MOD_INVALID: u64 = (1u64 << 56) - 1;

const DRM_FORMAT_R8: u32 = u32::from_le_bytes(*b"R8  ");
const DRM_FORMAT_GR88: u32 = u32::from_le_bytes(*b"GR88");
const DRM_FORMAT_R16: u32 = u32::from_le_bytes(*b"R16 ");
const DRM_FORMAT_GR32: u32 = u32::from_le_bytes(*b"GR32");
const DRM_FORMAT_NV12: u32 = u32::from_le_bytes(*b"NV12");
const DRM_FORMAT_P010: u32 = u32::from_le_bytes(*b"P010");

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AvDrmObjectDescriptor {
    pub(crate) fd: c_int,
    pub(crate) size: usize,
    pub(crate) format_modifier: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AvDrmPlaneDescriptor {
    pub(crate) object_index: c_int,
    pub(crate) offset: isize,
    pub(crate) pitch: isize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AvDrmLayerDescriptor {
    pub(crate) format: u32,
    pub(crate) nb_planes: c_int,
    pub(crate) planes: [AvDrmPlaneDescriptor; AV_DRM_MAX_PLANES],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AvDrmFrameDescriptor {
    pub(crate) nb_objects: c_int,
    pub(crate) objects: [AvDrmObjectDescriptor; AV_DRM_MAX_PLANES],
    pub(crate) nb_layers: c_int,
    pub(crate) layers: [AvDrmLayerDescriptor; AV_DRM_MAX_PLANES],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidatedDrmFrame {
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) planes: Vec<(c_int, u32, u32)>,
}

pub(crate) fn validate_drm_descriptor(
    desc: &AvDrmFrameDescriptor,
    width: u32,
    height: u32,
) -> Result<ValidatedDrmFrame, AvcodecError> {
    let reject = || AvcodecError::UnsupportedFrame(-1);
    let _ = validated_dimensions(width.cast_signed(), height.cast_signed(), 0)?;
    let nb_objects = usize::try_from(desc.nb_objects)
        .ok()
        .filter(|&n| (1..=AV_DRM_MAX_PLANES).contains(&n))
        .ok_or_else(reject)?;
    let (fourcc, raw_planes) = collect_drm_layers(desc)?;
    let mut modifier: Option<u64> = None;
    let mut planes = Vec::with_capacity(raw_planes.len());
    for (plane_idx, plane) in raw_planes.iter().enumerate() {
        let (fd, plane_mod, offset, stride) = validate_drm_plane(
            plane,
            &desc.objects[..nb_objects],
            fourcc,
            plane_idx,
            (width, height),
        )?;
        if let Some(expected) = modifier
            && expected != plane_mod
        {
            return Err(reject());
        }
        modifier = Some(plane_mod);
        planes.push((fd, offset, stride));
    }
    Ok(ValidatedDrmFrame {
        fourcc,
        modifier: modifier.ok_or_else(reject)?,
        width,
        height,
        planes,
    })
}

fn collect_drm_layers(
    desc: &AvDrmFrameDescriptor,
) -> Result<(u32, Vec<AvDrmPlaneDescriptor>), AvcodecError> {
    let reject = || AvcodecError::UnsupportedFrame(-1);
    let nb_layers = usize::try_from(desc.nb_layers)
        .ok()
        .filter(|&n| (1..=AV_DRM_MAX_PLANES).contains(&n))
        .ok_or_else(reject)?;
    if nb_layers == 1 {
        let layer = &desc.layers[0];
        let nb_planes = usize::try_from(layer.nb_planes)
            .ok()
            .filter(|&n| (1..=AV_DRM_MAX_PLANES).contains(&n))
            .ok_or_else(reject)?;
        if layer.format == 0 {
            return Err(reject());
        }
        return Ok((layer.format, layer.planes[..nb_planes].to_vec()));
    }
    if nb_layers == 2 && desc.layers[0].nb_planes == 1 && desc.layers[1].nb_planes == 1 {
        // libavutil maps VA-API surfaces using VA_EXPORT_SURFACE_SEPARATE_LAYERS,
        // emitting R8+GR88 for NV12 and R16+GR32 for P010.
        let fourcc = match (desc.layers[0].format, desc.layers[1].format) {
            (DRM_FORMAT_R8, DRM_FORMAT_GR88) => DRM_FORMAT_NV12,
            (DRM_FORMAT_R16, DRM_FORMAT_GR32) => DRM_FORMAT_P010,
            _ => return Err(reject()),
        };
        return Ok((
            fourcc,
            vec![desc.layers[0].planes[0], desc.layers[1].planes[0]],
        ));
    }
    Err(reject())
}

fn validate_drm_plane(
    plane: &AvDrmPlaneDescriptor,
    objects: &[AvDrmObjectDescriptor],
    fourcc: u32,
    plane_idx: usize,
    (width, height): (u32, u32),
) -> Result<(c_int, u64, u32, u32), AvcodecError> {
    let reject = || AvcodecError::UnsupportedFrame(-1);
    let obj_idx = usize::try_from(plane.object_index).map_err(|_| reject())?;
    let obj = objects.get(obj_idx).ok_or_else(reject)?;
    if obj.fd < 0 || obj.format_modifier == DRM_FORMAT_MOD_INVALID {
        return Err(reject());
    }
    let offset = u32::try_from(plane.offset).map_err(|_| reject())?;
    let stride = u32::try_from(plane.pitch)
        .ok()
        .filter(|&s| s > 0)
        .ok_or_else(reject)?;
    let (min_row_bytes, rows) = min_plane_geometry(fourcc, plane_idx, width, height);
    if stride < min_row_bytes {
        return Err(reject());
    }
    u64::from(stride)
        .checked_mul(u64::from(rows))
        .and_then(|bytes| u64::from(offset).checked_add(bytes))
        .ok_or_else(reject)?;
    Ok((obj.fd, obj.format_modifier, offset, stride))
}

fn min_plane_geometry(fourcc: u32, plane_idx: usize, width: u32, height: u32) -> (u32, u32) {
    match (fourcc, plane_idx) {
        (DRM_FORMAT_NV12, 0) => (width, height),
        (DRM_FORMAT_NV12, 1) => (width.div_ceil(2).saturating_mul(2), height.div_ceil(2)),
        (DRM_FORMAT_P010, 0) => (width.saturating_mul(2), height),
        (DRM_FORMAT_P010, 1) => (width.div_ceil(2).saturating_mul(4), height.div_ceil(2)),
        _ => (1, height),
    }
}

pub(super) fn export_drm_descriptor(
    desc: &AvDrmFrameDescriptor,
    width: u32,
    height: u32,
    encoding: ColorEncoding,
) -> Result<Planes, AvcodecError> {
    let validated = validate_drm_descriptor(desc, width, height)?;
    let mut planes = Vec::with_capacity(validated.planes.len());
    for (raw_fd, offset, stride) in validated.planes {
        // SAFETY: `raw_fd >= 0` is owned by the live `drm_frame` until `av_frame_unref`.
        let owned: OwnedFd = unsafe { BorrowedFd::borrow_raw(raw_fd) }
            .try_clone_to_owned()
            .map_err(|err| AvcodecError::Call {
                what: "dup(drm_prime_fd)",
                code: -err.raw_os_error().unwrap_or(libc::EMFILE),
            })?;
        planes.push((owned, offset, stride));
    }
    Ok(Planes {
        fourcc: validated.fourcc,
        modifier: validated.modifier,
        width: validated.width,
        height: validated.height,
        planes,
        encoding,
    })
}
