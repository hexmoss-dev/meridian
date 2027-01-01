use std::{
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    rc::Rc,
    time::Instant,
};

use meridian_kms::{
    Commit, Device, KmsError, Plane, Request,
    drm::control::{framebuffer, property},
};
use meridian_vulkan as vulkan;

use super::{
    super::{
        super::gpu::want_signalled_by,
        committer::{Hold, merge_hold},
        overlay::{Overlay, Zpos},
        pacing::{fence_deadline, shown_at, vrr_fence_deadline},
        yuv,
    },
    CursorShown, LayoutCheck, Pending, Primary, Queued, Screen, Signal, is_transient_kms_error,
    raw,
};

#[derive(Clone, Copy, Default)]
pub(super) struct CommitTiming {
    pub shown: Option<Instant>,
    pub not_before: Option<Instant>,
}

impl CommitTiming {
    pub(super) const fn for_frame(shown: Instant, not_before: Option<Instant>) -> Self {
        Self {
            shown: Some(shown),
            not_before,
        }
    }

    pub(super) const fn direct(not_before: Option<Instant>) -> Self {
        Self {
            shown: None,
            not_before,
        }
    }
}

impl Screen {
    fn can_skip_check(&self, primary: &Primary, how: Commit) -> bool {
        let primary_proven = match primary {
            Primary::Kept => true,
            Primary::Slot(_) => self.proven && self.direct_shown.is_none(),
            Primary::Client(next) => {
                let same_layout = self.direct_shown.as_ref().is_some_and(|shown| {
                    next.laid_out_as(shown) && next.held.encoding == shown.held.encoding
                });
                let fb_checked = self.scanned.iter().any(|entry| {
                    Rc::ptr_eq(&entry.framebuffer, &next.framebuffer)
                        && entry.checked[usize::from(how.immediate)]
                });
                same_layout && fb_checked
            }
        };
        LayoutCheck {
            proven: self.layout_proven,
            failing: self.failing,
            modeset: how.modeset,
            cursor_changed: self.cursor_needs_check(how.immediate),
            overlays_changed: self.overlays.iter().any(Overlay::changed),
            signal_same: self.committed.as_ref() == Some(&self.wanted),
            immediate_same: self.checked_immediate == how.immediate,
            primary_proven,
        }
        .can_skip()
    }

    fn record_checked(&mut self, primary: &Primary, how: Commit) {
        if how.modeset || self.committed.as_ref() != Some(&self.wanted) {
            for entry in &mut self.scanned {
                entry.checked = [false; 2];
            }
        }
        if let Primary::Client(scanned) = primary
            && let Some(entry) = self
                .scanned
                .iter_mut()
                .find(|entry| Rc::ptr_eq(&entry.framebuffer, &scanned.framebuffer))
        {
            entry.checked[usize::from(how.immediate)] = true;
        }
        self.layout_proven = true;
        self.checked_immediate = how.immediate;
    }

    fn check_commit(
        &mut self,
        device: &Device,
        request: &Request,
        primary: &Primary,
        fence: Option<BorrowedFd<'_>>,
        how: Commit,
        timing: CommitTiming,
    ) -> Result<bool, KmsError> {
        if self.can_skip_check(primary, how) {
            return Ok(false);
        }
        if let Err(error) = device.check(request, how) {
            if !how.modeset
                && (self.retry_without_seamless_mode(device, primary, fence, how.immediate, timing)
                    || self.retry_vrr_with_modeset(device, primary, fence, timing))
            {
                return Ok(true);
            }
            return Err(error);
        }
        Ok(false)
    }

    fn resets_async_refusal(&self) -> bool {
        self.committed
            .as_ref()
            .is_some_and(|before| self.wanted.resets_async_refusal(before))
    }

    pub(super) fn modeset(&self) -> bool {
        let Some(committed) = &self.committed else {
            return true;
        };
        signal_needs_modeset(committed, &self.wanted, self.vrr_needs_modeset, |mode| {
            self.refresh_policy.is_seamless(mode)
        })
    }

