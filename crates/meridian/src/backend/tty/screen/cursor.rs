use std::{
    os::fd::{AsRawFd, OwnedFd},
    sync::Arc,
    time::{Duration, Instant},
};

use meridian_kms::{
    Commit, Device, Format, KmsError, MOD_LINEAR, Plane, Request, Swapchain,
    drm::control::{crtc, framebuffer},
};
use meridian_vulkan::{self as vulkan, Texture};
use tracing::warn;

use super::{
    super::{
        super::gpu::Gpu,
        committer::{CursorHold, Hold},
        overlay::{Overlay, Zpos},
        pacing::direct_lead,
        picture::unchanged,
    },
    AR24, CursorPlane, CursorShown, Screen,
    commit::reset_plane_rotation,
    on_panel, raw, renders,
    swapchain::import_all,
};
use crate::{
    geometry::{Physical, Point, Rectangle, Size, Transform},
    render::{OutputElement, Painted, target::Target},
    scene,
};

impl Screen {
    pub(super) fn rebind_cursor_gpu(&mut self, gpu: &mut Gpu) {
        let Some(cursor) = &mut self.cursor else {
            return;
        };
        if gpu.node().is_none() {
            self.cursor = None;
            self.wanted_cursor = CursorShown::Off;
            self.committed_cursor = CursorShown::Unknown;
            return;
        }
        match import_all(gpu, &cursor.swapchain) {
            Ok(targets) => {
                cursor.targets = targets.into_iter().flatten().collect();
                cursor.images.iter_mut().for_each(Vec::clear);
            }
            Err(error) => {
                warn!(
                    "the cursor on {} is drawn with the rest after GPU reset: {error:#}",
                    self.output.name()
                );
                self.cursor = None;
                self.wanted_cursor = CursorShown::Off;
                self.committed_cursor = CursorShown::Unknown;
            }
        }
    }

    pub(in crate::backend::tty) fn cursor_changed(&self) -> bool {
        self.cursor.is_some() && self.committed_cursor != self.wanted_cursor
    }

    pub(super) fn cursor_needs_check(&self, immediate: bool) -> bool {
        if !self.cursor_changed() {
            return false;
        }
        if immediate {
            return true;
        }
        let Some((cursor, mode)) = self.cursor.as_ref().zip(self.wanted.mode) else {
            return true;
        };
        cursor.fence.is_some()
            || !cursor_moved_in_bounds(
                self.committed_cursor,
                self.wanted_cursor,
                cursor.swapchain.size(),
                mode.size(),
            )
    }

    /// Whether the cursor is currently placed on its hardware plane.
    pub fn cursor_shown(&self) -> bool {
        matches!(self.wanted_cursor, CursorShown::At(..))
    }

    /// Requests the hardware cursor plane off for this frame so the cursor
    /// composites through the main scene pass instead.
    pub fn hide_cursor_plane(&mut self) {
        self.wanted_cursor = CursorShown::Off;
    }

    /// Whether the pointer moved within the cursor-hold activity window.
    pub fn cursor_recently_moved(&self, now: Instant) -> bool {
        cursor_hold_active(self.last_pointer_move, now)
    }

    pub(super) fn hold_for(&self, shown: Instant, at_once: bool) -> Option<Hold> {
        let now = Instant::now();
        if at_once
            || !self.pointing.leads
            || self.wanted.vrr
            || !cursor_hold_active(self.last_pointer_move, now)
        {
            return None;
        }
        let CursorShown::At(..) = self.wanted_cursor else {
            return None;
        };
        let cursor = self.cursor.as_ref()?;
        let period = self.period();
        let until = shown.checked_sub(direct_lead(period).ahead)?;
        if until <= now {
            return None;
        }
        let props = &cursor.plane.props;
        Some(Hold {
            until,
            cursor: Some(CursorHold {
                plane: cursor.plane.handle.into(),
                x: props.handle("CRTC_X")?,
                y: props.handle("CRTC_Y")?,
                feed: Arc::clone(&self.feed),
            }),
        })
    }

    pub(super) fn moves_cursor(&self, shown: Instant) -> bool {
        let changed = self.cursor.is_some() && self.committed_cursor != self.wanted_cursor;
        let follows = self.pointing.moved && self.hold_for(shown, self.modeset()).is_some();
        changed || follows
    }

