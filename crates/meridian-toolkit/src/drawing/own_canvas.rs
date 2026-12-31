use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs::File,
    num::NonZeroU32,
    os::fd::OwnedFd,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    time::Instant,
};

use drm_fourcc::DrmFourcc;
use meridian_canvas::{Edit, Group, NodeData, NodeId, Point as At, Rect, Rim, Shadow};
use meridian_renderer::{
    canvas::{self, Painting, Spot, model::Model},
    geometry::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
    gpu,
    rounded::{Radii, RoundedRect},
    scene::{self, History, Id, Tracker},
    target::Target,
};
use meridian_style::{WindowRim, WindowShadow};
use meridian_vulkan::{Ended, Region, Renderer, Texture};
use wayland_client::{
    Proxy,
    protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
    linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    viewporter::client::wp_viewport::WpViewport,
};

use super::{
    CLEAR, DrawError, FIRST_FRAME_ICON_HOLD, Frame, OwnDrawing, buffers::SHRINK_OVERSIZED_AFTER,
    effects::FrostState, presented,
};
use crate::{
    image::Pixels,
    outputs,
    surface::{Seen, Shared as Told},
    syncobj,
};

pub(super) struct CanvasBuffer {
    pub(super) buffer: WlBuffer,
    pub(super) memory: Memory,
    pub(super) size: (i32, i32),
    pub(super) busy: Arc<AtomicBool>,
    pub(super) release: Option<syncobj::Release>,
    pub(super) slot: usize,
    pub(super) drawn: bool,
    pub(super) count: u64,
}

pub(super) enum Memory {
    Shm(File),
    Shared(Texture),
}

pub(crate) struct OwnCanvas {
    pub(super) drawing: Rc<OwnDrawing>,
    pub(super) surface: WlSurface,
    pub(super) fractional: Option<WpFractionalScaleV1>,
    pub(super) viewport: Option<WpViewport>,
    pub(super) viewport_dest: Cell<Option<(i32, i32)>>,
    pub(super) viewport_source: Cell<Option<(i32, i32)>>,
    pub(super) buffer_scale: Cell<i32>,
    pub(super) told: Told,
    pub(super) shown: bool,
    pub(super) model: RefCell<Model>,
    pub(super) tracker: RefCell<Tracker<Texture>>,
    pub(super) target: RefCell<Option<Texture>>,
    pub(super) drawn: Cell<Option<(Size<i32, Physical>, u32)>>,
    pub(super) resizing: Cell<bool>,
    pub(super) oversized_since: Cell<Option<Instant>>,
    pub(super) history: RefCell<History>,
    pub(super) buffers: RefCell<Vec<CanvasBuffer>>,
    pub(super) framed: Arc<Seen>,
    /// It changed since it was last drawn.
    pub(super) due: Cell<bool>,
    pub(super) presented: Arc<Mutex<presented::Shown>>,
    pub(super) aiming: Cell<Option<(Instant, Instant)>>,
    pub(super) attached: Cell<bool>,
    pub(super) frame: Cell<Option<Frame>>,
    pub(super) framing: RefCell<Framing>,
    pub(super) rim_id: Id,
    pub(super) effect: RefCell<Option<ExtBackgroundEffectSurfaceV1>>,
    pub(super) blurred: RefCell<Vec<Bounds>>,
    pub(super) synced: RefCell<Option<WpLinuxDrmSyncobjSurfaceV1>>,
    pub(super) bases: RefCell<HashMap<Id, Id>>,
    pub(super) frosted: RefCell<FrostState>,
    pub(super) pending_waits: RefCell<Vec<OwnedFd>>,
    pub(super) first_frame_hold: Cell<Option<Instant>>,
    pub(super) hold_timer: RefCell<Option<meridian_loop::Source>>,
}

pub(super) type Bounds = (i32, i32, i32, i32);

#[derive(Default)]
pub(super) struct Framing {
    pub(super) model: Model,
    pub(super) made_for: Option<(Frame, (u32, u32), u32)>,
}

struct SubmittedFrame {
    at: usize,
    ended: Ended,
    damage: Vec<Rectangle<i32, Physical>>,
}

