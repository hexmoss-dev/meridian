mod frame;

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use tracing::warn;

use self::frame::{
    FlipInputs, FrameAction, QueuePlan, build_screen_flip, hand_out_screen_captures,
    handle_lost_frame, log_screen_hold, plan_vrr_hold, prepare_screen_refresh_policy,
    promote_visual_refresh_policy, queue_screen_frame, record_drawn_for, record_screen_flip,
    turn_off_screen,
};
use super::super::{Asked, Pointing, flip_log::Flip};
use super::{
    EIGHT_BIT_FORMATS, TEN_BIT_FORMATS, Tty,
    color::drop_ten_bit_and_hdr,
    pacing::{Lead, Wake, drawn_for, shown_at},
    picture::drew,
    schedule::{ahead_of, drawn_lead, lead_of},
    screen::Screen,
    virtual_display::Queued,
};
use crate::{outputs::Output, performance::Draws, state::Shell};

struct RenderPass {
    active: bool,
    animating: bool,
    logging: bool,
    now: Instant,
    asked: Asked,
    pointing: Pointing,
    unfinished: bool,
    draws: Draws,
    wait: Duration,
}

#[derive(Default)]
struct ScreenOutcome {
    handed: bool,
    moved_on_planes: Option<Duration>,
}

struct PaintedFrame {
    painted: crate::render::Painted,
    scene_changed: bool,
    clear: [f32; 4],
    period: Duration,
    ahead: bool,
    lead: Duration,
    at: Instant,
    not_before: Option<Instant>,
    started: Instant,
    listed: Instant,
}

impl Tty {
    fn render_virtuals(
        &mut self,
        shell: &mut Shell,
        ctx: &RenderPass,
        later: &[Output],
        changed: &mut Vec<Output>,
    ) {
        for display in &mut self.virtuals {
            let shown =
                shell.outputs.contains(display.output()) && !shell.unlit.contains(display.output());
            display.dark = !ctx.active || !shown;
            if display.dark {
                display.screen.fail_captures("the output is turned off");
                continue;
            }
            if let Some(first) = ctx.asked.first {
                display.asked = Some(display.asked.map_or(first, |kept| kept.min(first)));
            }
            let free = !display.is_queued();
            if !free && !display.screen.waits_on_captures() || later.contains(display.output()) {
                continue;
            }
            let started = Instant::now();
            let lead = drawn_lead(ctx.draws, &self.wake, ctx.wait, ctx.now, display.period());
            let at = display.drawn_for(ctx.now, lead);
            let lock_id = shell.opaque_lock_on(display.output(), at);
            if free && lock_id.is_some_and(|id| display.shown_lock != Some(id)) {
                display.screen.forget_contents();
            }
            let ended = display.screen.draw(&mut self.gpu, shell, ctx.now, at);
            let asked = display.asked;
            if free {
                display.drawn_for.drawn(at, ended.is_some());
                display.asked = None;
            }
            let Some(ended) = ended else {
                continue;
            };
            let output = display.output().clone();
            changed.push(output.clone());
            if !free {
                continue;
            }
            let ticket = ended.ticket();
            self.wake.handed();
            self.last_ticket = Some(self.last_ticket.map_or(ticket, |k| k.max(ticket)));
            let mut flip = Flip::new(ctx.now);
            flip.started = started;
            flip.listed = started;
            flip.ended = Instant::now();
            flip.submitted = Some(flip.ended);
            flip.ticket = Some(ticket);
            flip.aimed = Some(at);
            flip.asked = asked;
            flip.due = ctx.asked.due;
            flip.lead = Some(lead.ahead);
            flip.wait = Some(ctx.wait);
            flip.unfinished = ctx.unfinished;
            display.queue(Queued {
                at,
                ended,
                flip,
                lock_id,
            });
            let inserted =
                self.handle
                    .insert_source(Timer::from_deadline(at), move |_, (), state| {
                        state.virtual_ticked(&output);
                        TimeoutAction::Drop
                    });
            if let Err(error) = inserted {
                warn!("a virtual display's clock stopped: {error}");
            }
        }
    }

