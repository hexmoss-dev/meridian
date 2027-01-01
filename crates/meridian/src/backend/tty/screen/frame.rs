use std::time::Instant;

use meridian_kms::{Device, KmsError, Swapchain};
use meridian_vulkan::{self as vulkan, Texture};
use tracing::warn;

use super::{
    super::{
        super::{
            flip_log::Flip,
            gpu::{CursorPart, Gpu, want_signalled_by},
        },
        overlay::Overlay,
        picture,
    },
    Ahead, CursorShown, Drawing, Primary, Queued, Screen,
    commit::CommitTiming,
    swapchain::copied,
};
use crate::{
    geometry::{Physical, Rectangle, Size, Transform},
    outputs::Output,
    render::OutputElement,
    scene::{self, Drawn},
    window::WindowId,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::backend::tty) struct LockPresentation {
    queued: Option<u64>,
    ahead: Option<u64>,
    shown: Option<u64>,
}

impl LockPresentation {
    pub(in crate::backend::tty) fn queue(&mut self, lock_id: Option<u64>) {
        self.queued = lock_id;
    }

    pub(in crate::backend::tty) fn queue_ahead(&mut self, lock_id: Option<u64>) {
        self.ahead = lock_id;
    }

    pub(in crate::backend::tty) fn commit_ahead(&mut self) {
        self.queued = self.ahead.take();
    }

    pub(in crate::backend::tty) fn forget_ahead(&mut self) {
        self.ahead = None;
    }

    pub(in crate::backend::tty) fn forget_queued(&mut self) {
        self.queued = None;
        self.ahead = None;
    }

    pub(in crate::backend::tty) fn shown(&mut self) {
        if let Some(lock_id) = self.queued.take() {
            self.shown = Some(lock_id);
        }
    }

    pub(in crate::backend::tty) fn clear_shown(&mut self) {
        self.shown = None;
    }

    pub(in crate::backend::tty) fn presented(&self, lock_id: u64, dark: bool) -> bool {
        dark || self.shown == Some(lock_id)
    }

    pub(in crate::backend::tty) fn needs_commit(&self, lock_id: u64) -> bool {
        self.shown != Some(lock_id) && self.queued != Some(lock_id) && self.ahead != Some(lock_id)
    }
}

impl Screen {
    /// Keeps the frame just queued for pictures of the output; where
    /// overlays show on planes of their own it is not all the display
    /// shows, so only what changed is counted.
    fn keep_frame(
        &mut self,
        target: &Texture,
        drawing: Drawing,
        from_client: bool,
        transform: Transform,
    ) {
        // Shown again in place of a client's buffer, the frame changed all
        // of the display.
        let changed = self
            .damage
            .last_damage()
            .filter(|_| !from_client)
            .map(<[_]>::to_vec);
        self.keep_frame_with_damage(target, drawing, transform, changed.as_deref());
    }

    fn keep_frame_with_damage(
        &mut self,
        target: &Texture,
        drawing: Drawing,
        transform: Transform,
        changed: Option<&[Rectangle<i32, Physical>]>,
    ) {
        if self.overlays.iter().any(|overlay| overlay.wanted.is_some()) {
            self.frames.shown(changed);
        } else {
            self.frames
                .drawn(target, drawing.at, changed, drawing.cursor, transform);
        }
    }

    fn finish_queue_commit(
        &mut self,
        primary: &Primary,
        changes: CompositedChanges,
        target: &Texture,
        drawing: Drawing,
        view: Option<scene::View>,
        clear: [f32; 4],
    ) -> bool {
        let Some(swapchain) = &mut self.swapchain else {
            return false;
        };
        match primary {
            Primary::Slot(slot) if changes.changed => swapchain.queue(*slot),
            // Flipped to as it is, it holds the frame the tracker
            // last counted for it.
            Primary::Slot(slot) => swapchain.queue_kept(*slot),
            Primary::Kept | Primary::Client(_) => {}
        }
        if changes.changed || changes.from_client {
            let transform = self.output.current_transform();
            self.keep_frame(target, drawing, changes.from_client, transform);
            self.frames.set_view(view);
        }
        self.needs_redraw = false;
        self.last_clear = Some(clear);
        self.torn = false;
        self.proven = true;
        true
    }