impl OwnCanvas {
    pub(crate) fn apply(&self, bytes: &[u8], now: Instant) {
        let pace = self.drawing.look.borrow().pace;
        let (_, refused) = self.model.borrow_mut().apply(bytes, now, pace);
        if let Some(refused) = refused {
            tracing::error!("an edit of the toolkit's own was refused: {refused}");
        }
        self.due.set(true);
    }

    pub(crate) fn set_frame(&self, frame: Option<Frame>) {
        if self.frame.replace(frame) != frame {
            self.due.set(true);
        }
    }

    pub(crate) fn set_resizing(&self, resizing: bool) {
        self.resizing.set(resizing);
    }

    pub(crate) fn corner_scale(&self) -> f32 {
        self.drawing.look.borrow().corner_scale
    }

    pub(crate) fn dark(&self) -> bool {
        self.drawing.look.borrow().dark
    }

    fn oversized_shrink_at(&self) -> Option<Instant> {
        (!self.resizing.get())
            .then(|| self.oversized_since.get())
            .flatten()
            .map(|since| since + SHRINK_OVERSIZED_AFTER)
    }

    pub(super) fn shrink_redraw_at(&self) -> Option<Instant> {
        let told = self.told();
        let ready = self.attached.get()
            && !told.suspended()
            && self.framed()
            && !self.framed.awaited()
            && !told.awaits_commit();
        drop(told);
        ready.then(|| self.oversized_shrink_at()).flatten()
    }

    pub(super) fn idle_oversized_drop_at(&self) -> Option<Instant> {
        let (size, _) = self.drawn.get()?;
        let phys = (size.w, size.h);
        let has_free_oversized = self
            .buffers
            .borrow()
            .iter()
            .any(|b| b.size != phys && b.free());
        has_free_oversized
            .then(|| self.oversized_shrink_at())
            .flatten()
    }

    pub(super) fn has_stale_oversized_buffer(&self) -> bool {
        let Some((size, _)) = self.drawn.get() else {
            return false;
        };
        let phys = (size.w, size.h);
        let buffers = self.buffers.borrow();
        buffers.iter().any(|b| b.size == phys) && buffers.iter().any(|b| b.size != phys)
    }

    pub(super) fn drop_idle_oversized_buffers(&self, now: Instant) {
        let Some((size, _)) = self.drawn.get() else {
            return;
        };
        if self.resizing.get() {
            return;
        }
        let phys = (size.w, size.h);
        let mut buffers = self.buffers.borrow_mut();
        let has_exact = buffers.iter().any(|b| b.size == phys);
        let expired = self
            .oversized_since
            .get()
            .is_some_and(|since| now.saturating_duration_since(since) >= SHRINK_OVERSIZED_AFTER);
        if has_exact || expired {
            buffers.retain(|b| b.size == phys || !b.free());
            if buffers.iter().all(|b| b.size == phys) {
                self.oversized_since.set(None);
            }
        }
    }

    fn needs_oversized_shrink(&self, now: Instant) -> bool {
        if self.resizing.get() {
            return false;
        }
        let expired = self
            .oversized_since
            .get()
            .is_some_and(|since| now.saturating_duration_since(since) >= SHRINK_OVERSIZED_AFTER);
        if !expired {
            return false;
        }
        self.drop_idle_oversized_buffers(now);
        let Some((size, _)) = self.drawn.get() else {
            return false;
        };
        let phys = (size.w, size.h);
        self.buffers.borrow().iter().any(|b| b.size != phys)
    }

    /// Whether the compositor showed what was last committed, so that a
    /// new draw is not one it would have to drop.
    pub(crate) fn framed(&self) -> bool {
        self.framed.shown()
    }

    pub(crate) fn take_frame(&self) -> bool {
        self.framed.take_shown()
    }

    pub(crate) fn blurs_behind_window(&self) -> bool {
        self.drawing.blurs_behind_window()
    }

    pub(crate) fn await_frame(&self) {
        self.framed.await_shown();
    }

    pub(crate) fn draw(&self, now: Instant) {
        self.draw_with_shrink(now, false);
    }

    fn draw_with_shrink(&self, now: Instant, force_shrink: bool) {
        let (first, aimed) = self
            .presented
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .aimed(now);
        let settled = self.settle(aimed);
        if !self.shown {
            return;
        }
        self.due.set(false);
        self.aiming.set(Some((first, aimed)));
        if let Err(error) = self.draw_shown(aimed, force_shrink) {
            tracing::warn!("cannot draw a canvas: {error}");
            self.tracker.borrow_mut().reset();
        }
        self.drawing.arm_idle_cleanup(now);
        self.told().settled.extend(settled);
    }