    pub(super) fn commit(
        &mut self,
        device: &Device,
        primary: &Primary,
        fence: Option<BorrowedFd<'_>>,
        modeset: bool,
        immediate: bool,
        timing: CommitTiming,
    ) -> Result<(), KmsError> {
        let framebuffer = match primary {
            Primary::Kept => None,
            Primary::Slot(slot) => self.swapchain.as_ref().map(|swapchain| {
                let (width, height) = swapchain.size();
                (
                    swapchain.slot(*slot).framebuffer(),
                    [0, 0, u64::from(width) << 16, u64::from(height) << 16],
                )
            }),
            Primary::Client(scanned) => Some((scanned.framebuffer.handle(), scanned.src)),
        };
        if modeset
            && matches!(self.committed_cursor, CursorShown::At(..))
            && !matches!(self.wanted_cursor, CursorShown::At(..))
        {
            self.cursor_off()?;
        }
        let cursor_changed = self.cursor.is_some() && self.committed_cursor != self.wanted_cursor;
        let signal_changed = self.committed.as_ref() != Some(&self.wanted);
        let overlays_changed = self.overlays.iter().any(Overlay::changed);
        let primary_only = matches!(primary, Primary::Client(_))
            && !modeset
            && !signal_changed
            && !cursor_changed
            && !overlays_changed;
        let fences = self.commit_fences(fence, cursor_changed);
        let what = self.describe_commit(primary, cursor_changed, modeset, immediate);
        let mut request = Request::new();
        let before = self.committed.as_ref().filter(|_| !modeset);
        // The thread commits it after this returns, with a fence of its own.
        let fence = fence.and_then(|fd| fd.try_clone_to_owned().ok());
        let blobs = self.build(
            &mut request,
            device,
            framebuffer,
            fence.as_ref().map(AsRawFd::as_raw_fd),
            before,
        )?;
        if let Primary::Client(scanned) = primary {
            yuv::set_encoding(&mut request, &self.plane, &scanned.held)?;
        }
        let cursor_fence = self.build_cursor(&mut request, modeset)?;
        for overlay in &self.overlays {
            overlay.build(&mut request, self.crtc.handle, modeset)?;
        }
        let how = Commit {
            modeset,
            event: true,
            immediate,
        };
        let hold = self.held_back(&mut request, timing, modeset || immediate)?;
        // Refused here, the caller can still show the frame otherwise.
        if self.check_commit(
            device,
            &request,
            primary,
            fence.as_ref().map(AsFd::as_fd),
            how,
            timing,
        )? {
            return Ok(());
        }
        if let Some(fence) = &fence
            && let Some(by) = self.fence_deadline(timing.not_before.or(timing.shown))
        {
            want_signalled_by(fence.as_fd(), by);
        }
        self.hint_client_fence(primary, immediate, timing.not_before);
        let unheld = hold.as_ref().is_none_or(|hold| hold.cursor.is_none());
        let committed_at = Instant::now();
        let serial = self
            .commits
            .commit(request, how, (blobs, fence, cursor_fence), hold)?;
        let pending = Pending {
            at: committed_at,
            what,
            fences,
            serial,
            primary_only,
            immediate,
        };
        self.record_queued(primary, how, unheld, cursor_changed, pending);
        Ok(())
    }

    fn commit_fences(
        &self,
        fence: Option<BorrowedFd<'_>>,
        cursor_changed: bool,
    ) -> Vec<(&'static str, OwnedFd)> {
        let mut fences = Vec::new();
        if let Some(fence) = fence.and_then(|fd| fd.try_clone_to_owned().ok()) {
            fences.push(("frame", fence));
        }
        if cursor_changed
            && let Some(fence) = self
                .cursor
                .as_ref()
                .and_then(|cursor| cursor.fence.as_ref())
                .and_then(vulkan::Ended::sync_file)
                .and_then(|fd| fd.try_clone_to_owned().ok())
        {
            fences.push(("cursor", fence));
        }
        fences
    }

