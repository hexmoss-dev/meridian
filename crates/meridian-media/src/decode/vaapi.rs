//! Hardware video decoding through runtime-loaded `libavcodec` VA-API hwaccel
//! and `AV_PIX_FMT_DRM_PRIME` dmabuf export (zero link-time `FFmpeg` or `libva`
//! dependency).

use std::{
    collections::{HashMap, VecDeque},
    ffi::{c_int, c_void},
    os::fd::BorrowedFd,
};

use rustix::event::PollFlags;

use crate::{
    avcodec::{
        SendStatus,
        vaapi::{EXTRA_HW_FRAMES, OwnedAvFrame, VaapiSession},
    },
    container::VideoCodec,
    gpu::{ColorEncoding, Planes},
};

use super::{DecodeBuffers, DecodeError, Decoder, Fed};

// Bounds cached VA-API surface slots per hardware frames context
// (max 16 DPB references + EXTRA_HW_FRAMES + driver headroom).
const MAX_VAAPI_SLOTS: usize = 64;

// Maximum decoded frames queued ahead of Decoder::take, keeping extra
// surfaces available for compositor-held slots.
const MAX_READY_FRAMES: usize = (EXTRA_HW_FRAMES as usize) / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SurfaceMeta {
    pub(super) surface_id: u32,
    pub(super) frames_ctx_id: usize,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pts: u64,
    pub(super) encoding: ColorEncoding,
}

struct PendingSwitch<F> {
    meta: SurfaceMeta,
    frame: F,
    planes: Planes,
}

pub(super) struct SurfaceSlotCache<F> {
    pool_key: Option<(usize, u32, u32)>,
    surface_to_slot: HashMap<u32, usize>,
    planes: Vec<Planes>,
    in_flight: Vec<Option<F>>,
    ready: VecDeque<(usize, u64)>,
    pending_switch: Option<PendingSwitch<F>>,
}

impl<F> SurfaceSlotCache<F> {
    pub(super) fn new() -> Self {
        Self {
            pool_key: None,
            surface_to_slot: HashMap::new(),
            planes: Vec::new(),
            in_flight: Vec::new(),
            ready: VecDeque::new(),
            pending_switch: None,
        }
    }

    pub(super) fn can_accept(&self) -> bool {
        self.pending_switch.is_none() && self.ready.len() < MAX_READY_FRAMES
    }

    pub(super) fn buffers(&self) -> &[Planes] {
        &self.planes
    }

    pub(super) fn push(
        &mut self,
        meta: SurfaceMeta,
        frame: F,
        export: impl FnOnce(&F) -> Result<Planes, DecodeError>,
    ) -> Result<(), DecodeError> {
        let key = (meta.frames_ctx_id, meta.width, meta.height);
        if self.pool_key.is_some_and(|current| current != key) {
            if !self.ready.is_empty() {
                let planes = export(&frame)?;
                self.pending_switch = Some(PendingSwitch {
                    meta,
                    frame,
                    planes,
                });
                return Ok(());
            }
            self.clear_pool();
        }
        self.pool_key = Some(key);
        if let Some(&slot) = self.surface_to_slot.get(&meta.surface_id) {
            self.planes[slot].encoding = meta.encoding;
            self.in_flight[slot] = Some(frame);
            self.ready.push_back((slot, meta.pts));
            return Ok(());
        }
        if self.planes.len() >= MAX_VAAPI_SLOTS {
            return Err(DecodeError::TooLarge(
                self.planes.len() + 1,
                MAX_VAAPI_SLOTS,
            ));
        }
        let planes = export(&frame)?;
        let slot = self.planes.len();
        self.planes.push(planes);
        self.in_flight.push(Some(frame));
        self.surface_to_slot.insert(meta.surface_id, slot);
        self.ready.push_back((slot, meta.pts));
        Ok(())
    }

    pub(super) fn take(&mut self) -> Option<(usize, u64)> {
        if let Some(item) = self.ready.pop_front() {
            return Some(item);
        }
        let pending = self.pending_switch.take()?;
        self.clear_pool();
        self.pool_key = Some((
            pending.meta.frames_ctx_id,
            pending.meta.width,
            pending.meta.height,
        ));
        self.planes.push(pending.planes);
        self.in_flight.push(Some(pending.frame));
        self.surface_to_slot.insert(pending.meta.surface_id, 0);
        Some((0, pending.meta.pts))
    }

    pub(super) fn give_back(&mut self, slot: usize) {
        if let Some(holder) = self.in_flight.get_mut(slot) {
            *holder = None;
        }
    }

    pub(super) fn reset_frames(&mut self) {
        self.ready.clear();
        self.pending_switch = None;
        for holder in &mut self.in_flight {
            *holder = None;
        }
    }

    fn clear_pool(&mut self) {
        self.pool_key = None;
        self.surface_to_slot.clear();
        self.planes.clear();
        self.in_flight.clear();
    }
}

/// Hardware video decoder outputting DRM PRIME dmabuf [`Planes`] via VA-API.
pub struct VaapiDecoder {
    session: VaapiSession,
    cache: SurfaceSlotCache<OwnedAvFrame>,
    draining: bool,
    last_pts: u64,
}

impl VaapiDecoder {
    /// Whether runtime `libavcodec` VA-API support and a usable `/dev/dri/renderD*`
    /// node are available for `codec`.
    #[must_use]
    pub fn supports(codec: impl Into<VideoCodec>) -> bool {
        VaapiSession::supports_codec(codec.into())
    }