    pub(super) fn redraw(&self, now: Instant) -> bool {
        if self.shown && self.told().suspended() {
            return self.settle_unseen(now);
        }
        if !self.shown || !self.framed() || self.framed.awaited() || self.told().awaits_commit() {
            return false;
        }
        let shrink = self.attached.get() && self.needs_oversized_shrink(now);
        let rescaled = self.attached.get()
            && self.drawn.get().map(|(_, scale)| scale) != Some(self.wanted_scale());
        let animating = self.model.borrow().animating() || self.drawing.corner_animating(now);
        if !(self.due.get() || animating || rescaled || shrink) {
            return false;
        }
        let before = self.told().settled.len();
        self.draw_with_shrink(now, shrink);
        if !self.attached.get() {
            return self.told().settled.len() > before;
        }
        self.told().uncommitted = false;
        self.surface.commit();
        self.told().settled.len() > before
    }

    pub(super) fn first_frame_hold_expired(&self, now: Instant) -> bool {
        !self.attached.get()
            && self
                .first_frame_hold
                .get()
                .is_some_and(|deadline| now >= deadline)
    }

    pub(super) fn defer_for_first_frame_icons(
        &self,
        model: &Model,
        scale: u32,
        now: Instant,
    ) -> bool {
        if self.attached.get() {
            return false;
        }
        if self
            .first_frame_hold
            .get()
            .is_some_and(|deadline| now >= deadline)
        {
            self.hold_timer.replace(None);
            return false;
        }
        let Some(sender) = self.drawing.icon_wake.borrow().clone() else {
            return false;
        };
        let theme = self.drawing.look.borrow().icon_theme.clone();
        let scale = Scale::from(f64::from(scale) / 120.0);
        let mut pending = false;
        for (_, node) in model.tree.nodes() {
            let NodeData::Icon(icon) = &node.data else {
                continue;
            };
            if icon.names.is_empty() || icon.rect.width <= 0.0 || icon.rect.height <= 0.0 {
                continue;
            }
            let drawing = meridian_renderer::icon::scaled_icon_pixels(
                Size::from((f64::from(icon.rect.width), f64::from(icon.rect.height))),
                (1.0, 1.0),
                scale,
            );
            if !self.drawing.icons.want(&theme, &icon.names, drawing) {
                pending = true;
            }
        }
        if !pending {
            self.hold_timer.replace(None);
            return false;
        }
        if self.first_frame_hold.get().is_none() {
            self.first_frame_hold.set(Some(now + FIRST_FRAME_ICON_HOLD));
            let timer = meridian_loop::after(FIRST_FRAME_ICON_HOLD, move || {
                let _ = sender.try_send(());
            });
            self.hold_timer.replace(Some(timer));
        }
        self.due.set(true);
        true
    }

    fn settle_unseen(&self, now: Instant) -> bool {
        self.due.set(true);
        let settled = self.settle(now);
        let any = !settled.is_empty();
        self.told().settled.extend(settled);
        any
    }

    fn settle(&self, now: Instant) -> Vec<u32> {
        let mut settled = Vec::new();
        self.model
            .borrow_mut()
            .settle(now, |cookie| settled.push(cookie));
        settled
    }