    fn record_queued(
        &mut self,
        primary: &Primary,
        how: Commit,
        unheld: bool,
        cursor_changed: bool,
        pending: Pending,
    ) {
        self.record_cursor_commit(unheld, cursor_changed, pending.at);
        self.cursor_queued();
        for overlay in &mut self.overlays {
            overlay.queued_now();
        }
        self.record_checked(primary, how);
        self.async_refused &= !self.resets_async_refusal();
        if self
            .committed
            .as_ref()
            .is_some_and(|before| self.wanted.modeset_from(before))
        {
            self.vrr_rejected = None;
        }
        if self
            .committed
            .as_ref()
            .is_some_and(|before| before.mode != self.wanted.mode)
        {
            self.grid.forget();
        }
        self.committed = Some(self.wanted.clone());
        self.queued = true;
        self.pending = Some(pending);
        self.failing = false;
        self.primary_queued = match primary {
            Primary::Kept => Queued::Kept,
            Primary::Slot(_) => Queued::Swapchain,
            Primary::Client(scanned) => Queued::Client(scanned.clone()),
        };
    }

    fn describe_commit(
        &self,
        primary: &Primary,
        cursor_changed: bool,
        modeset: bool,
        immediate: bool,
    ) -> String {
        format!(
            "primary={} cursor={} overlays={} signal={} modeset={} immediate={}",
            match primary {
                Primary::Kept => "kept",
                Primary::Slot(_) => "drawn",
                Primary::Client(_) => "client",
            },
            if cursor_changed { "changed" } else { "kept" },
            self.overlays
                .iter()
                .filter(|overlay| overlay.changed())
                .count(),
            u8::from(self.committed.as_ref() != Some(&self.wanted)),
            u8::from(modeset),
            u8::from(immediate),
        )
    }

    /// Retries a rejected flip with the previously committed mode. Rejects the
    /// candidate mode only if reverting it makes the commit pass, avoiding
    /// false blacklisting when an overlay or direct-scanout plane caused the failure.
    fn retry_without_seamless_mode(
        &mut self,
        device: &Device,
        primary: &Primary,
        fence: Option<BorrowedFd<'_>>,
        immediate: bool,
        timing: CommitTiming,
    ) -> bool {
        let Some((previous, rejected)) = self
            .committed
            .as_ref()
            .and_then(|before| before.mode)
            .zip(self.wanted.mode)
            .filter(|(previous, next)| previous != next)
        else {
            return false;
        };
        self.wanted.mode = Some(previous);
        if self
            .commit(device, primary, fence, false, immediate, timing)
            .is_ok()
        {
            self.refresh_policy.reject(rejected);
            return true;
        }
        self.wanted.mode = Some(rejected);
        false
    }

    /// Retries a rejected flip with `ALLOW_MODESET` when toggling `VRR_ENABLED`,
    /// caching per-CRTC modeset requirement or reverting VRR if even modeset fails.
    fn retry_vrr_with_modeset(
        &mut self,
        device: &Device,
        primary: &Primary,
        fence: Option<BorrowedFd<'_>>,
        timing: CommitTiming,
    ) -> bool {
        let committed_vrr = self.committed.as_ref().map(|before| before.vrr);
        try_vrr_modeset_fallback(
            self,
            committed_vrr,
            |screen| &mut screen.wanted.vrr,
            |screen| &mut screen.vrr_needs_modeset,
            |screen| &mut screen.vrr_rejected,
            |screen, modeset| screen.commit(device, primary, fence, modeset, false, timing),
        )
    }

    fn held_back(
        &self,
        request: &mut Request,
        timing: CommitTiming,
        at_once: bool,
    ) -> Result<Option<Hold>, KmsError> {
        let cursor_hold = timing.shown.and_then(|shown| self.hold_for(shown, at_once));
        let timed_until = timing
            .not_before
            .filter(|&until| self.wanted.vrr && !at_once && until > Instant::now());
        let hold = merge_hold(cursor_hold, timed_until);
        if hold.as_ref().is_some_and(|hold| hold.cursor.is_some())
            && let Some(cursor) = &self.cursor
        {
            let (plane, props) = (cursor.plane.handle, &cursor.plane.props);
            request.set(plane, props, "CRTC_ID", raw(self.crtc.handle))?;
        }
        Ok(hold)
    }

