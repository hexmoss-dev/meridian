use std::time::Instant;

use meridian_kms::KmsError;

use super::{CursorShown, FailureAction, LOST_FLIP, Pending, Queued, Screen, reset_for_wake};

impl Screen {
    /// What its buffers hold is drawn again in full.
    pub fn forget_contents(&mut self) {
        self.needs_redraw = true;
        self.last_clear = None;
        self.damage.reset();
        self.frames.forget();
        self.ahead = None;
        self.lock_present.forget_ahead();
        if let Some(swapchain) = &mut self.swapchain {
            swapchain.forget_ahead();
            swapchain.forget_contents();
        }
    }

    /// Waits a while at most for the commits handed to its thread to be
    /// done.
    pub fn wait_for_commits(&self) {
        self.commits.idle();
    }

    /// The frame queued, if the display never showed it: a while has gone
    /// by since its commit was made with no flip told. Not while the commit
    /// is still being made, as a modeset can take long: a flip told then
    /// would be taken for the frame after it, and every flip after that
    /// for the one after its own.
    pub fn lost(&self, now: Instant) -> Option<&Pending> {
        let pending = self.pending.as_ref().filter(|_| self.queued)?;
        let made = self.commits.made_by(pending.serial)?;
        (now.saturating_duration_since(made) > LOST_FLIP).then_some(pending)
    }

    /// Lets go of the frame queued, which the display will not show.
    pub fn forget_queued(&mut self) {
        self.queued = false;
        self.pending = None;
        self.torn = false;
        self.layout_proven = false;
        self.primary_queued = Queued::Kept;
        for overlay in &mut self.overlays {
            overlay.forget_queued();
        }
        self.queued_game_commits = 0;
        self.feedback = None;
        self.ahead = None;
        self.ahead_tried = false;
        self.lock_present.forget_queued();
        self.feed.take_made();
        self.cursor_commit_at = None;
        if let Some(swapchain) = &mut self.swapchain {
            swapchain.forget_queued();
        }
        if let Some(cursor) = &mut self.cursor {
            cursor.swapchain.forget_queued();
        }
    }

    pub fn commit_failed(&mut self, error: &KmsError, session_active: bool) {
        let action = self
            .pending
            .as_ref()
            .map_or(FailureAction::RetryLayout, |pending| {
                pending.failure_action(error, session_active)
            });
        match action {
            FailureAction::Transient => {}
            FailureAction::RefuseAsync => self.async_refused = true,
            FailureAction::RefuseDirect => {
                if let Queued::Client(scanned) = &self.primary_queued {
                    self.unscannable.retain(|weak| !weak.is_gone());
                    self.unscannable.push(scanned.held.dmabuf.weak());
                }
            }
            FailureAction::RetryLayout => {
                for overlay in &self.overlays {
                    if let Some(on) = &overlay.wanted {
                        self.promotions.refused(on.id);
                    }
                }
            }
        }
        self.committed = None;
        self.committed_cursor = CursorShown::Unknown;
        self.checked_immediate = false;
        self.torn = false;
        self.failing = true;
        self.needs_redraw = true;
        self.last_clear = None;
        for entry in &mut self.scanned {
            entry.checked = [false; 2];
        }
        self.forget_queued();
    }

    /// Drops every GPU texture, fence, and cached backdrop held for this
    /// display while preserving its KMS swapchains so recovery avoids a modeset.
    pub fn drop_gpu_caches(&mut self) {
        self.commits.idle();
        self.targets.clear();
        self.ahead = None;
        self.ahead_tried = false;
        self.lock_present.forget_ahead();
        self.needs_redraw = true;
        self.last_clear = None;
        self.damage.reset();
        self.frames.forget();
        self.panes.clear();
        self.submitted = None;
        self.ticket = None;
        for capture in self.captures.drain(..) {
            capture.fail("the GPU reset");
        }
        if let Some(cursor) = &mut self.cursor {
            cursor.targets.clear();
            cursor.images.iter_mut().for_each(Vec::clear);
            cursor.retired.clear();
            cursor.fence = None;
        }
    }