    pub(super) fn sync_in_flight(&mut self) {
        let screens: usize = self.screens.iter().map(Screen::in_flight_gpu_frames).sum();
        let virtuals = self
            .virtuals
            .iter()
            .filter(|display| display.is_queued())
            .count();
        self.wake.set_in_flight(screens + virtuals);
    }

    /// Whether `output` currently holds an uncommitted frame drawn ahead.
    pub fn has_ahead_on(&self, output: &Output) -> bool {
        self.screens
            .iter()
            .any(|screen| screen.output == *output && screen.ahead.is_some())
    }

    /// Queues a frame on every display that shows what it did and has
    /// shown its last one, those `later` aside, and hands out the pictures
    /// waiting for a frame. The outputs whose picture changed.
    pub fn render(
        &mut self,
        shell: &mut Shell,
        now: Instant,
        asked: Asked,
        pointing: Pointing,
        later: &[Output],
    ) -> Vec<Output> {
        let mut changed = Vec::new();
        self.last_ticket = None;
        self.sync_in_flight();
        let ctx = RenderPass {
            active: self.session.is_active(),
            animating: shell.animating(),
            logging: self.log.is_some(),
            now,
            asked,
            pointing,
            unfinished: std::mem::take(&mut self.waits_on_clients),
            draws: shell.performance.draws(now),
            wait: self.wake.expected(now),
        };
        // The shortest period of the displays that flipped to a frame the
        // GPU drew nothing of, and whether any frame gave the GPU work.
        let mut moved_on_planes = None;
        let mut handed = false;
        for index in 0..self.screens.len() {
            let outcome = self.render_screen(index, shell, &ctx, later, &mut changed);
            handed |= outcome.handed;
            if let Some(period) = outcome.moved_on_planes {
                moved_on_planes =
                    Some(moved_on_planes.map_or(period, |shortest: Duration| shortest.min(period)));
            }
        }
        let before_virtuals = changed.len();
        self.render_virtuals(shell, &ctx, later, &mut changed);
        handed |= changed.len() > before_virtuals;
        if let Some(period) = moved_on_planes.filter(|_| !handed) {
            self.keep_gpu_awake(now + period);
        }
        changed
    }

    fn render_screen(
        &mut self,
        index: usize,
        shell: &mut Shell,
        ctx: &RenderPass,
        later: &[Output],
        changed: &mut Vec<Output>,
    ) -> ScreenOutcome {
        let mut screen = &mut self.screens[index];
        let shown = shell.outputs.contains(&screen.output) && !shell.unlit.contains(&screen.output);
        if !ctx.active || !shown {
            if turn_off_screen(screen, &self.device, ctx.active) {
                let retry = ctx.now + Duration::from_millis(50);
                self.held = Some(self.held.map_or(retry, |held| held.min(retry)));
            }
            return ScreenOutcome::default();
        }
        if let Some(first) = ctx.asked.first {
            screen.asked = Some(screen.asked.map_or(first, |kept| kept.min(first)));
        }
        screen.pointing = ctx.pointing;
        if ctx.pointing.moved {
            screen.note_pointer_move(ctx.now);
        }
        if later.contains(&screen.output) {
            return ScreenOutcome::default();
        }
        handle_lost_frame(screen, &mut self.log, ctx.now);
        // Its last frame not shown yet, a display draws nothing now: what
        // it would show, glass blurred and all, is only for captures. But
        // while most frames take longer than one at a time leaves them,
        // one is drawn to follow it.
        if screen.queued
            && !screen.dark
            && screen.captures.is_empty()
            && ahead_of(screen, ctx.draws, &self.wake, ctx.wait, ctx.now).is_none()
        {
            return ScreenOutcome::default();
        }
        if screen.fourcc().is_none() {
            if !self.rebuild_screen_swapchain(index) {
                return ScreenOutcome::default();
            }
            screen = &mut self.screens[index];
        }
        if screen.dark {
            screen.dark = false;
            screen.lock_present.clear_shown();
            screen.forget_queued();
            screen.forget_contents();
            screen.flipped = None;
        }
        let ahead = screen
            .queued
            .then(|| ahead_of(screen, ctx.draws, &self.wake, ctx.wait, ctx.now))
            .flatten();
        if screen.queued && ahead.is_none() && screen.captures.is_empty() {
            return ScreenOutcome::default();
        }
        let frame = self.paint_screen_frame(index, shell, ctx, ahead);
        self.commit_screen_frame(index, shell, ctx, frame, changed)
    }

