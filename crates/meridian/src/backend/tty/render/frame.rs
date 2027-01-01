use std::time::{Duration, Instant};

use meridian_kms as kms;
use tracing::warn;

use super::{PaintedFrame, RenderPass, pre_paint_activity, select_frame_elements};
use crate::{
    backend::{
        flip_log::{Flip, FlipLog},
        gpu::{CursorPart, Gpu},
        tty::{
            pacing::DrawnFor,
            refresh::{FrameActivity, TargetInputs},
            screen::{CursorShown, Drawing, Screen},
        },
    },
    state::Shell,
    window::WindowId,
};

#[derive(Clone, Copy)]
pub(super) struct QueuePlan {
    pub(super) clear: [f32; 4],
    pub(super) at: Instant,
    pub(super) not_before: Option<Instant>,
    pub(super) logging: bool,
    pub(super) has_ahead: bool,
    pub(super) free: bool,
    pub(super) unchanged: bool,
    pub(super) scene_changed: bool,
    pub(super) cursor_changed: bool,
}

#[derive(Clone, Copy)]
pub(super) struct UnchangedFrameCheck {
    pub(super) vrr_unchanged: bool,
    pub(super) scene_changed: bool,
    pub(super) cursor_changed: bool,
    pub(super) needs_redraw: bool,
    pub(super) signal_changed: bool,
    pub(super) cursor_plane_changed: bool,
    pub(super) overlays_changed: bool,
    pub(super) overlays_disabling: bool,
    pub(super) clear_changed: bool,
    pub(super) view_active: bool,
    pub(super) view_matches: bool,
}

pub(super) const fn should_skip_unchanged_frame(check: UnchangedFrameCheck) -> bool {
    check.vrr_unchanged
        || (!check.scene_changed
            && !check.cursor_changed
            && !check.needs_redraw
            && !check.signal_changed
            && !check.cursor_plane_changed
            && !check.overlays_changed
            && !check.overlays_disabling
            && !check.clear_changed
            && !check.view_active
            && check.view_matches)
}

pub(super) struct QueuedFrame {
    pub(super) direct: bool,
    pub(super) placed: Option<Instant>,
}

pub(super) struct FlipInputs<'a> {
    pub(super) ctx: &'a RenderPass,
    pub(super) started: Instant,
    pub(super) listed: Instant,
    pub(super) at: Instant,
    pub(super) following: bool,
    pub(super) lead: Duration,
    pub(super) queued: QueuedFrame,
    pub(super) drew: Option<String>,
    pub(super) committed: Option<Instant>,
    pub(super) scene_changed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameAction {
    Skipped,
    Held,
    Queued,
}

fn screen_target_inputs(
    screen: &Screen,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> TargetInputs {
    TargetInputs {
        power_saver,
        adaptive_enabled: shell.desktop.idle_refresh_step_down,
        following: screen.following() || screen.wanted.vrr,
        animating: ctx.animating,
        app_cap_hz: shell.refresh_cap_on(&screen.output),
        now: ctx.now,
    }
}

pub(super) fn prepare_screen_refresh_policy(
    screen: &mut Screen,
    device: &kms::Device,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> FrameActivity {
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

pub(super) fn promote_visual_refresh_policy(
    screen: &mut Screen,
    device: &kms::Device,
    power_saver: bool,
    shell: &Shell,
    ctx: &RenderPass,
) -> bool {
    screen.refresh_policy.note_frame(FrameActivity::Visual);
    let inputs = screen_target_inputs(screen, power_saver, shell, ctx);
    screen.apply_refresh_policy(device, inputs)
}

pub(super) fn turn_off_screen(screen: &mut Screen, device: &kms::Device, active: bool) -> bool {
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

pub(super) fn apply_turn_off(
    dark: &mut bool,
    outcome: Result<(), kms::KmsError>,
    output: &str,
) -> bool {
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

pub(super) fn handle_lost_frame(screen: &mut Screen, log: &mut Option<FlipLog>, now: Instant) {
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

pub(super) fn log_screen_hold(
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

pub(super) fn plan_vrr_hold(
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
    cursor_parts: Vec<CursorPart>,
    plan: QueuePlan,
    view: Option<crate::scene::View>,
) -> Option<QueuedFrame> {
    let ahead_cursor = if view.is_some() {
        CursorShown::Off
    } else {
        screen.plan_ahead_cursor(painted)?
    };
    let on_plane = matches!(ahead_cursor, CursorShown::At(..));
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
            cursor_parts,
            view,
        )
        .then_some(QueuedFrame {
            direct: false,
            placed,
        })
}

pub(super) fn queue_screen_frame(
    screen: &mut Screen,
    device: &kms::Device,
    gpu: &mut Gpu,
    shell: &Shell,
    painted: &mut crate::render::Painted,
    ahead_cursor_parts: Vec<CursorPart>,
    plan: QueuePlan,
) -> Option<QueuedFrame> {
    let view = shell.loupe_view(&screen.output, plan.at);
    let overlays_allowed =
        view.is_none() && !shell.desktop.overlay_planes_off && screen.captured.is_none();
    if should_skip_unchanged_frame(UnchangedFrameCheck {
        vrr_unchanged: plan.unchanged,
        scene_changed: plan.scene_changed,
        cursor_changed: plan.cursor_changed,
        needs_redraw: screen.needs_redraw,
        signal_changed: screen.signal_changed(),
        cursor_plane_changed: screen.cursor_changed(),
        overlays_changed: screen.overlays_changed(),
        overlays_disabling: !overlays_allowed && screen.has_active_overlays(),
        clear_changed: screen.last_clear != Some(plan.clear),
        view_active: view.is_some(),
        view_matches: screen.frames.matches_view(None),
    }) {
        return None;
    }
    if plan.has_ahead
        && let Some(queued) =
            try_queue_ahead(screen, device, gpu, painted, ahead_cursor_parts, plan, view)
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
            screen.queue_direct(device, element, tearing, plan.not_before)
        }
        None => None,
    };
    let direct = shown.is_some();
    if shown == Some(true) {
        screen.frames.shown(None);
        screen.needs_redraw = false;
        screen.last_clear = Some(plan.clear);
    }
    let queued = shown.unwrap_or_else(|| {
        let mut elements = elements;
        // Pictures taken of the display are handed its frames,
        // which then have to hold all it shows.
        screen.assign_overlays(device, &mut elements, overlays_allowed);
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
            plan.not_before,
        );
        if screen.fallback_without_cursor_plane(ok, on_plane) {
            // Cursor-plane placement was rejected by the card; fall back to compositing it.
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
                plan.not_before,
            );
        }
        ok
    });
    queued.then_some(QueuedFrame { direct, placed })
}

pub(super) fn build_screen_flip(screen: &mut Screen, inputs: FlipInputs<'_>) -> Flip {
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

pub(super) fn hand_out_screen_captures(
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

pub(super) fn record_screen_flip(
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

pub(super) fn record_drawn_for(
    drawn_for: &mut DrawnFor,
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