    pub(super) fn told(&self) -> std::sync::MutexGuard<'_, crate::surface::Told> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wanted_scale(&self) -> u32 {
        let told = self.told();
        if self.fractional.is_some()
            && let Some(scale) = told.fractional_scale
        {
            return scale.max(1);
        }
        let whole = told.preferred_scale.unwrap_or_else(|| {
            told.entered
                .iter()
                .filter_map(outputs::output_scale)
                .max()
                .unwrap_or(1)
        });
        whole.max(1).unsigned_abs().saturating_mul(120)
    }

    pub(super) fn reset_drawn_size(
        &self,
        buffers: &mut [CanvasBuffer],
        size: Size<i32, Physical>,
        scale: u32,
    ) -> bool {
        if self.drawn.get() == Some((size, scale)) {
            return false;
        }
        let size_changed = self
            .drawn
            .get()
            .is_some_and(|(prev, prev_scale)| prev != size && prev_scale == scale);
        self.target.replace(None);
        self.tracker.borrow_mut().reset();
        self.history.replace(History::default());
        // What they hold was drawn before the history began again.
        for buffer in buffers {
            buffer.count = 0;
            buffer.drawn = false;
        }
        self.drawn.set(Some((size, scale)));
        size_changed
    }

    fn draw_into_target(
        &self,
        renderer: &mut Renderer,
        into: &Texture,
        explicit_sync: bool,
        size: Size<i32, Physical>,
        drawn: &scene::Drawn<'_, Texture>,
    ) -> Result<Ended, DrawError> {
        let mut frame = renderer.frame(into, (size.w.cast_unsigned(), size.h.cast_unsigned()))?;
        if explicit_sync {
            frame.explicit_target_sync();
        }
        for wait in self.pending_waits.borrow_mut().drain(..) {
            frame.wait(wait);
        }
        scene::draw(&mut frame, drawn, size, Transform::Normal, CLEAR)?;
        Ok(frame.finish()?)
    }

    fn update_viewport(
        &self,
        (width, height): (u32, u32),
        phys: (i32, i32),
        buf_size: (i32, i32),
        scale: u32,
    ) -> Result<(), DrawError> {
        if let Some(viewport) = &self.viewport {
            let dest = (
                i32::try_from(width).map_err(|_| DrawError::TooLarge(width, height, scale))?,
                i32::try_from(height).map_err(|_| DrawError::TooLarge(width, height, scale))?,
            );
            if self.viewport_dest.get() != Some(dest) {
                viewport.set_destination(dest.0, dest.1);
                self.viewport_dest.set(Some(dest));
            }
            let source = (buf_size != phys).then_some(phys);
            if self.viewport_source.get() != source {
                match source {
                    Some((w, h)) => viewport.set_source(0.0, 0.0, f64::from(w), f64::from(h)),
                    None => viewport.set_source(-1.0, -1.0, -1.0, -1.0),
                }
                self.viewport_source.set(source);
            }
        } else if self.surface.version() >= 3 {
            let whole = (scale / 120).cast_signed().max(1);
            if self.buffer_scale.get() != whole {
                self.surface.set_buffer_scale(whole);
                self.buffer_scale.set(whole);
            }
        }
        Ok(())
    }

    fn update_oversized_state(
        &self,
        buffers: &[CanvasBuffer],
        phys: (i32, i32),
        resizing: bool,
        force_shrink: bool,
    ) {
        let any_oversized = buffers.iter().any(|b| b.size != phys);
        if !any_oversized || resizing || force_shrink {
            self.oversized_since.set(None);
        } else if self.oversized_since.get().is_none() {
            self.oversized_since.set(Some(Instant::now()));
        }
    }

    fn render_buffer(
        &self,
        renderer: &mut Renderer,
        buffer: &mut CanvasBuffer,
        size: Size<i32, Physical>,
        drawn: &scene::Drawn<'_, Texture>,
    ) -> Result<(Ended, Texture), DrawError> {
        let (into, explicit_sync) = match &buffer.memory {
            Memory::Shared(texture) => (
                texture.clone(),
                self.drawing.explicit.borrow().is_some() && buffer.release.is_some(),
            ),
            Memory::Shm(_) => (self.target(renderer, size)?, false),
        };
        let ended = self.draw_into_target(renderer, &into, explicit_sync, size, drawn)?;
        Ok((ended, into))
    }

    fn plan_and_submit(
        &self,
        renderer: &mut Renderer,
        buffers: &mut Vec<CanvasBuffer>,
        elements: Vec<meridian_renderer::OutputElement>,
        size: Size<i32, Physical>,
        (resizing, resized, force_shrink): (bool, bool, bool),
    ) -> Result<Option<SubmittedFrame>, DrawError> {
        let phys = (size.w, size.h);
        let existing = self.find_free_buffer(buffers, phys, force_shrink);
        let (slot, fresh) = self.target_slot(buffers, existing);
        let catch_up = force_shrink || !self.attached.get();
        let mut tracker = self.tracker.borrow_mut();
        let drawn = if catch_up {
            tracker.slot_frame(elements, size, slot, fresh, CLEAR)
        } else {
            tracker.changed_slot_frame(elements, size, slot, fresh, CLEAR)
        };
        if drawn.is_empty() {
            drop(drawn);
            drop(tracker);
            renderer.flush()?;
            return Ok(None);
        }
        let bucketed = !force_shrink && (resizing || resized);
        let at = match existing {
            Some(at) => at,
            None => match self.allocate_buffer(buffers, renderer, phys, slot, bucketed) {
                Ok(at) => at,
                Err(error) => {
                    drop(drawn);
                    tracker.reset();
                    return Err(error);
                }
            },
        };
        let outcome = self.render_buffer(renderer, &mut buffers[at], size, &drawn);
        drop(drawn);
        let (ended, into) = outcome.inspect_err(|_| tracker.reset())?;
        let damage = tracker.last_damage().map(<[_]>::to_vec).unwrap_or_default();
        drop(tracker);
        if let Memory::Shm(file) = &buffers[at].memory {
            self.copy_behind(renderer, &into, file, buffers[at].count)?;
        }
        renderer.flush()?;
        Ok(Some(SubmittedFrame { at, ended, damage }))
    }

    fn target_slot(&self, buffers: &[CanvasBuffer], existing: Option<usize>) -> (usize, bool) {
        match existing {
            Some(at) => match &buffers[at].memory {
                Memory::Shared(_) => (buffers[at].slot, !buffers[at].drawn),
                Memory::Shm(_) => (0, self.target.borrow().is_none()),
            },
            None => (Self::next_slot(buffers), true),
        }
    }

    fn draw_shown(&self, now: Instant, force_shrink: bool) -> Result<(), DrawError> {
        let scale = self.wanted_scale();
        let model = &mut *self.model.borrow_mut();
        let (width, height) = model.tree.size();
        if model.tree.root().is_none() || width == 0 || height == 0 {
            return Ok(());
        }
        let too_large = || DrawError::TooLarge(width, height, scale);
        // Rounded half away from zero, as a fractional scale has it.
        let pixel = |side: u32| {
            i32::try_from((u64::from(side) * u64::from(scale) + 60) / 120).map_err(|_| too_large())
        };
        let size = Size::<i32, Physical>::from((pixel(width)?, pixel(height)?));
        let phys = (size.w, size.h);
        let drawing = &*self.drawing;
        let renderer = &mut *drawing.renderer.borrow_mut();
        let mut buffers = self.buffers.borrow_mut();
        let resized = self.reset_drawn_size(&mut buffers, size, scale);
        drawing.prepare(renderer);
        if self.defer_for_first_frame_icons(model, scale, Instant::now()) {
            return Ok(());
        }
        let elements = self.elements(model, renderer, size, scale, now);
        let resizing = self.resizing.get();
        let Some(SubmittedFrame { at, ended, damage }) = self.plan_and_submit(
            renderer,
            &mut buffers,
            elements,
            size,
            (resizing, resized, force_shrink),
        )?
        else {
            return Ok(());
        };
        let buffer = &mut buffers[at];
        buffer.drawn = true;
        buffer.count = self.history.borrow().changed(
            damage
                .iter()
                .map(|rect| {
                    Rectangle::<i32, Buffer>::new(
                        Point::from((rect.loc.x, rect.loc.y)),
                        Size::from((rect.size.w, rect.size.h)),
                    )
                })
                .collect(),
        );
        let buf_size = buffer.size;
        self.attach(buffer, phys, &damage, ended.sync_file(), renderer);
        self.update_oversized_state(&buffers, phys, resizing, force_shrink);
        self.update_viewport((width, height), phys, buf_size, scale)
    }

    pub(super) fn elements(
        &self,
        model: &mut Model,
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
        scale: u32,
        now: Instant,
    ) -> Vec<meridian_renderer::OutputElement> {
        let drawing = &*self.drawing;
        let spot = Spot {
            origin: Point::default(),
            scale: Scale::from(f64::from(scale) / 120.0),
            alpha: 1.0,
        };
        let clip_corner_scale = drawing.animated_corner_scale(now);
        let frame = self.frame.get().map(|frame| Frame {
            radius: frame.radius * clip_corner_scale,
            ..frame
        });
        let shape = frame.map(|frame| frame_shape(frame, size, spot.scale));
        let painting = Painting {
            now,
            target: &Target::SDR,
            area: None,
            glyphs: &drawing.glyphs,
            icons: &drawing.icons,
            raster: &drawing.raster,
            shape,
            stretch: Scale::from(1.0),
            stretch_resolution: 1.0,
            display: false,
            defer_glass_corners: true,
        };
        let mut elements = {
            let resources = drawing.resources.borrow();
            canvas::elements(model, &resources, renderer, spot, painting)
        };
        let defer_corners = model.has_pending_corners();
        let window = shape.map_or(Rectangle::from_size(size), |(rect, _)| rect.to_i32_round());
        self.frost(
            &mut elements,
            &model.glass,
            renderer,
            window,
            spot.scale.x,
            defer_corners,
        );
        self.glass(&mut elements, &model.glass, spot.scale, defer_corners);
        canvas::shape_corners(model, renderer, &mut elements);
        if let Some(rim) = frame.and_then(|frame| self.inner_rim(frame, shape, spot.scale)) {
            elements.insert(0, rim);
        }
        if let Some(frame) = frame {
            let painting = Painting {
                shape: None,
                defer_glass_corners: false,
                ..painting
            };
            elements.extend(self.shadow(frame, model.tree.size(), scale, renderer, spot, painting));
        }
        elements
    }

    fn inner_rim(
        &self,
        frame: Frame,
        shape: Option<(Rectangle<f64, Physical>, Radii)>,
        scale: Scale<f64>,
    ) -> Option<meridian_renderer::OutputElement> {
        let (rect, _) = shape?;
        if rect.size.w <= 0.0 || rect.size.h <= 0.0 {
            return None;
        }
        let rim = WindowRim::of(frame.active, frame.dark);
        Some(
            RoundedRect::new(
                self.rim_id,
                rect.to_logical(scale),
                [rim.top; 4],
                Radii::all(f64::from(frame.radius.max(0.0))),
                1.0,
            )
            .shaded_to([rim.bottom; 4])
            .hollowed([1.0; 4])
            .element(scale),
        )
    }

    fn target(
        &self,
        renderer: &mut Renderer,
        size: Size<i32, Physical>,
    ) -> Result<Texture, DrawError> {
        let mut target = self.target.borrow_mut();
        if let Some(target) = &*target {
            return Ok(target.clone());
        }
        let made = gpu::texture_of(renderer, "canvas", DrmFourcc::Argb8888, (size.w, size.h))?;
        Ok(target.insert(made).clone())
    }

    fn render_copy_bytes(
        &self,
        size: Size<i32, Physical>,
        scale: u32,
        now: Instant,
    ) -> Result<Vec<u8>, DrawError> {
        let drawing = &*self.drawing;
        let renderer = &mut *drawing.renderer.borrow_mut();
        let target = gpu::texture_of(renderer, "copy", DrmFourcc::Argb8888, (size.w, size.h))?;
        drawing.prepare(renderer);
        let spot = Spot {
            origin: Point::default(),
            scale: Scale::from(f64::from(scale) / 120.0),
            alpha: 1.0,
        };
        let painting = Painting {
            now,
            target: &Target::SDR,
            area: Some(Rectangle::from_size(size)),
            glyphs: &drawing.glyphs,
            icons: &drawing.icons,
            raster: &drawing.raster,
            shape: None,
            stretch: Scale::from(1.0),
            stretch_resolution: 1.0,
            display: false,
            defer_glass_corners: false,
        };
        let elements = {
            let resources = drawing.resources.borrow();
            canvas::elements(
                &mut self.model.borrow_mut(),
                &resources,
                renderer,
                spot,
                painting,
            )
        };
        scene::draw_into(renderer, &target, elements, size, Transform::Normal, CLEAR)?;
        let readback = renderer.read(
            &target,
            Region {
                x: 0,
                y: 0,
                width: size.w.cast_unsigned(),
                height: size.h.cast_unsigned(),
            },
        )?;
        let bytes = readback.stored()?.to_vec();
        renderer.flush()?;
        Ok(bytes)
    }

    pub(crate) fn pixels(
        &self,
        scale: u32,
        (width, height): (u32, u32),
    ) -> Result<Pixels, DrawError> {
        let too_large = || DrawError::TooLarge(width, height, scale);
        let pixel = |side: u32| {
            u32::try_from((u64::from(side) * u64::from(scale)).div_ceil(120).max(1))
                .ok()
                .and_then(|side| i32::try_from(side).ok())
                .ok_or_else(too_large)
        };
        let size = Size::<i32, Physical>::from((pixel(width)?, pixel(height)?));
        let now = Instant::now();
        let settled = self.settle(now);
        self.told().settled.extend(settled);
        let bytes = self.render_copy_bytes(size, scale, now)?;
        self.drawing.arm_idle_cleanup(now);
        Ok(Pixels {
            width: size.w.cast_unsigned(),
            height: size.h.cast_unsigned(),
            stride: size.w.cast_unsigned() * 4,
            bytes,
        })
    }
}