    /// Whether a commit is held back for the pointer to move the cursor.
    pub fn holds_for_cursor(&self) -> bool {
        self.feed.waiting()
    }

    /// Tells the commit held back where the cursor `painted` shows goes on
    /// the panel, the pointer having moved since its frame, while the plane
    /// holds that image for it. That is the image committed: a frame drawn
    /// ahead meanwhile may want another.
    pub fn follow_cursor(&self, painted: &Painted) {
        let CursorShown::At(slot, _) = self.committed_cursor else {
            return;
        };
        let (Some(cursor), Some(mode)) = (&self.cursor, self.wanted.mode) else {
            return;
        };
        let shown = &painted.elements[painted.cursor.clone()];
        let Some(area) = shown
            .iter()
            .map(|element| element.geometry)
            .reduce(Rectangle::merge)
        else {
            return;
        };
        let turn = self.output.current_transform();
        let (width, height) = cursor.swapchain.size();
        let side = turn.transform_size(Size::<i32, Physical>::from((
            width.cast_signed(),
            height.cast_signed(),
        )));
        let Some((box_loc, at)) = clamped_cursor_box(area.loc, side, turn, mode.size()) else {
            return;
        };
        let (_, image) = cursor_image(shown, box_loc);
        if !cursor_cache_matches(cursor.turn, turn, cursor.target, self.target)
            || !unchanged(&cursor.images[slot], &image)
        {
            return;
        }
        self.feed.moved(at);
    }

    pub(super) fn record_cursor_commit(&mut self, unheld: bool, cursor_changed: bool, at: Instant) {
        self.cursor_commit_at =
            unheld_cursor_moved(unheld, cursor_changed, self.cursor_shown(), at);
    }

    /// When the commit shown was made for a hardware cursor move: from the
    /// cursor hold when held back, or from submission when committed directly.
    pub fn take_cursor_moved(&mut self) -> Option<Instant> {
        let direct = self.cursor_commit_at.take();
        let Some(made) = self.feed.take_made() else {
            return direct;
        };
        if let (Some(at), CursorShown::At(slot, _)) = (made.cursor, self.committed_cursor) {
            self.committed_cursor = CursorShown::At(slot, at);
        }
        Some(made.at)
    }

    pub(super) fn cursor_off(&mut self, device: &Device) -> Result<(), KmsError> {
        self.commits.idle();
        let mut request = Request::new();
        self.build_cursor(&mut request, true)?;
        device.commit(&request, Commit::default())?;
        self.committed_cursor = CursorShown::Off;
        Ok(())
    }

    pub(super) fn cursor_queued(&mut self) {
        let Some(cursor) = &mut self.cursor else {
            return;
        };
        if let CursorShown::At(slot, _) = self.wanted_cursor {
            cursor.swapchain.queue(slot);
        }
        cursor.fence = None;
        self.committed_cursor = self.wanted_cursor;
    }

    /// Takes up `plane` for the cursor, where the plane and the GPU both
    /// take linear ARGB8888, in buffers of the smallest size it may have.
    pub fn take_cursor_plane(&mut self, device: &Device, gpu: &mut Gpu, plane: Plane) {
        let format = Format {
            fourcc: AR24,
            modifier: MOD_LINEAR,
        };
        if !plane.takes(format) || !renders(&gpu.render_formats(), format) {
            return;
        }
        let sizes = cursor_sizes(device.caps().cursor);
        let (swapchain, targets) = match cursor_buffers(device, gpu, sizes[0]) {
            Ok(made) => made,
            Err(error) => {
                warn!(
                    "the cursor on {} is drawn with the rest: {error:#}",
                    self.output.name()
                );
                return;
            }
        };
        self.cursor = Some(CursorPlane {
            plane,
            checked: sizes.len() == 1,
            sizes,
            images: vec![Vec::new(); swapchain.len()],
            turn: Transform::Normal,
            target: Target::SDR,
            targets,
            swapchain,
            retired: Vec::new(),
            fence: None,
        });
    }