    fn rebuild_screen_swapchain(&mut self, index: usize) -> bool {
        let screen = &mut self.screens[index];
        if screen.ten_bit == Some(true) && self.gpu.node().is_some() {
            match screen.make_swapchain(&self.device, &mut self.gpu, &TEN_BIT_FORMATS[..2], true) {
                Ok(()) => return true,
                Err(_) if self.gpu.renderer.device_lost() => return false,
                Err(error) => {
                    warn!(
                        "{} lost 10-bit scanout, falling back to 8-bit: {error:#}",
                        screen.output.name()
                    );
                    if drop_ten_bit_and_hdr(screen, self.warmth) {
                        self.hdr_changed = true;
                    }
                }
            }
        } else if self.gpu.node().is_none() && drop_ten_bit_and_hdr(screen, self.warmth) {
            self.hdr_changed = true;
        }
        if let Err(error) =
            screen.make_swapchain(&self.device, &mut self.gpu, &EIGHT_BIT_FORMATS, true)
        {
            if !self.gpu.renderer.device_lost() {
                warn!("{} cannot be shown: {error:#}", screen.output.name());
            }
            return false;
        }
        true
    }

    fn paint_screen_frame(
        &mut self,
        index: usize,
        shell: &mut Shell,
        ctx: &RenderPass,
        ahead: Option<Lead>,
    ) -> PaintedFrame {
        let screen = &mut self.screens[index];
        if !screen.queued && !shell.tearing(&screen.output) {
            screen.torn = false;
        }
        let started = Instant::now();
        let clear = screen.target.color(shell.desktop.look.wallpaper.primary);
        let pre_activity =
            prepare_screen_refresh_policy(screen, &self.device, self.power_saver, shell, ctx);
        let mut period = screen.paint_period();
        let cursor_only = ctx.pointing.leads && !ctx.animating;
        let not_before = ctx.asked.not_before(&screen.output);
        let (mut lead, mut at) = target_show_time(
            screen,
            ahead,
            ctx.draws,
            &self.wake,
            ctx.now,
            period,
            cursor_only,
        );
        if let Some(until) = not_before {
            at = at.max(until);
        }
        let painted = self.gpu.output_elements(
            &screen.output,
            &screen.target,
            shell,
            at,
            true,
            &mut screen.panes,
        );
        let listed = Instant::now();
        let scene_changed = !screen.picture.matches_painted(&painted);
        if scene_changed
            && pre_activity == super::refresh::FrameActivity::Passive
            && promote_visual_refresh_policy(screen, &self.device, self.power_saver, shell, ctx)
        {
            period = screen.paint_period();
            (lead, at) = target_show_time(
                screen,
                ahead,
                ctx.draws,
                &self.wake,
                ctx.now,
                period,
                cursor_only,
            );
            if let Some(until) = not_before {
                at = at.max(until);
            }
        }
        PaintedFrame {
            painted,
            scene_changed,
            clear,
            period,
            ahead: ahead.is_some(),
            lead: lead.ahead,
            at,
            not_before,
            started,
            listed,
        }
    }

