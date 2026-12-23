use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use meridian_kms as kms;
use tracing::warn;

use super::super::{
    Asked, Pointing,
    flip_log::{Flip, FlipLog},
    gpu::Gpu,
};
use super::{
    EIGHT_BIT_FORMATS, TEN_BIT_FORMATS, Tty,
    color::drop_ten_bit_and_hdr,
    pacing::{Lead, Wake, drawn_for, shown_at},
    picture::drew,
    schedule::{ahead_of, drawn_lead, lead_of},
    screen::{Drawing, Screen},
    virtual_display::Queued,
};
use crate::{outputs::Output, performance::Draws, state::Shell, window::WindowId};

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
    started: Instant,
    listed: Instant,
}

#[derive(Clone, Copy)]
struct QueuePlan {
    clear: [f32; 4],
    at: Instant,
    logging: bool,
    has_ahead: bool,
    free: bool,
    unchanged: bool,
}

struct QueuedFrame {
    direct: bool,
    placed: Option<Instant>,
}

struct FlipInputs<'a> {
    ctx: &'a RenderPass,
    started: Instant,
    listed: Instant,
    at: Instant,
    following: bool,
    lead: Duration,
    queued: QueuedFrame,
    drew: Option<String>,
    committed: Option<Instant>,
    scene_changed: bool,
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
            display.queue(Queued { at, ended, flip });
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
        let (mut lead, mut at) = target_show_time(
            screen,
            ahead,
            ctx.draws,
            &self.wake,
            ctx.now,
            period,
            cursor_only,
        );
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
        }
        PaintedFrame {
            painted,
            scene_changed,
            clear,
            period,
            ahead: ahead.is_some(),
            lead: lead.ahead,
            at,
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
        // Meridian's own animations and pending signal changes (such as VRR
        // idle fallback) are never held or dropped.
        let waits = vrr_signal_waits(following, screen.wanted.vrr, screen.signal_changed())
            && game.is_some()
            && game == screen.game
            && !ctx.animating
            && shell.loupe_view(&screen.output, frame.at).is_none();
        let unchanged = waits && !frame.scene_changed;
        let held = plan_vrr_hold(screen, shell, ctx.now, &frame, waits, unchanged);
        let free = !screen.queued;
        let drew = ctx.logging.then(|| drew(&frame.painted.elements));
        let action = if let Some((due, reason)) = held {
            self.held = Some(self.held.map_or(due, |held| held.min(due)));
            screen.hold = Some(reason);
            log_screen_hold(
                &mut self.log,
                &screen.output.name(),
                ctx.now,
                reason,
                due,
                committed,
                &screen.next_picture.changes(&screen.picture),
            );
            FrameAction::Held
        } else {
            let cursor_changed = screen.frames.note_cursor(&frame.painted);
            if let Some(queued) = queue_screen_frame(
                screen,
                &self.device,
                &mut self.gpu,
                shell,
                &mut frame.painted,
                QueuePlan {
                    clear: frame.clear,
                    at: frame.at,
                    logging: ctx.logging,
                    has_ahead: frame.ahead,
                    free,
                    unchanged,
                },
            ) {
                if screen.submitted.is_some() {
                    self.wake.handed();
                    outcome.handed = true;
                    if let Some(ticket) = screen.ticket {
                        self.last_ticket = Some(self.last_ticket.map_or(ticket, |k| k.max(ticket)));
                    }
                } else if !queued.direct {
                    outcome.moved_on_planes = Some(frame.period);
                }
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
                if cursor_changed {
                    changed.push(screen.output.clone());
                }
                FrameAction::Skipped
            }
        };
        screen.next_picture.clear();
        if record_drawn_for(&mut screen.drawn_for, frame.at, free, frame.ahead, action) {
            screen.asked = None;
        } else if frame.ahead {
            screen.ahead_tried = true;
        }
        hand_out_screen_captures(&mut self.gpu, screen, shell, frame.at, &frame.painted);
        outcome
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

fn screen_target_inputs(
    screen: &Screen,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> super::refresh::TargetInputs {
    super::refresh::TargetInputs {
        power_saver,
        adaptive_enabled: shell.desktop.idle_refresh_step_down,
        following: screen.following() || screen.wanted.vrr,
        animating: ctx.animating,
        app_cap_hz: shell.refresh_cap_on(&screen.output),
        now: ctx.now,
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

fn prepare_screen_refresh_policy(
    screen: &mut Screen,
    device: &kms::Device,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> super::refresh::FrameActivity {
    let following = screen.following() || screen.wanted.vrr;
    let scan_video = shell.desktop.idle_refresh_step_down
        && !following
        && !ctx.animating
        && screen.refresh_policy.has_seamless();
    let video_advanced = if scan_video {
        if let Some(candidate) = shell.video_candidate(&screen.output) {
            screen.refresh_policy.note_video_candidate(
                candidate.id,
                candidate.frames,
                candidate.committed,
                candidate.explicit_video,
            )
        } else {
            screen.refresh_policy.clear_video();
            false
        }
    } else {
        screen.refresh_policy.clear_video();
        false
    };
    let activity = pre_paint_activity(ctx.animating, ctx.pointing.moved, video_advanced);
    screen.refresh_policy.note_frame(activity);
    let inputs = screen_target_inputs(screen, power_saver, shell, ctx);
    screen.apply_refresh_policy(device, inputs);
    activity
}

fn promote_visual_refresh_policy(
    screen: &mut Screen,
    device: &kms::Device,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> bool {
    screen
        .refresh_policy
        .note_frame(super::refresh::FrameActivity::Visual);
    let inputs = screen_target_inputs(screen, power_saver, shell, ctx);
    screen.apply_refresh_policy(device, inputs)
}

fn turn_off_screen(screen: &mut Screen, device: &kms::Device, active: bool) -> bool {
    for capture in screen.captures.drain(..) {
        capture.fail("the output is turned off");
    }
    if active && !screen.dark {
        let outcome = screen.turn_off(device);
        let name = screen.output.name();
        return apply_turn_off(&mut screen.dark, outcome, &name);
    }
    false
}

fn apply_turn_off(dark: &mut bool, outcome: Result<(), kms::KmsError>, output: &str) -> bool {
    match outcome {
        Ok(()) => {
            *dark = true;
            false
        }
        Err(error) => {
            warn!("{output} did not turn off: {error}");
            true
        }
    }
}

fn handle_lost_frame(screen: &mut Screen, log: &mut Option<FlipLog>, now: Instant) {
    // A frame the display never showed is let go of, for the next to
    // take its place; the kernel refuses it while that one is still on its way.
    let Some(pending) = screen.lost(now) else {
        return;
    };
    let unsignalled = pending.unsignalled();
    warn!(
        "{} never showed the frame queued {:?} ago ({}), waiting on {unsignalled:?}",
        screen.output.name(),
        now.saturating_duration_since(pending.at),
        pending.what,
    );
    if let Some(flip_log) = log
        && let Err(error) = flip_log.event(
            "lost",
            format_args!(
                "output={} {} unsignalled={unsignalled:?}",
                screen.output.name(),
                pending.what
            ),
        )
    {
        warn!("the pacing log stops: {error}");
        *log = None;
    }
    screen.forget_queued();
}

fn log_screen_hold(
    log: &mut Option<FlipLog>,
    output: &str,
    now: Instant,
    reason: &'static str,
    due: Instant,
    committed: Option<Instant>,
    changes: &str,
) {
    if let Some(flip_log) = log
        && let Err(error) = flip_log.hold(output, now, reason, due, committed, changes)
    {
        warn!("the pacing log stops: {error}");
        *log = None;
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

fn plan_vrr_hold(
    screen: &mut Screen,
    shell: &Shell,
    now: Instant,
    frame: &PaintedFrame,
    waits: bool,
    unchanged: bool,
) -> Option<(Instant, &'static str)> {
    if frame.scene_changed {
        screen.next_picture.fill_from(&frame.painted);
    }
    if waits && !unchanged {
        screen.held(
            now,
            frame.period,
            &screen.next_picture,
            shell.desktop.full_rate_pointer,
        )
    } else {
        None
    }
}

fn try_queue_ahead(
    screen: &mut Screen,
    device: &kms::Device,
    gpu: &mut Gpu,
    painted: &mut crate::render::Painted,
    plan: QueuePlan,
    view: Option<crate::scene::View>,
) -> Option<QueuedFrame> {
    let ahead_cursor = if view.is_some() {
        super::screen::CursorShown::Off
    } else {
        screen.plan_ahead_cursor(painted)?
    };
    let on_plane = matches!(ahead_cursor, super::screen::CursorShown::At(..));
    let cursor = (!painted.cursor.is_empty()).then_some(!on_plane);
    let keep_painted = !screen.captures.is_empty() || plan.free;
    let elements = select_frame_elements(painted, on_plane, keep_painted);
    if view.is_none() && screen.covering(device, &elements).is_some() {
        return None;
    }
    let placed = Some(Instant::now());
    let drawing = Drawing {
        at: plan.at,
        cursor,
    };
    screen
        .queue_ahead(
            gpu,
            elements,
            plan.clear,
            plan.logging,
            drawing,
            ahead_cursor,
            view,
        )
        .then_some(QueuedFrame {
            direct: false,
            placed,
        })
}

fn queue_screen_frame(
    screen: &mut Screen,
    device: &kms::Device,
    gpu: &mut Gpu,
    shell: &Shell,
    painted: &mut crate::render::Painted,
    plan: QueuePlan,
) -> Option<QueuedFrame> {
    if plan.unchanged {
        return None;
    }
    let view = shell.loupe_view(&screen.output, plan.at);
    if plan.has_ahead
        && let Some(queued) = try_queue_ahead(screen, device, gpu, painted, plan, view)
    {
        return Some(queued);
    }
    if !plan.free {
        return None;
    }
    let mut placed = None;
    let on_plane = if view.is_some() {
        screen.hide_cursor_plane();
        false
    } else {
        screen.place_cursor(device, gpu, painted)
    };
    let cursor = (!painted.cursor.is_empty()).then_some(!on_plane);
    let elements = select_frame_elements(painted, on_plane, !screen.captures.is_empty());
    // A window covering the display is shown as it is where the
    // card takes its buffer, and drawn where it does not.
    let shown = match view
        .is_none()
        .then(|| screen.covering(device, &elements))
        .flatten()
    {
        Some(element) => {
            let tearing = shell.tearing(&screen.output);
            screen.submitted = None;
            screen.ticket = None;
            screen.queue_direct(device, element, tearing)
        }
        None => None,
    };
    let direct = shown.is_some();
    if shown == Some(true) {
        screen.frames.shown(None);
    }
    let queued = shown.unwrap_or_else(|| {
        let mut elements = elements;
        // Pictures taken of the display are handed its frames,
        // which then have to hold all it shows.
        screen.assign_overlays(
            device,
            &mut elements,
            view.is_none() && !shell.desktop.overlay_planes_off && screen.captured.is_none(),
        );
        placed = Some(Instant::now());
        let drawing = Drawing {
            at: plan.at,
            cursor,
        };
        let ok = screen.queue(
            gpu,
            device,
            elements,
            plan.clear,
            plan.logging,
            drawing,
            view,
        );
        if !ok && on_plane && screen.is_failing() && screen.cursor_shown() {
            // Cursor-plane placement was rejected by the card; fall back to compositing it.
            screen.disable_cursor_plane();
            let fallback = Drawing {
                at: plan.at,
                cursor: Some(true),
            };
            return screen.queue(
                gpu,
                device,
                painted.elements.clone(),
                plan.clear,
                plan.logging,
                fallback,
                view,
            );
        }
        ok
    });
    queued.then_some(QueuedFrame { direct, placed })
}

fn build_screen_flip(screen: &mut Screen, inputs: FlipInputs<'_>) -> Flip {
    Flip {
        frame: inputs.ctx.now,
        started: inputs.started,
        listed: inputs.listed,
        placed: inputs.queued.placed,
        submitted: screen.submitted,
        ticket: screen.ticket,
        fenced: None,
        ended: Instant::now(),
        aimed: (!(inputs.following || (inputs.queued.direct && screen.torn))).then_some(inputs.at),
        asked: screen.asked,
        due: inputs.ctx.asked.due,
        lead: Some(inputs.lead),
        wait: Some(inputs.ctx.wait),
        hitch: None,
        moved: None,
        held: screen.hold.take(),
        direct: inputs.queued.direct,
        torn: inputs.queued.direct && screen.torn,
        unfinished: inputs.ctx.unfinished,
        areas: screen.areas.take(),
        largest: screen.largest.take(),
        drew: inputs.drew,
        committed: inputs.committed,
        changes: inputs.ctx.logging.then(|| {
            if inputs.scene_changed {
                screen.next_picture.changes(&screen.picture)
            } else {
                "none".to_owned()
            }
        }),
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

fn hand_out_screen_captures(
    gpu: &mut Gpu,
    screen: &mut Screen,
    shell: &mut Shell,
    at: Instant,
    painted: &crate::render::Painted,
) {
    if screen
        .frames
        .matches_view(shell.loupe_view(&screen.output, at))
    {
        gpu.hand_out_drawn(
            &mut screen.captures,
            &screen.frames,
            &screen.target,
            shell.blacks_out(&screen.output),
        );
    }
    gpu.hand_out_for_frames(
        &mut screen.captures,
        &screen.output,
        &screen.target,
        shell,
        at,
        painted,
        &screen.frames,
    );
}

fn record_screen_flip(
    screen: &mut Screen,
    flip: Flip,
    game: Option<(WindowId, u64)>,
    has_ahead: bool,
    now: Instant,
    scene_changed: bool,
) {
    match &mut screen.ahead {
        Some(follows) if has_ahead => {
            follows.flip = flip;
            follows.game = game;
        }
        _ => {
            screen.flip = flip;
            screen.note_game(game, now);
        }
    }
    if scene_changed {
        std::mem::swap(&mut screen.picture, &mut screen.next_picture);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameAction {
    Skipped,
    Held,
    Queued,
}

fn record_drawn_for(
    drawn_for: &mut super::pacing::DrawnFor,
    at: Instant,
    free: bool,
    has_ahead: bool,
    action: FrameAction,
) -> bool {
    if free || (has_ahead && action != FrameAction::Skipped) {
        drawn_for.drawn(at, action == FrameAction::Queued);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_vrr_frame_lets_subsequent_client_commit_through() {
        let now = Instant::now();
        let mut drawn_for = super::super::pacing::DrawnFor::default();
        assert!(record_drawn_for(
            &mut drawn_for,
            now,
            true,
            false,
            FrameAction::Held,
        ));
        assert_eq!(drawn_for.refresh(), Some(now));
        drawn_for.let_through();
        assert_eq!(drawn_for.refresh(), None);
    }

    #[test]
    fn apply_turn_off_keeps_screen_lit_and_requests_retry_on_error() {
        let mut dark = false;
        let retry = apply_turn_off(
            &mut dark,
            Err(kms::KmsError::Call(
                "atomic commit",
                std::io::Error::from_raw_os_error(libc::EBUSY),
            )),
            "DSI-1",
        );
        assert!(retry);
        assert!(!dark);
    }

    #[test]
    fn apply_turn_off_marks_screen_dark_on_success() {
        let mut dark = false;
        let retry = apply_turn_off(&mut dark, Ok(()), "DSI-1");
        assert!(!retry);
        assert!(dark);
    }
}