    fn fit_cursor(&mut self, device: &Device, gpu: &mut Gpu, area: Size<i32, Physical>) -> bool {
        let turn = self.output.current_transform();
        let lit = self.committed.is_some();
        let crtc = self.crtc.handle;
        let Some(cursor) = &mut self.cursor else {
            return false;
        };
        let plane = &cursor.plane;
        let mut fit = CursorFit {
            sizes: &mut cursor.sizes,
            swapchain: &mut cursor.swapchain,
            targets: &mut cursor.targets,
            retired: &mut cursor.retired,
            checked: &mut cursor.checked,
        };
        match fit_cursor_state(
            &mut fit,
            (area, turn, lit),
            Swapchain::size,
            |size| match cursor_buffers(device, gpu, size) {
                Ok(made) => Some(made),
                Err(error) => {
                    warn!("no {size:?} buffers for the cursor: {error:#}");
                    None
                }
            },
            |candidate| takes_cursor(device, crtc, plane, candidate),
        ) {
            FitResult::Kept => true,
            FitResult::Replaced => {
                cursor.images = vec![Vec::new(); cursor.swapchain.len()];
                cursor.fence = None;
                // What the plane shows is of the buffers before.
                self.committed_cursor = CursorShown::Unknown;
                true
            }
            FitResult::Unavailable => false,
        }
    }

    /// Puts the cursor `painted` shows on its plane where it can go there:
    /// fitting the plane's buffers, and not while pictures taken of the
    /// display want it in them. The plane is not turned with the display, so
    /// on a turned one the image is drawn turned into it. Whether it did, for
    /// the rest to be drawn without it.
    pub fn place_cursor(&mut self, device: &Device, gpu: &mut Gpu, painted: &Painted) -> bool {
        self.wanted_cursor = CursorShown::Off;
        let shown = &painted.elements[painted.cursor.clone()];
        if !cursor_plane_allowed(shown.is_empty(), self.captured) {
            return false;
        }
        let Some(mode) = self.wanted.mode else {
            return false;
        };
        let Some(area) = shown
            .iter()
            .map(|element| element.geometry)
            .reduce(Rectangle::merge)
        else {
            return false;
        };
        if !self.fit_cursor(device, gpu, area.size) {
            return false;
        }
        let turn = self.output.current_transform();
        let Some(cursor) = &mut self.cursor else {
            return false;
        };
        if !cursor_cache_matches(cursor.turn, turn, cursor.target, self.target) {
            cursor.images.iter_mut().for_each(Vec::clear);
            cursor.turn = turn;
            cursor.target = self.target;
        }
        let (width, height) = cursor.swapchain.size();
        let side = turn.transform_size(Size::<i32, Physical>::from((
            width.cast_signed(),
            height.cast_signed(),
        )));
        if area.size.w > side.w || area.size.h > side.h {
            return false;
        }
        let (box_loc, at) = clamped_cursor_box(area.loc, side, turn, mode.size())
            .unwrap_or_else(|| unclamped_cursor_box(area.loc, side, turn, mode.size()));
        let (origin, image) = cursor_image(shown, box_loc);
        let slot = if let Some(slot) = cursor
            .images
            .iter()
            .position(|held| unchanged(held, &image))
        {
            slot
        } else {
            let Some((slot, _)) = cursor.swapchain.acquire() else {
                return false;
            };
            let Some(target) = cursor.targets.get(slot) else {
                return false;
            };
            // Drawn from the elements as painted, which keep the
            // buffers they show until the GPU is done with them.
            let drawn = scene::draw_into(
                &mut gpu.renderer,
                target,
                shown
                    .iter()
                    .map(|element| element.clone().moved(origin))
                    .collect(),
                side,
                turn,
                [0.0; 4],
            );
            match drawn {
                Ok(ended) => cursor.fence = Some(ended),
                Err(error) => {
                    if !error.is_device_lost() {
                        warn!("the cursor could not be drawn: {error}");
                    }
                    return false;
                }
            }
            cursor.images[slot] = image;
            slot
        };
        if !cursor_in_bounds(at, (width, height), mode.size()) {
            let accepted = self.committed.is_some()
                && takes_cursor_at(
                    device,
                    self.crtc.handle,
                    &cursor.plane,
                    cursor.swapchain.slot(slot).framebuffer(),
                    (width, height),
                    at,
                ) == Some(true);
            if !accepted {
                cursor.fence = None;
                return false;
            }
        }
        self.wanted_cursor = CursorShown::At(slot, at);
        true
    }