    fn commit_screen_frame(
        &mut self,
        index: usize,
        shell: &mut Shell,
        ctx: &RenderPass,
        mut frame: PaintedFrame,
        changed: &mut Vec<Output>,
    ) -> ScreenOutcome {
        let mut outcome = ScreenOutcome::default();
        let screen = &mut self.screens[index];
        if !screen.queued && !shell.tearing(&screen.output) {
            screen.torn = false;
        }
        let following = screen.following();
        let covering = shell.covering_in_front(&screen.output);
        let game = covering.map(|window| (window.id, window.frames));
        let committed = covering.map(|window| window.committed);
        let lock_id = shell.opaque_lock_on(&screen.output, frame.at);
        let force_lock = lock_id.is_some_and(|id| screen.lock_present.needs_commit(id));
        // Meridian's own animations and pending signal changes (such as VRR
        // idle fallback) are never held or dropped.
        let waits = !force_lock
            && vrr_signal_waits(following, screen.wanted.vrr, screen.signal_changed())
            && game.is_some()
            && game == screen.game
            && !ctx.animating
            && shell.loupe_view(&screen.output, frame.at).is_none();
        let unchanged = waits && !frame.scene_changed;
        let held = plan_vrr_hold(screen, shell, ctx.now, &frame, waits, unchanged);
        let free = !screen.queued;
        if force_lock && free {
            screen.forget_contents();
        }
        let drew = ctx.logging.then(|| drew(&frame.painted.elements));
        let action = if let Some((due, reason)) = held {
            self.note_screen_hold(index, ctx.now, due, reason, committed);
            FrameAction::Held
        } else {
            let screen = &mut self.screens[index];
            let cursor_parts = crate::backend::gpu::Frames::cursor_parts_of(&frame.painted);
            let (cursor_changed, ahead_cursor_parts) = if frame.ahead {
                (screen.frames.cursor_differs(&cursor_parts), cursor_parts)
            } else {
                (screen.frames.note_cursor_parts(cursor_parts), Vec::new())
            };
            if let Some(queued) = queue_screen_frame(
                screen,
                &self.device,
                &mut self.gpu,
                shell,
                &mut frame.painted,
                ahead_cursor_parts,
                QueuePlan {
                    clear: frame.clear,
                    at: frame.at,
                    not_before: frame.not_before,
                    logging: ctx.logging,
                    has_ahead: frame.ahead,
                    free,
                    unchanged,
                    scene_changed: frame.scene_changed,
                    cursor_changed,
                },
            ) {
                self.note_queued_submission(index, lock_id, &frame, queued.direct, &mut outcome);
                let screen = &mut self.screens[index];
                let flip = build_screen_flip(
                    screen,
                    FlipInputs {
                        ctx,
                        started: frame.started,
                        listed: frame.listed,
                        at: frame.at,
                        following,
                        lead: frame.lead,
                        queued,
                        drew,
                        committed,
                        scene_changed: frame.scene_changed,
                    },
                );
                record_screen_flip(
                    screen,
                    flip,
                    game,
                    frame.ahead,
                    ctx.now,
                    frame.scene_changed,
                );
                changed.push(screen.output.clone());
                FrameAction::Queued
            } else {
                if !frame.ahead && cursor_changed {
                    changed.push(screen.output.clone());
                }
                FrameAction::Skipped
            }
        };
        let screen = &mut self.screens[index];
        screen.next_picture.clear();
        if record_drawn_for(&mut screen.drawn_for, frame.at, free, frame.ahead, action) {
            screen.asked = None;
        } else if frame.ahead {
            screen.ahead_tried = true;
        }
        if !screen.captures.is_empty() {
            hand_out_screen_captures(&mut self.gpu, screen, shell, frame.at, &frame.painted);
        }
        outcome
    }

    fn note_queued_submission(
        &mut self,
        index: usize,
        lock_id: Option<u64>,
        frame: &PaintedFrame,
        direct: bool,
        outcome: &mut ScreenOutcome,
    ) {
        let screen = &mut self.screens[index];
        if frame.ahead && screen.ahead.is_some() {
            screen.lock_present.queue_ahead(lock_id);
        } else {
            screen.lock_present.queue(lock_id);
        }
        if screen.submitted.is_some() {
            self.wake.handed();
            outcome.handed = true;
            if let Some(ticket) = screen.ticket {
                self.last_ticket = Some(self.last_ticket.map_or(ticket, |k| k.max(ticket)));
            }
        } else if !direct {
            outcome.moved_on_planes = Some(frame.period);
        }
    }