    /// Retires the active swapchain so the next render rebuilds buffers for
    /// the current mode and format capabilities.
    pub fn drop_swapchain(&mut self) {
        if let Some(previous) = self.swapchain.take() {
            self.retired.push(previous);
        }
        self.targets.clear();
        self.ahead = None;
        self.ahead_tried = false;
        self.needs_redraw = true;
        self.last_clear = None;
        self.damage.reset();
        self.frames.forget();
        self.proven = false;
        self.layout_proven = false;
        self.refused.clear();
    }

    /// Another session had the display: what is committed and shown is not
    /// known, and set again in full with the next frame.
    pub fn taken_back(&mut self) {
        self.forget_queued();
        self.direct_shown = None;
        for overlay in &mut self.overlays {
            overlay.taken_back();
        }
        self.committed = None;
        self.committed_cursor = CursorShown::Unknown;
        self.async_refused = false;
        self.vrr_rejected = None;
        reset_for_wake(&mut self.dark, &mut self.wanted, &mut self.refresh_policy);
        self.grid.forget();
        if let Some(swapchain) = &mut self.swapchain {
            swapchain.released();
        }
    }

    /// Takes up what `objects`, read as the session came back, say of its
    /// connector, CRTC, and of the planes another session left lit on its CRTC.
    pub fn read_again(&mut self, objects: &meridian_kms::Objects) {
        if let Some(connector) = objects
            .connectors
            .iter()
            .find(|connector| connector.handle == self.connector.handle)
        {
            self.connector.props = connector.props.clone();
            if !connector.modes.is_empty() {
                self.connector.modes.clone_from(&connector.modes);
                self.modes.clone_from(&connector.modes);
            }
        }
        if let Some(crtc) = objects
            .crtcs
            .iter()
            .find(|crtc| crtc.handle == self.crtc.handle)
        {
            self.crtc.props = crtc.props.clone();
        }
        self.left_lit = objects
            .planes
            .iter()
            .filter(|plane| {
                plane.handle != self.plane.handle
                    && plane.crtc == Some(self.crtc.handle)
                    && plane.framebuffer.is_some()
            })
            .cloned()
            .collect();
    }

    /// The display showed the frame queued.
    pub fn shown(&mut self) {
        self.queued = false;
        self.pending = None;
        self.ahead_tried = false;
        self.lock_present.shown();
        match std::mem::replace(&mut self.primary_queued, Queued::Kept) {
            Queued::Kept => {}
            Queued::Swapchain => self.direct_shown = None,
            Queued::Client(scanned) => self.direct_shown = Some(scanned),
        }
        for overlay in &mut self.overlays {
            overlay.shown();
        }
        // Buffers their clients let go of free their memory once off the
        // display.
        self.scanned.retain(|entry| !entry.weak.is_gone());
        let Some(swapchain) = &mut self.swapchain else {
            return;
        };
        swapchain.shown();
        if let Some(cursor) = &mut self.cursor {
            cursor.swapchain.shown();
            if cursor.swapchain.shown_framebuffer().is_some() {
                cursor.retired.clear();
            }
        }
        // The frame shown may be the last of a swapchain replaced since.
        if swapchain.shown_framebuffer().is_some() || self.direct_shown.is_some() {
            self.retired.clear();
        }
    }

    /// Lets go of the framebuffer shown without taking it off the display,
    /// for whoever has it next to find it shown.
    pub fn leave_shown(&mut self) {
        if let Some(scanned) = &self.direct_shown {
            scanned.framebuffer.leave();
        } else {
            if let Some(swapchain) = &mut self.swapchain {
                swapchain.leave_shown();
            }
            for retired in &mut self.retired {
                retired.leave_shown();
            }
        }
        for overlay in &self.overlays {
            overlay.leave_shown();
        }
    }
}