fn frame_shape(
    frame: Frame,
    size: Size<i32, Physical>,
    scale: Scale<f64>,
) -> (Rectangle<f64, Physical>, Radii) {
    // The window's edges sit on whole pixels, as its content does.
    let room = (f64::from(frame.room) * scale.x).round();
    let rect = Rectangle::new(
        Point::from((room, room)),
        Size::from((
            f64::from(size.w) - 2.0 * room,
            f64::from(size.h) - 2.0 * room,
        )),
    );
    (rect, Radii::all(f64::from(frame.radius) * scale.x))
}

fn framed_geometry(
    frame: Frame,
    (width, height): (u32, u32),
    scale: u32,
) -> (Rect, Rect, f32, f32) {
    let scale_f = f64::from(scale.max(1)) / 120.0;
    let px = (1.0 / scale_f) as f32;
    let room_px = (f64::from(frame.room) * scale_f).round();
    let phys = |side: u32| ((u64::from(side) * u64::from(scale.max(1)) + 60) / 120) as f64;
    let rect = Rect {
        x: (room_px / scale_f) as f32,
        y: (room_px / scale_f) as f32,
        width: ((phys(width) - 2.0 * room_px) / scale_f).max(0.0) as f32,
        height: ((phys(height) - 2.0 * room_px) / scale_f).max(0.0) as f32,
    };
    let tucked = px.min(rect.width * 0.25).min(rect.height * 0.25);
    let inner_rect = Rect {
        x: rect.x + tucked,
        y: rect.y + tucked,
        width: (rect.width - 2.0 * tucked).max(0.0),
        height: (rect.height - 2.0 * tucked).max(0.0),
    };
    (rect, inner_rect, (frame.radius - tucked).max(0.0), tucked)
}