    fn note_screen_hold(
        &mut self,
        index: usize,
        now: Instant,
        due: Instant,
        reason: &'static str,
        committed: Option<Instant>,
    ) {
        let screen = &mut self.screens[index];
        self.held = Some(self.held.map_or(due, |held| held.min(due)));
        screen.hold = Some(reason);
        log_screen_hold(
            &mut self.log,
            &screen.output.name(),
            now,
            reason,
            due,
            committed,
            &screen.next_picture.changes(&screen.picture),
        );
    }

    /// The pointer moved: a commit held back for the cursor puts it where
    /// the pointer is now, while it may lead the frame (`leads`).
    pub fn pointer_moved(&mut self, shell: &Shell, leads: bool) {
        let now = Instant::now();
        for screen in &mut self.screens {
            screen.note_pointer_move(now);
        }
        if !leads {
            return;
        }
        for screen in &self.screens {
            if !screen.holds_for_cursor() {
                continue;
            }
            // As the frame held back drew it, an animated cursor showing the
            // same image.
            let at = screen
                .flip
                .aimed
                .or_else(|| screen.drawn_for.refresh())
                .unwrap_or_else(Instant::now);
            let painted = self
                .gpu
                .cursor_elements(&screen.output, &screen.target, shell, at);
            screen.follow_cursor(&painted);
        }
    }

    /// Hands the GPU a run with nothing to draw when the pointer or a
    /// window on a plane of its own moved and the GPU would otherwise rest
    /// long enough by the next frame, at `next`, to wait to wake up for it:
    /// frames that draw nothing come between those that do, and the lead
    /// of every frame would have to cover the GPU waking up. Only while
    /// something moves: a GPU that powers down raises its clock for the
    /// first frame after a rest, which a run in the rest would forgo.
    fn keep_gpu_awake(&mut self, next: Instant) {
        if !self.wake.rests_too_long_by(next) {
            return;
        }
        match self.gpu.renderer.keep_awake() {
            Ok(()) => {
                self.wake.kept_awake(Instant::now());
                if let Some(log) = &mut self.log
                    && let Err(error) = log.event("awake", format_args!(""))
                {
                    warn!("the pacing log stops: {error}");
                    self.log = None;
                }
            }
            Err(error) if !error.is_device_lost() => {
                warn!("the GPU was not kept from resting: {error}");
            }
            Err(_) => {}
        }
    }
}

pub(super) fn vrr_signal_waits(following: bool, wanted_vrr: bool, signal_changed: bool) -> bool {
    following && wanted_vrr && !signal_changed
}

pub(super) fn pre_paint_activity(
    animating: bool,
    pointer_moved: bool,
    video_advanced: bool,
) -> super::refresh::FrameActivity {
    if animating || pointer_moved {
        super::refresh::FrameActivity::Input
    } else if video_advanced {
        super::refresh::FrameActivity::Visual
    } else {
        super::refresh::FrameActivity::Passive
    }
}

pub(super) fn select_frame_elements(
    painted: &mut crate::render::Painted,
    on_plane: bool,
    keep_painted: bool,
) -> Vec<crate::render::OutputElement> {
    if on_plane {
        painted.without_cursor()
    } else if keep_painted {
        painted.elements.clone()
    } else {
        painted.take_elements()
    }
}

pub(super) fn target_show_time(
    screen: &Screen,
    ahead: Option<Lead>,
    draws: Draws,
    wake: &Wake,
    now: Instant,
    period: Duration,
    cursor_only: bool,
) -> (Lead, Instant) {
    let following = screen.following();
    let lead = ahead.unwrap_or_else(|| lead_of(screen, draws, wake, now, period, cursor_only));
    // Drawn as it will be when shown, so motion keeps an even pace
    // however late after a refresh drawing starts.
    let at = match ahead {
        Some(_) => {
            let at = shown_at(now, screen.refreshed, period, following);
            at.max(screen.flip.aimed.unwrap_or(at)) + period
        }
        None => drawn_for(now, screen.refreshed, period, lead, following),
    };
    (lead, at)
}

#[cfg(test)]
mod tests;