    fn hint_client_fence(&self, primary: &Primary, immediate: bool, not_before: Option<Instant>) {
        if immediate {
            return;
        }
        let Primary::Client(scanned) = primary else {
            return;
        };
        if scanned.held.dmabuf.written() {
            return;
        }
        let by = if self.wanted.vrr {
            not_before
                .and_then(|until| self.fence_deadline(Some(until)))
                .or_else(|| {
                    let expected = self.rhythm.expected_interval(self.longest);
                    vrr_fence_deadline(self.refreshed, self.period(), self.longest, expected)
                })
        } else {
            self.fence_deadline(None)
        };
        let Some(by) = by else {
            return;
        };
        for plane in scanned.held.dmabuf.planes() {
            if let Ok(sync_file) = vulkan::export_sync_file(plane.fd.as_fd(), vulkan::Access::Read)
            {
                want_signalled_by(sync_file.as_fd(), by);
            }
        }
    }

    pub(super) fn fence_deadline(&self, shown: Option<Instant>) -> Option<Instant> {
        let mode = self.wanted.mode?;
        let period = self.period();
        let target =
            shown.unwrap_or_else(|| shown_at(Instant::now(), self.refreshed, period, false));
        let (_, active) = mode.size();
        let (sync_start, _, lines) = mode.vsync();
        Some(fence_deadline(
            target,
            period,
            (active.min(sync_start), lines),
        ))
    }

    pub(super) fn build(
        &self,
        request: &mut Request,
        device: &Device,
        framebuffer: Option<(framebuffer::Handle, [u64; 4])>,
        fence: Option<i32>,
        before: Option<&Signal>,
    ) -> Result<Vec<meridian_kms::Blob>, KmsError> {
        let wanted = &self.wanted;
        let mode = wanted
            .mode
            .ok_or(KmsError::Missing("a mode for a display lit"))?;
        let (crtc, crtc_props) = (self.crtc.handle, &self.crtc.props);
        let (connector, connector_props) = (self.connector.handle, &self.connector.props);
        let mut blobs = Vec::new();
        if before.is_none() {
            request.set(connector, connector_props, "CRTC_ID", raw(crtc))?;
            if let Some(value) = connector_link_status_reset(connector_props) {
                request.set(connector, connector_props, "link-status", value)?;
            }
            let blob = device.blob_of(&mode)?;
            request.set(crtc, crtc_props, "MODE_ID", blob.id())?;
            blobs.push(blob);
            request.set(crtc, crtc_props, "ACTIVE", 1)?;
            reset_crtc_color(request, crtc, crtc_props)?;
            for plane in &self.left_lit {
                request.set(plane.handle, &plane.props, "FB_ID", 0)?;
                request.set(plane.handle, &plane.props, "CRTC_ID", 0)?;
            }
        } else if before.is_some_and(|before| before.mode != wanted.mode) {
            let blob = device.blob_of(&mode)?;
            request.set(crtc, crtc_props, "MODE_ID", blob.id())?;
            blobs.push(blob);
        }
        blobs.extend(self.build_signal(request, device, before)?);
        let Some((framebuffer, [src_x, src_y, src_w, src_h])) = framebuffer else {
            return Ok(blobs);
        };
        let (plane, props) = (self.plane.handle, &self.plane.props);
        if before.is_none() {
            reset_plane_rotation(request, &self.plane)?;
            if let Some(primary_zpos) = Zpos::of(&self.plane).filter(|zpos| zpos.mutable) {
                request.set(plane, props, "zpos", primary_zpos.base())?;
            }
        }
        request.set(plane, props, "FB_ID", raw(framebuffer))?;
        request.set(plane, props, "CRTC_ID", raw(crtc))?;
        request.set(plane, props, "SRC_X", src_x)?;
        request.set(plane, props, "SRC_Y", src_y)?;
        request.set(plane, props, "SRC_W", src_w)?;
        request.set(plane, props, "SRC_H", src_h)?;
        request.set(plane, props, "CRTC_X", 0)?;
        request.set(plane, props, "CRTC_Y", 0)?;
        let (shown_width, shown_height) = mode.size();
        request.set(plane, props, "CRTC_W", u64::from(shown_width))?;
        request.set(plane, props, "CRTC_H", u64::from(shown_height))?;
        if let Some(fence) = fence
            && props.get("IN_FENCE_FD").is_some()
        {
            request.set(
                plane,
                props,
                "IN_FENCE_FD",
                u64::from(fence.cast_unsigned()),
            )?;
        }
        Ok(blobs)
    }