    /// Computes cursor plane placement for a frame drawn ahead without mutating
    /// live cursor state, swapchain, or fences while the current flip is in flight.
    /// Returns `None` when a shape/size/bounds change requires waiting for commit.
    pub(crate) fn plan_ahead_cursor(&self, painted: &Painted) -> Option<CursorShown> {
        let shown = &painted.elements[painted.cursor.clone()];
        if !cursor_plane_allowed(shown.is_empty(), self.captured) {
            return Some(CursorShown::Off);
        }
        let CursorShown::At(slot, _) = self.committed_cursor else {
            return None;
        };
        let (cursor, mode) = (self.cursor.as_ref()?, self.wanted.mode?);
        let area = shown
            .iter()
            .map(|element| element.geometry)
            .reduce(Rectangle::merge)?;
        let turn = self.output.current_transform();
        if !cursor_cache_matches(cursor.turn, turn, cursor.target, self.target) {
            return None;
        }
        let (width, height) = cursor.swapchain.size();
        let side = turn.transform_size(Size::<i32, Physical>::from((
            width.cast_signed(),
            height.cast_signed(),
        )));
        if area.size.w > side.w || area.size.h > side.h {
            return None;
        }
        let (box_loc, at) = clamped_cursor_box(area.loc, side, turn, mode.size())?;
        let (_, image) = cursor_image(shown, box_loc);
        if !unchanged(&cursor.images[slot], &image) {
            return None;
        }
        cursor_in_bounds(at, (width, height), mode.size()).then_some(CursorShown::At(slot, at))
    }

    pub(super) fn build_cursor(
        &self,
        request: &mut Request,
        all: bool,
    ) -> Result<Option<OwnedFd>, KmsError> {
        let Some(cursor) = &self.cursor else {
            return Ok(None);
        };
        if !all && self.committed_cursor == self.wanted_cursor {
            return Ok(None);
        }
        let (plane, props) = (cursor.plane.handle, &cursor.plane.props);
        let CursorShown::At(slot, at) = self.wanted_cursor else {
            request.set(plane, props, "FB_ID", 0)?;
            request.set(plane, props, "CRTC_ID", 0)?;
            return Ok(None);
        };
        let (width, height) = cursor.swapchain.size();
        request.set(
            plane,
            props,
            "FB_ID",
            raw(cursor.swapchain.slot(slot).framebuffer()),
        )?;
        request.set(plane, props, "CRTC_ID", raw(self.crtc.handle))?;
        request.set(plane, props, "SRC_X", 0)?;
        request.set(plane, props, "SRC_Y", 0)?;
        request.set(plane, props, "SRC_W", u64::from(width) << 16)?;
        request.set(plane, props, "SRC_H", u64::from(height) << 16)?;
        // Signed, a cursor half off the display's top left.
        request.set(plane, props, "CRTC_X", i64::from(at.x).cast_unsigned())?;
        request.set(plane, props, "CRTC_Y", i64::from(at.y).cast_unsigned())?;
        request.set(plane, props, "CRTC_W", u64::from(width))?;
        request.set(plane, props, "CRTC_H", u64::from(height))?;
        if all {
            reset_plane_rotation(request, &cursor.plane)?;
        }
        if (all || !matches!(self.committed_cursor, CursorShown::At(..)))
            && let Some(cursor_zpos) = Zpos::of(&cursor.plane).filter(|zpos| zpos.mutable)
            && let Some((low, high)) = cursor_zpos.range
        {
            let top = self
                .overlays
                .iter()
                .filter_map(Overlay::effective_zpos)
                .chain(Zpos::of(&self.plane).map(Zpos::base))
                .max()
                .unwrap_or(0);
            let target = top.saturating_add(1).clamp(low, high);
            request.set(plane, props, "zpos", target)?;
        }
        let fence = cursor
            .fence
            .as_ref()
            .and_then(vulkan::Ended::sync_file)
            .filter(|_| props.get("IN_FENCE_FD").is_some())
            .and_then(|fence| fence.try_clone_to_owned().ok());
        if let Some(fence) = &fence {
            let fd = fence.as_raw_fd().cast_unsigned();
            request.set(plane, props, "IN_FENCE_FD", u64::from(fd))?;
        }
        Ok(fence)
    }
}