    fn handle_queue_error(&mut self, slot: usize, changed: bool, error: &KmsError) {
        let Some(swapchain) = &mut self.swapchain else {
            return;
        };
        if changed {
            swapchain.drawn(slot);
        }
        if !std::mem::replace(&mut self.failing, true) {
            warn!("{} did not take its frame: {error}", self.output.name());
        }
        // Tried alone, the overlays may still not go with the rest.
        for overlay in &self.overlays {
            if let Some(on) = &overlay.wanted {
                self.promotions.refused(on.id);
            }
        }
        // Taken in and drawn, a format the card calls invalid is the
        // card's to refuse, unless a cursor or overlay plane may have caused it.
        let primary_only = !matches!(self.wanted_cursor, CursorShown::At(..))
            && self.overlays.iter().all(|overlay| overlay.wanted.is_none());
        if !self.proven && primary_only && error.os_error() == Some(libc::EINVAL) {
            self.refused.push(swapchain.format());
            self.swapchain = None;
        }
    }

    /// Draws what changed into a free buffer and queues it, with what
    /// changed of the signal and of the cursor on its plane; whether a flip
    /// was queued.
    #[expect(
        clippy::too_many_arguments,
        reason = "frame queue inputs carry display, scene, clear color, and viewport"
    )]
    pub fn queue(
        &mut self,
        gpu: &mut Gpu,
        device: &Device,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        logging: bool,
        drawing: Drawing,
        view: Option<scene::View>,
        not_before: Option<Instant>,
    ) -> bool {
        let signal_changed = self.committed.as_ref() != Some(&self.wanted);
        let cursor_moves = self.moves_cursor(drawing.at);
        let overlays_changed = self.overlays.iter().any(Overlay::changed);
        // A client's buffer shown as it is gives way to the swapchain's.
        let from_client = self.direct_shown.is_some();
        let Some((slot, age)) = self.swapchain.as_ref().and_then(Swapchain::acquire) else {
            return false;
        };
        let Some(target) = self.targets.get(slot).cloned().flatten() else {
            return false;
        };
        let transform = self.output.current_transform();
        let (width, height) = target.size();
        let size =
            transform.transform_size(Size::from((width.cast_signed(), height.cast_signed())));
        self.damage.set_transform(transform);
        let drawn = if from_client || self.modeset() {
            self.damage
                .slot_frame_view(elements, size, slot, age == 0, clear, view)
        } else {
            self.damage
                .changed_slot_frame_view(elements, size, slot, age == 0, clear, view)
        };
        let changed = !drawn.is_empty();
        (self.submitted, self.ticket) = (None, None);
        (self.areas, self.largest) = logging.then(|| picture::logged(&drawn)).unzip();
        let frame_changes = CompositedChanges {
            changed,
            cursor_moves,
            overlays_changed,
            from_client,
            signal_changed,
        };
        if !frame_changes.needs_commit() {
            return false;
        }
        let ended = if changed {
            let Some(ended) = render_drawn(
                gpu,
                &self.output,
                &target,
                &drawn,
                size,
                transform,
                clear,
                view,
            ) else {
                self.damage.reset();
                return false;
            };
            (self.submitted, self.ticket) = (Some(Instant::now()), Some(ended.ticket()));
            Some(ended)
        } else {
            None
        };
        if changed
            && !copied(
                self.swapchain.as_mut(),
                &self.output,
                gpu,
                &target,
                slot,
                &drawn.damage,
            )
        {
            self.damage.reset();
            return false;
        }
        let modeset = self.modeset();
        // The primary plane flips to a frame that changed, or to set the
        // display up or take it back from a client's buffer: then what the
        // buffer holds is the last frame, whole.
        let primary = if changed || modeset || from_client {
            Primary::Slot(slot)
        } else {
            Primary::Kept
        };
        let fence = ended.as_ref().and_then(vulkan::Ended::sync_file);
        let timing = CommitTiming::for_frame(drawing.at, not_before);
        let committed = composited_queue_outcome(frame_changes, || {
            self.commit(device, &primary, fence, modeset, false, timing)
        });
        match committed {
            Ok(queued) => {
                self.finish_queue_commit(&primary, frame_changes, &target, drawing, view, clear)
                    && queued
            }
            Err(error) => {
                self.handle_queue_error(slot, changed, &error);
                false
            }
        }
    }

    /// Updates the covering fullscreen window and resets its rhythm when a
    /// different window takes over.
    pub fn note_game(&mut self, game: Option<(WindowId, u64)>, now: Instant) {
        self.queued_game_commits = match (self.game, game) {
            (Some((prev_id, prev_frames)), Some((id, frames))) if prev_id == id => {
                frames.saturating_sub(prev_frames)
            }
            _ => {
                self.rhythm.forget();
                u64::from(game.is_some())
            }
        };
        self.game = game;
        self.queued_at = now;
    }

    /// Whether a frame may be drawn now for the refresh after the one a
    /// frame is queued for: at a fixed rate, with the signal as committed,
    /// a composited queued frame, no direct-scanout buffer shown, no overlays
    /// in use, and no immediate capture waiting on this render pass. Continuous
    /// output captures still pipeline ahead and receive each frame when it
    /// commits. Covering fullscreen windows draw ahead only when their commit
    /// pace exceeds half the display rate.
    pub fn draws_ahead(&self) -> bool {
        let pace_allows = self.game.is_none() || self.rhythm.exceeds_half_rate(self.period());
        AheadCheck {
            queued: self.queued,
            has_ahead: self.ahead.is_some(),
            ahead_tried: self.ahead_tried,
            dark: self.dark,
            following: self.following(),
            pace_allows,
            signal_matched: self.committed.as_ref() == Some(&self.wanted),
            client_primary_queued: matches!(self.primary_queued, Queued::Client(_)),
            direct_shown: self.direct_shown.is_some(),
            overlays_off: self.overlays.iter().all(Overlay::is_off),
            captures_empty: self.captures.is_empty(),
            hardware_swapchain: self
                .swapchain
                .as_ref()
                .is_some_and(|swapchain| !swapchain.is_in_memory()),
        }
        .allows()
    }

    /// Draws what changed into a free buffer for the refresh after the one
    /// a frame is queued for, to be committed once that one is shown:
    /// whether there was anything to draw.
    #[expect(
        clippy::too_many_arguments,
        reason = "ahead-draw inputs mirror queue inputs with cursor state"
    )]
    pub(crate) fn queue_ahead(
        &mut self,
        gpu: &mut Gpu,
        elements: Vec<OutputElement>,
        clear: [f32; 4],
        logging: bool,
        drawing: Drawing,
        cursor: CursorShown,
        cursor_parts: Vec<CursorPart>,
        view: Option<scene::View>,
    ) -> bool {
        let Some((slot, age)) = self.swapchain.as_ref().and_then(Swapchain::acquire) else {
            return false;
        };
        let Some(target) = self.targets.get(slot).cloned().flatten() else {
            return false;
        };
        let transform = self.output.current_transform();
        let (width, height) = target.size();
        let size =
            transform.transform_size(Size::from((width.cast_signed(), height.cast_signed())));
        self.damage.set_transform(transform);
        let drawn =
            self.damage
                .changed_slot_frame_view(elements, size, slot, age == 0, clear, view);
        if drawn.is_empty() {
            return false;
        }
        (self.areas, self.largest) = logging.then(|| picture::logged(&drawn)).unzip();
        let Some(ended) = render_drawn(
            gpu,
            &self.output,
            &target,
            &drawn,
            size,
            transform,
            clear,
            view,
        ) else {
            self.damage.reset();
            return false;
        };
        let damage = self.damage.last_damage().map(<[_]>::to_vec);
        if let Some(fence) = ended.sync_file()
            && let Some(by) = self.fence_deadline(Some(drawing.at))
        {
            want_signalled_by(fence, by);
        }
        self.submitted = Some(Instant::now());
        self.ticket = Some(ended.ticket());
        if let Some(swapchain) = &mut self.swapchain {
            swapchain.ahead(slot);
        }
        self.ahead = Some(Ahead {
            slot,
            target,
            ended,
            drawing,
            transform,
            cursor,
            cursor_parts,
            damage,
            captured: self.captured,
            view,
            clear,
            flip: Flip::new(Instant::now()),
            game: None,
            feedback: None,
        });
        true
    }

    /// The frame queued was shown: commits the one drawn ahead of it, unless
    /// the display, its signal, or its capture cursor policy changed since.
    /// Whether it did.
    pub fn commit_ahead(&mut self, device: &Device) -> bool {
        let Some(ahead) = self.ahead.take() else {
            return false;
        };
        let Some(swapchain) = &mut self.swapchain else {
            return false;
        };
        if !(AheadCommitCheck {
            queued: self.queued,
            dark: self.dark,
            signal_matched: self.committed.as_ref() == Some(&self.wanted),
            transform_matched: ahead.transform == self.output.current_transform(),
            captured_matched: ahead.captured == self.captured,
        })
        .allows()
        {
            swapchain.forget_ahead();
            self.lock_present.forget_ahead();
            return false;
        }
        let primary = Primary::Slot(ahead.slot);
        let fence = ahead.ended.sync_file();
        let previous_cursor = self.wanted_cursor;
        self.wanted_cursor = ahead.cursor;
        let timing = CommitTiming::for_frame(ahead.drawing.at, None);
        let committed = self.commit(device, &primary, fence, false, false, timing);
        let Some(swapchain) = &mut self.swapchain else {
            return false;
        };
        match committed {
            Ok(()) => {
                swapchain.queue_ahead();
                self.lock_present.commit_ahead();
                self.frames.note_cursor_parts(ahead.cursor_parts);
                self.keep_frame_with_damage(
                    &ahead.target,
                    ahead.drawing,
                    ahead.transform,
                    ahead.damage.as_deref(),
                );
                self.frames.set_view(ahead.view);
                self.flip = ahead.flip;
                self.feedback = ahead.feedback;
                self.note_game(ahead.game, Instant::now());
                self.needs_redraw = false;
                self.last_clear = Some(ahead.clear);
                self.torn = false;
                true
            }
            Err(error) => {
                self.wanted_cursor = previous_cursor;
                swapchain.forget_ahead();
                self.lock_present.forget_ahead();
                if !std::mem::replace(&mut self.failing, true) {
                    warn!(
                        "{} did not take the frame drawn ahead: {error}",
                        self.output.name()
                    );
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AheadCheck {
    pub(super) queued: bool,
    pub(super) has_ahead: bool,
    pub(super) ahead_tried: bool,
    pub(super) dark: bool,
    pub(super) following: bool,
    pub(super) pace_allows: bool,
    pub(super) signal_matched: bool,
    pub(super) client_primary_queued: bool,
    pub(super) direct_shown: bool,
    pub(super) overlays_off: bool,
    pub(super) captures_empty: bool,
    pub(super) hardware_swapchain: bool,
}

impl AheadCheck {
    pub(super) const fn allows(self) -> bool {
        self.queued
            && !self.has_ahead
            && !self.ahead_tried
            && !self.dark
            && !self.following
            && self.pace_allows
            && self.signal_matched
            && !self.client_primary_queued
            && !self.direct_shown
            && self.overlays_off
            && self.captures_empty
            && self.hardware_swapchain
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AheadCommitCheck {
    pub(super) queued: bool,
    pub(super) dark: bool,
    pub(super) signal_matched: bool,
    pub(super) transform_matched: bool,
    pub(super) captured_matched: bool,
}

impl AheadCommitCheck {
    pub(super) const fn allows(self) -> bool {
        !self.queued
            && !self.dark
            && self.signal_matched
            && self.transform_matched
            && self.captured_matched
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CompositedChanges {
    pub(super) changed: bool,
    pub(super) cursor_moves: bool,
    pub(super) overlays_changed: bool,
    pub(super) from_client: bool,
    pub(super) signal_changed: bool,
}

impl CompositedChanges {
    pub(super) fn shows(self) -> bool {
        self.changed || self.cursor_moves || self.overlays_changed || self.from_client
    }

    pub(super) fn needs_commit(self) -> bool {
        self.shows() || self.signal_changed
    }
}

pub(super) fn composited_queue_outcome(
    changes: CompositedChanges,
    commit: impl FnOnce() -> Result<(), KmsError>,
) -> Result<bool, KmsError> {
    if !changes.needs_commit() {
        return Ok(false);
    }
    commit()?;
    Ok(changes.needs_commit())
}

#[expect(
    clippy::too_many_arguments,
    reason = "passes target, planned frame, geometry, clear color, and viewport to draw"
)]
fn render_drawn(
    gpu: &mut Gpu,
    output: &Output,
    target: &Texture,
    drawn: &Drawn<'_, Texture>,
    size: Size<i32, Physical>,
    transform: Transform,
    clear: [f32; 4],
    view: Option<scene::View>,
) -> Option<vulkan::Ended> {
    let (width, height) = target.size();
    let rendered = gpu
        .renderer
        .frame(target, (width, height))
        .and_then(|mut frame| {
            scene::draw_view(&mut frame, drawn, size, transform, clear, view)?;
            frame.finish()
        });
    match rendered {
        Ok(ended) => Some(ended),
        Err(error) => {
            if !error.is_device_lost() {
                warn!("{} could not be drawn: {error}", output.name());
            }
            None
        }
    }
}