    /// Opens a VA-API decoder for `codec` (H.264, H.265, VP8, VP9, or AV1),
    /// enumerating `/dev/dri/renderD*` nodes.
    ///
    /// # Errors
    /// When `libavcodec`, VA-API hwaccel for `codec`, or a working render node
    /// is unavailable.
    pub fn open(codec: impl Into<VideoCodec>) -> Result<Self, DecodeError> {
        Self::open_on_device(codec, None)
    }

    /// Opens a VA-API decoder for `codec`, preferring the render node whose
    /// `st_rdev` equals `device` before trying other `/dev/dri/renderD*` nodes.
    ///
    /// # Errors
    /// When `libavcodec`, VA-API hwaccel for `codec`, or a working render node
    /// is unavailable.
    pub fn open_on_device(
        codec: impl Into<VideoCodec>,
        device: Option<u64>,
    ) -> Result<Self, DecodeError> {
        let session = VaapiSession::open_codec(codec.into(), device)?;
        Ok(Self::from_session(session))
    }

    #[expect(
        unsafe_code,
        reason = "forwards validated AVCodecParameters pointer to libavcodec"
    )]
    pub(crate) unsafe fn open_from_parameters(
        codec_id: c_int,
        codecpar: *const c_void,
        avcodec_major: u32,
        preferred_device: Option<u64>,
    ) -> Result<Self, DecodeError> {
        // SAFETY: upheld by caller.
        let session = unsafe {
            VaapiSession::open_from_parameters(codec_id, codecpar, avcodec_major, preferred_device)?
        };
        Ok(Self::from_session(session))
    }

    fn from_session(session: VaapiSession) -> Self {
        Self {
            session,
            cache: SurfaceSlotCache::new(),
            draining: false,
            last_pts: 0,
        }
    }

    /// Resets internal decoder buffers and drops queued/in-flight frame references
    /// (for example after a seek), keeping cached dmabuf exports for the active pool.
    pub fn reset(&mut self) {
        self.session.flush();
        self.draining = false;
        self.cache.reset_frames();
    }

    fn drain_frames(&mut self, fallback_pts: u64) -> Result<(), DecodeError> {
        drain_session_into_cache(
            &mut self.session,
            &mut self.cache,
            &mut self.draining,
            fallback_pts,
        )
    }
}

fn drain_session_into_cache(
    session: &mut VaapiSession,
    cache: &mut SurfaceSlotCache<OwnedAvFrame>,
    draining: &mut bool,
    fallback_pts: u64,
) -> Result<(), DecodeError> {
    let fallback_i64 = i64::try_from(fallback_pts).unwrap_or(i64::MAX);
    while cache.can_accept() {
        let Some((received, frame)) = session.receive_frame(fallback_i64)? else {
            *draining = false;
            break;
        };
        let meta = SurfaceMeta {
            surface_id: received.surface_id,
            frames_ctx_id: received.frames_ctx_id,
            width: received.width,
            height: received.height,
            pts: u64::try_from(received.pts).unwrap_or(fallback_pts),
            encoding: received.encoding,
        };
        cache.push(meta, frame, |owned| {
            Ok(session.export_drm_planes(owned, meta.width, meta.height, meta.encoding)?)
        })?;
    }
    Ok(())
}

pub(super) fn take_with_drain<F, E>(
    cache: &mut SurfaceSlotCache<F>,
    draining: bool,
    drain: impl FnOnce(&mut SurfaceSlotCache<F>) -> Result<(), E>,
) -> Result<Option<(usize, u64)>, E> {
    if let Some(frame) = cache.take() {
        return Ok(Some(frame));
    }
    if draining && cache.can_accept() {
        drain(cache)?;
    }
    Ok(cache.take())
}

impl Decoder for VaapiDecoder {
    fn ready_on(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    fn ready_for(&self) -> PollFlags {
        PollFlags::empty()
    }

    fn feed(&mut self, number: u64, picture: &[u8]) -> Result<Fed, DecodeError> {
        self.draining = false;
        self.last_pts = number;
        self.drain_frames(number)?;
        if !self.cache.can_accept() {
            return Ok(Fed::Full);
        }
        let pts = i64::try_from(number).unwrap_or(i64::MAX);
        if self.session.send(pts, picture)? == SendStatus::Full {
            self.drain_frames(number)?;
            if !self.cache.can_accept() || self.session.send(pts, picture)? == SendStatus::Full {
                return Ok(Fed::Full);
            }
        }
        self.drain_frames(number)?;
        Ok(Fed::Accepted)
    }

    fn buffers(&self) -> DecodeBuffers<'_> {
        DecodeBuffers::Dmabuf(self.cache.buffers())
    }

    fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
        let session = &mut self.session;
        let draining = &mut self.draining;
        let last_pts = self.last_pts;
        take_with_drain(&mut self.cache, *draining, |cache| {
            drain_session_into_cache(session, cache, draining, last_pts)
        })
    }

    fn give_back(&mut self, buffer: usize) -> Result<(), DecodeError> {
        self.cache.give_back(buffer);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DecodeError> {
        self.session.send_eof()?;
        self.draining = true;
        self.drain_frames(self.last_pts)
    }
}

#[cfg(test)]
mod tests;