pub(super) struct CursorFit<'a, S, T> {
    pub sizes: &'a mut Vec<(u32, u32)>,
    pub swapchain: &'a mut S,
    pub targets: &'a mut T,
    pub retired: &'a mut Vec<(S, T)>,
    pub checked: &'a mut bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FitResult {
    Kept,
    Replaced,
    Unavailable,
}

pub(super) fn fit_cursor_state<S, T>(
    fit: &mut CursorFit<'_, S, T>,
    (area, turn, lit): (Size<i32, Physical>, Transform, bool),
    size_of: impl Fn(&S) -> (u32, u32),
    mut allocate: impl FnMut((u32, u32)) -> Option<(S, T)>,
    mut accepts: impl FnMut(&S) -> Option<bool>,
) -> FitResult {
    loop {
        let Some(size) = cursor_size_for(fit.sizes, area, turn) else {
            return FitResult::Unavailable;
        };
        if size == size_of(fit.swapchain) && *fit.checked {
            return FitResult::Kept;
        }
        let last = fit.sizes.last() == Some(&size);
        if !last && !lit {
            return FitResult::Unavailable;
        }
        if size == size_of(fit.swapchain) {
            let taken = last
                || match accepts(fit.swapchain) {
                    Some(taken) => taken,
                    None => return FitResult::Unavailable,
                };
            *fit.checked = taken;
            if taken {
                return FitResult::Kept;
            }
            fit.sizes.retain(|&kept| kept != size);
            continue;
        }
        let Some((candidate, candidate_targets)) = allocate(size) else {
            fit.sizes.retain(|&kept| kept != size);
            continue;
        };
        // The card's own size is taken as it says.
        let taken = last
            || match accepts(&candidate) {
                Some(taken) => taken,
                None => return FitResult::Unavailable,
            };
        if !taken {
            fit.sizes.retain(|&kept| kept != size);
            continue;
        }
        let previous = std::mem::replace(fit.swapchain, candidate);
        let previous_targets = std::mem::replace(fit.targets, candidate_targets);
        fit.retired.push((previous, previous_targets));
        *fit.checked = true;
        return FitResult::Replaced;
    }
}

pub(super) fn cursor_sizes(cap: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = std::iter::successors(Some(64), |side| Some(side * 2))
        .take_while(|&side| side < cap.0.min(cap.1))
        .map(|side| (side, side))
        .collect();
    sizes.push(cap);
    sizes
}

pub(super) fn cursor_size_for(
    sizes: &[(u32, u32)],
    area: Size<i32, Physical>,
    turn: Transform,
) -> Option<(u32, u32)> {
    sizes.iter().copied().find(|&(width, height)| {
        let side = turn.transform_size(Size::<i32, Physical>::from((
            width.cast_signed(),
            height.cast_signed(),
        )));
        area.w <= side.w && area.h <= side.h
    })
}

fn cursor_buffers(
    device: &Device,
    gpu: &mut Gpu,
    size: (u32, u32),
) -> anyhow::Result<(Swapchain, Vec<Texture>)> {
    let swapchain = Swapchain::new(device, size, AR24, Some(&[MOD_LINEAR]))?;
    let targets = import_all(gpu, &swapchain)?.into_iter().flatten().collect();
    Ok((swapchain, targets))
}

fn takes_cursor(
    device: &Device,
    crtc: crtc::Handle,
    plane: &Plane,
    swapchain: &Swapchain,
) -> Option<bool> {
    takes_cursor_at(
        device,
        crtc,
        plane,
        swapchain.slot(0).framebuffer(),
        swapchain.size(),
        Point::default(),
    )
}