    fn build_signal(
        &self,
        request: &mut Request,
        device: &Device,
        before: Option<&Signal>,
    ) -> Result<Vec<meridian_kms::Blob>, KmsError> {
        let wanted = &self.wanted;
        let (crtc, crtc_props) = (self.crtc.handle, &self.crtc.props);
        let (connector, connector_props) = (self.connector.handle, &self.connector.props);
        let mut blobs = Vec::new();
        if let Some(bpc) = wanted.max_bpc
            && before.is_none_or(|before| before.max_bpc != wanted.max_bpc)
        {
            request.set(connector, connector_props, "max bpc", bpc)?;
        }
        if let Some(colorspace) = wanted.colorspace
            && before.is_none_or(|before| before.colorspace != wanted.colorspace)
        {
            request.set(connector, connector_props, "Colorspace", colorspace)?;
        }
        if connector_props.get("HDR_OUTPUT_METADATA").is_some()
            && before.is_none_or(|before| before.metadata != wanted.metadata)
        {
            let id = match &wanted.metadata {
                Some(metadata) => {
                    let blob = device.blob_of(metadata)?;
                    let id = blob.id();
                    blobs.push(blob);
                    id
                }
                None => 0,
            };
            request.set(connector, connector_props, "HDR_OUTPUT_METADATA", id)?;
        }
        if crtc_props.get("GAMMA_LUT").is_some()
            && before.is_none_or(|before| before.lut != wanted.lut)
        {
            let id = match &wanted.lut {
                Some(lut) => {
                    let blob = device.blob(lut)?;
                    let id = blob.id();
                    blobs.push(blob);
                    id
                }
                None => 0,
            };
            request.set(crtc, crtc_props, "GAMMA_LUT", id)?;
        }
        if crtc_props.get("VRR_ENABLED").is_some()
            && before.is_none_or(|before| before.vrr != wanted.vrr)
        {
            request.set(crtc, crtc_props, "VRR_ENABLED", u64::from(wanted.vrr))?;
        }
        Ok(blobs)
    }

    /// Commits what changed of the signal without a frame, where that is no
    /// modeset, waiting for the card to take it.
    pub fn commit_signal(&mut self, device: &Device) -> Result<(), KmsError> {
        let Some(before) = &self.committed else {
            return Ok(());
        };
        if before == &self.wanted
            || self.wanted.modeset_from(before)
            || (self.vrr_needs_modeset && before.vrr != self.wanted.vrr)
        {
            return Ok(());
        }
        self.commits.idle();
        let mut request = Request::new();
        let _blobs = self.build_signal(&mut request, device, Some(before))?;
        device.commit(&request, Commit::default())?;
        self.committed = Some(self.wanted.clone());
        Ok(())
    }

    /// Turns the display off asynchronously on its committer thread: its CRTC,
    /// its connector and its planes.
    pub fn turn_off(&mut self) -> Result<u64, KmsError> {
        let mut request = Request::new();
        let (crtc, crtc_props) = (self.crtc.handle, &self.crtc.props);
        request.set(self.connector.handle, &self.connector.props, "CRTC_ID", 0)?;
        request.set(crtc, crtc_props, "ACTIVE", 0)?;
        request.set(crtc, crtc_props, "MODE_ID", 0)?;
        let cursor = self.cursor.as_ref().map(|cursor| &cursor.plane);
        let overlays = self.overlays.iter().map(|overlay| &overlay.plane);
        for plane in std::iter::once(&self.plane)
            .chain(&self.left_lit)
            .chain(cursor)
            .chain(overlays)
        {
            request.set(plane.handle, &plane.props, "FB_ID", 0)?;
            request.set(plane.handle, &plane.props, "CRTC_ID", 0)?;
        }
        // event: false avoids EINVAL on atomic commits with no active CRTC.
        let serial = self.commits.commit_notifying(
            request,
            Commit {
                modeset: true,
                ..Commit::default()
            },
            (),
            None,
        )?;
        self.taken_back();
        self.dark = true;
        self.turning_off = Some(serial);
        Ok(serial)
    }
}