fn framed_shadow_node(
    rect: Rect,
    radius: f32,
    tucked: f32,
    layer: meridian_style::ShadowLayer,
) -> NodeData {
    // A blur radius is twice the deviation, as CSS's.
    NodeData::Shadow(Shadow {
        rect,
        radii: [radius; 4],
        offset: At::default(),
        blur: 2.0 * layer.deviation,
        spread: layer.spread + tucked,
        color: [0.0, 0.0, 0.0, layer.alpha],
        inset: false,
    })
}

pub(super) fn framed(frame: Frame, (width, height): (u32, u32), scale: u32) -> Vec<Edit> {
    let id = |id: u32| NodeId(NonZeroU32::new(id).expect("a frame's ids start at 1"));
    let (rect, inner_rect, inner_radius, tucked) = framed_geometry(frame, (width, height), scale);
    let shadow = WindowShadow::of(frame.active, frame.dark);
    let [near, far] = shadow
        .layers
        .map(|layer| framed_shadow_node(inner_rect, inner_radius, tucked, layer));
    let outline = NodeData::Rim(Rim {
        rect,
        radii: [frame.radius; 4],
        color: [0.0, 0.0, 0.0, shadow.outline],
        bottom: None,
        outer: true,
    });
    vec![
        Edit::Size { width, height },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: far,
        },
        Edit::Node {
            id: id(3),
            node: near,
        },
        Edit::Node {
            id: id(4),
            node: outline,
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3), id(4)],
        },
        Edit::Root(Some(id(1))),
    ]
}

impl Drop for OwnCanvas {
    fn drop(&mut self) {
        self.buffers.get_mut().clear();
        self.target.get_mut().take();
        self.frosted.get_mut().clear();
        self.drawing.arm_idle_cleanup(Instant::now());
        if let Some(effect) = self.effect.get_mut().take() {
            effect.destroy();
        }
        if let Some(synced) = self.synced.get_mut().take() {
            synced.destroy();
        }
        if let Some(fractional) = self.fractional.take() {
            fractional.destroy();
        }
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
    }
}