fn takes_cursor_at(
    device: &Device,
    crtc: crtc::Handle,
    plane: &Plane,
    fb: framebuffer::Handle,
    (width, height): (u32, u32),
    at: Point<i32, Physical>,
) -> Option<bool> {
    let (handle, props) = (plane.handle, &plane.props);
    let mut request = Request::new();
    let built = (|| {
        request.set(handle, props, "FB_ID", raw(fb))?;
        request.set(handle, props, "CRTC_ID", raw(crtc))?;
        request.set(handle, props, "SRC_X", 0)?;
        request.set(handle, props, "SRC_Y", 0)?;
        request.set(handle, props, "SRC_W", u64::from(width) << 16)?;
        request.set(handle, props, "SRC_H", u64::from(height) << 16)?;
        request.set(handle, props, "CRTC_X", i64::from(at.x).cast_unsigned())?;
        request.set(handle, props, "CRTC_Y", i64::from(at.y).cast_unsigned())?;
        request.set(handle, props, "CRTC_W", u64::from(width))?;
        request.set(handle, props, "CRTC_H", u64::from(height))
    })();
    built.ok()?;
    match device.check(&request, Commit::default()) {
        Ok(()) => Some(true),
        Err(error) if matches!(error.os_error(), Some(libc::EINVAL | libc::ERANGE)) => Some(false),
        Err(_) => None,
    }
}

pub(super) fn unheld_cursor_moved(
    unheld: bool,
    cursor_changed: bool,
    cursor_shown: bool,
    at: Instant,
) -> Option<Instant> {
    (unheld && cursor_changed && cursor_shown).then_some(at)
}

/// Window after pointer motion during which frame commits stay held back
/// for late cursor-plane updates.
const POINTER_HOLD_WINDOW: Duration = Duration::from_millis(250);

pub(super) fn cursor_hold_active(last_pointer_move: Option<Instant>, now: Instant) -> bool {
    last_pointer_move.is_some_and(|at| now.saturating_duration_since(at) <= POINTER_HOLD_WINDOW)
}

pub(super) fn cursor_in_bounds(
    at: Point<i32, Physical>,
    cursor_size: (u32, u32),
    mode_size: (u16, u16),
) -> bool {
    at.x >= 0
        && at.y >= 0
        && i64::from(at.x) + i64::from(cursor_size.0) <= i64::from(mode_size.0)
        && i64::from(at.y) + i64::from(cursor_size.1) <= i64::from(mode_size.1)
}

pub(super) fn cursor_moved_in_bounds(
    committed: CursorShown,
    wanted: CursorShown,
    cursor_size: (u32, u32),
    mode_size: (u16, u16),
) -> bool {
    let (CursorShown::At(prev_slot, prev), CursorShown::At(next_slot, next)) = (committed, wanted)
    else {
        return false;
    };
    prev_slot == next_slot
        && cursor_in_bounds(prev, cursor_size, mode_size)
        && cursor_in_bounds(next, cursor_size, mode_size)
}

pub(super) fn cursor_plane_allowed(empty: bool, captured: Option<bool>) -> bool {
    !empty && captured != Some(true)
}

pub(super) fn cursor_cache_matches(
    cached_turn: Transform,
    turn: Transform,
    cached_target: Target,
    target: Target,
) -> bool {
    cached_turn == turn && cached_target == target
}

fn unclamped_cursor_box(
    area_loc: Point<i32, Physical>,
    side: Size<i32, Physical>,
    turn: Transform,
    mode_size: (u16, u16),
) -> (Point<i32, Physical>, Point<i32, Physical>) {
    let display = Size::from((i32::from(mode_size.0), i32::from(mode_size.1)));
    (area_loc, on_panel(area_loc, side, turn, display))
}

pub(super) fn clamped_cursor_box(
    area_loc: Point<i32, Physical>,
    side: Size<i32, Physical>,
    turn: Transform,
    mode_size: (u16, u16),
) -> Option<(Point<i32, Physical>, Point<i32, Physical>)> {
    let display = Size::from((i32::from(mode_size.0), i32::from(mode_size.1)));
    let output_size = turn.transform_size(display);
    if side.w > output_size.w || side.h > output_size.h {
        return None;
    }
    let box_loc = Point::from((
        area_loc.x.clamp(0, output_size.w - side.w),
        area_loc.y.clamp(0, output_size.h - side.h),
    ));
    Some((box_loc, on_panel(box_loc, side, turn, display)))
}

fn cursor_image(
    shown: &[OutputElement],
    box_loc: Point<i32, Physical>,
) -> (Point<i32, Physical>, Vec<OutputElement>) {
    let origin = Point::default() - box_loc;
    let image = shown
        .iter()
        .map(|element| element.bare().moved(origin))
        .collect();
    (origin, image)
}

#[cfg(test)]
mod tests;