/// Linux DRM `DRM_MODE_ROTATE_0` bitmask value (`1 << 0`).
const DRM_MODE_ROTATE_0: u64 = 1;
/// Linux DRM `DRM_MODE_LINK_STATUS_GOOD` enum value.
const DRM_MODE_LINK_STATUS_GOOD: u64 = 0;

pub(super) fn connector_link_status_reset(props: &meridian_kms::Props) -> Option<u64> {
    props
        .get("link-status")
        .filter(|prop| prop.mutable)
        .map(|_| DRM_MODE_LINK_STATUS_GOOD)
}

pub(super) fn plane_rotation_reset(props: &meridian_kms::Props) -> Option<u64> {
    props
        .get("rotation")
        .filter(|prop| prop.mutable && prop.kind == property::ValueType::Bitmask)
        .map(|_| DRM_MODE_ROTATE_0)
}

pub(in super::super) fn reset_plane_rotation(
    request: &mut Request,
    plane: &Plane,
) -> Result<(), KmsError> {
    if let Some(value) = plane_rotation_reset(&plane.props) {
        request.set(plane.handle, &plane.props, "rotation", value)?;
    }
    Ok(())
}

pub(super) fn crtc_color_resets(props: &meridian_kms::Props) -> Vec<&'static str> {
    ["CTM", "DEGAMMA_LUT"]
        .into_iter()
        .filter(|name| props.get(name).is_some_and(|prop| prop.mutable))
        .collect()
}

pub(super) fn reset_crtc_color(
    request: &mut Request,
    crtc: meridian_kms::drm::control::crtc::Handle,
    props: &meridian_kms::Props,
) -> Result<(), KmsError> {
    for name in crtc_color_resets(props) {
        request.set(crtc, props, name, 0)?;
    }
    Ok(())
}

pub(super) fn try_vrr_modeset_fallback<T>(
    state: &mut T,
    committed_vrr: Option<bool>,
    wanted_vrr: fn(&mut T) -> &mut bool,
    vrr_needs_modeset: fn(&mut T) -> &mut bool,
    vrr_rejected: fn(&mut T) -> &mut Option<bool>,
    mut commit: impl FnMut(&mut T, bool) -> Result<(), KmsError>,
) -> bool {
    let target_vrr = *wanted_vrr(state);
    let Some(before_vrr) = committed_vrr.filter(|&before| before != target_vrr) else {
        return false;
    };
    let modeset_error = match commit(state, true) {
        Ok(()) => {
            *vrr_needs_modeset(state) = true;
            *vrr_rejected(state) = None;
            return true;
        }
        Err(error) => error,
    };
    *wanted_vrr(state) = before_vrr;
    if commit(state, false).is_ok() {
        if !is_transient_kms_error(&modeset_error, true) {
            *vrr_rejected(state) = Some(target_vrr);
        }
        return true;
    }
    *wanted_vrr(state) = target_vrr;
    false
}

pub(super) fn signal_needs_modeset(
    committed: &Signal,
    wanted: &Signal,
    vrr_needs_modeset: bool,
    is_seamless: impl FnOnce(meridian_kms::drm::control::Mode) -> bool,
) -> bool {
    if vrr_needs_modeset && wanted.vrr != committed.vrr {
        return true;
    }
    if !wanted.modeset_from(committed) {
        return false;
    }
    if wanted.colorspace != committed.colorspace
        || wanted.metadata != committed.metadata
        || wanted.max_bpc != committed.max_bpc
    {
        return true;
    }
    match (committed.mode, wanted.mode) {
        (Some(before), Some(after)) => before.size() != after.size() || !is_seamless(after),
        _ => true,
    }
}
