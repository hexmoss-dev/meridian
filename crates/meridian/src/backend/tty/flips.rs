use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use meridian_kms::{Flip as KmsFlip, drm::control::crtc};
use tracing::warn;

use super::super::rhythm::Rhythm;
use super::{
    committer::{CommitEvent, Failed},
    hotplug::complete_retiring,
    pacing::hitch,
    refresh,
    screen::{self, Screen},
    virtual_display::VirtualDisplay,
};
use crate::{
    clock,
    outputs::Output,
    presentation::{Presented, Refresh},
    protocols::presentation_time::wp_presentation_feedback::Kind,
    state::State,
};

/// Backoff before retrying a failed asynchronous display turn-off modeset.
const TURN_OFF_RETRY: Duration = Duration::from_millis(50);

impl State {
    pub(super) fn tty_commit_event(&mut self, event: CommitEvent) {
        match event {
            CommitEvent::Done { crtc, serial } => self.tty_commit_done(crtc, serial),
            CommitEvent::Failed(failed) => self.tty_failed(&failed),
        }
    }

    fn tty_commit_done(&mut self, crtc: crtc::Handle, serial: u64) {
        let Some(tty) = self.tty() else {
            return;
        };
        if let Some(retired) =
            complete_retiring(&mut tty.retiring_screens, crtc, serial, |screen| {
                screen.crtc.handle
            })
        {
            drop(retired);
            return;
        }
        if let Some(screen) = tty
            .screens
            .iter_mut()
            .find(|screen| screen.crtc.handle == crtc)
        {
            screen.turn_off_done(serial);
        }
    }

    pub(super) fn tty_failed(&mut self, failed: &Failed) {
        let Some(tty) = self.tty() else {
            return;
        };
        let active = tty.session.is_active();
        if let Some(retired) = complete_retiring(
            &mut tty.retiring_screens,
            failed.crtc,
            failed.serial,
            |screen| screen.crtc.handle,
        ) {
            if active || !screen::is_inactive_kms_error(&failed.error) {
                warn!(
                    "{} did not turn off: {}",
                    retired.output.name(),
                    failed.error
                );
            }
            drop(retired);
            return;
        }
        if self.handle_turn_off_failure(failed, active) {
            return;
        }
        let Some(tty) = self.tty() else {
            return;
        };
        let Some(screen) = tty.screens.iter_mut().find(|screen| {
            screen.crtc.handle == failed.crtc
                && screen
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.serial == failed.serial)
        }) else {
            return;
        };
        let what = screen
            .pending
            .as_ref()
            .map_or("", |pending| pending.what.as_str());
        if active || !screen::is_inactive_kms_error(&failed.error) {
            warn!(
                "{} did not take its frame ({}): {}",
                screen.output.name(),
                what,
                failed.error,
            );
        } else {
            tracing::debug!(
                "{} ignored inactive commit error ({}): {}",
                screen.output.name(),
                what,
                failed.error,
            );
        }
        screen.commit_failed(&failed.error, active);
        tty.sync_in_flight();
        if active {
            self.queue_frame();
        }
    }

    fn handle_turn_off_failure(&mut self, failed: &Failed, active: bool) -> bool {
        let Some(tty) = self.tty() else {
            return false;
        };
        let Some(screen) = tty.screens.iter_mut().find(|screen| {
            screen.crtc.handle == failed.crtc && screen.turning_off == Some(failed.serial)
        }) else {
            return false;
        };
        let retry = screen.turn_off_failed(failed.serial).unwrap_or(false);
        if active || !screen::is_inactive_kms_error(&failed.error) {
            warn!(
                "{} did not turn off: {}",
                screen.output.name(),
                failed.error
            );
        } else {
            tracing::debug!(
                "{} ignored inactive turn-off error: {}",
                screen.output.name(),
                failed.error,
            );
        }
        if active && retry {
            self.schedule_turn_off_retry(Instant::now());
        }
        true
    }

    fn schedule_turn_off_retry(&mut self, now: Instant) {
        self.frame_at(now + TURN_OFF_RETRY);
    }

    pub(super) fn tty_power_saver(&mut self, saving: bool) {
        let Some(tty) = self.tty() else {
            return;
        };
        if tty.power_saver == saving {
            return;
        }
        tty.power_saver = saving;
        meridian_realtime::set_power_saver(saving);
        self.tty_refresh_policy();
    }

    pub(crate) fn tty_refresh_policy(&mut self) {
        #[cfg(test)]
        {
            self.pacing.refresh_policy_checks += 1;
        }
        self.apply_tty_refresh_policy(Instant::now(), false);
    }

    pub(crate) fn tty_note_input(&mut self, now: Instant) {
        self.apply_tty_refresh_policy(now, true);
    }

    fn apply_tty_refresh_policy(&mut self, now: Instant, note_input: bool) {
        let crate::backend::Backend::Tty(tty) = &mut self.backend else {
            return;
        };
        let saving = tty.power_saver;
        let adaptive_enabled = self.shell.desktop.idle_refresh_step_down;
        let animating = self.shell.animating();
        let mut changed = false;
        for screen in &mut tty.screens {
            if !screen.queued && !self.shell.tearing(&screen.output) {
                screen.torn = false;
            }
            if note_input {
                screen.refresh_policy.note_input();
            }
            let app_cap_hz = self.shell.refresh_cap_on(&screen.output);
            changed |= screen.apply_refresh_policy(
                &tty.device,
                refresh::TargetInputs {
                    power_saver: saving,
                    adaptive_enabled,
                    following: screen.following() || screen.wanted.vrr,
                    animating,
                    app_cap_hz,
                    now,
                },
            );
        }
        if !adaptive_enabled {
            disarm_idle_refresh(tty);
        }
        if changed {
            if note_input {
                self.queue_frame();
            } else {
                self.queue_refresh_frame();
            }
        }
        if should_arm_idle_refresh(adaptive_enabled, animating, note_input) {
            self.arm_tty_idle_refresh(now);
        }
    }

    fn arm_tty_idle_refresh(&mut self, now: Instant) {
        let Some(tty) = self.tty() else {
            return;
        };
        let mut next_due: Option<Duration> = None;
        for screen in &mut tty.screens {
            if !screen.queued && !screen.dark {
                screen.refresh_policy.note_idle(now);
                if let Some(remaining) = screen.refresh_policy.next_deadline(now) {
                    next_due = Some(next_due.map_or(remaining, |best| best.min(remaining)));
                }
            }
        }
        let Some(delay) = next_due else {
            return;
        };
        arm_idle_refresh_at(tty, now + delay);
    }

    fn tty_idle_refresh(&mut self) {
        let now = Instant::now();
        let crate::backend::Backend::Tty(tty) = &mut self.backend else {
            return;
        };
        tty.idle_refresh_timer = None;
        let adaptive_enabled = self.shell.desktop.idle_refresh_step_down;
        let animating = self.shell.animating();
        if !adaptive_enabled || animating {
            return;
        }
        let saving = tty.power_saver;
        let mut changed = false;
        let mut next_due: Option<Duration> = None;
        for screen in &mut tty.screens {
            if !screen.queued && !screen.dark {
                if !self.shell.tearing(&screen.output) {
                    screen.torn = false;
                }
                let app_cap_hz = self.shell.refresh_cap_on(&screen.output);
                changed |= screen.apply_refresh_policy(
                    &tty.device,
                    refresh::TargetInputs {
                        power_saver: saving,
                        adaptive_enabled: true,
                        following: screen.following() || screen.wanted.vrr,
                        animating: false,
                        app_cap_hz,
                        now,
                    },
                );
                if let Some(remaining) = screen.refresh_policy.next_deadline(now) {
                    next_due = Some(next_due.map_or(remaining, |best| best.min(remaining)));
                }
            }
        }
        if let Some(delay) = next_due {
            arm_idle_refresh_at(tty, now + delay);
        }
        if changed {
            self.queue_refresh_frame();
        }
    }

    pub(super) fn tty_flips(&mut self) {
        let Some(tty) = self.tty() else {
            return;
        };
        let flips = match tty.device.flips() {
            Ok(flips) => flips,
            Err(error) => {
                warn!("{error}");
                return;
            }
        };
        for flip in flips {
            self.tty_shown(flip);
        }
    }

    pub(super) fn virtual_ticked(&mut self, output: &Output) {
        let Some(tty) = self.tty() else {
            return;
        };
        let Some(tick) = tty
            .virtual_display_mut(output)
            .and_then(VirtualDisplay::ticked)
        else {
            return;
        };
        if tick.flip.submitted.is_some() {
            if let (Some(ticket), Some(submitted), Some(fenced)) =
                (tick.flip.ticket, tick.flip.submitted, tick.flip.fenced)
            {
                tty.wake
                    .shown(ticket, submitted, fenced, tick.flip.unfinished);
            } else {
                tty.wake.cancelled();
            }
        }
        if let Some(log) = &mut tty.log
            && let Err(error) = log.write(
                &output.name(),
                tick.at,
                u32::try_from(tick.sequence).ok(),
                &tick.flip,
                false,
                tick.late,
            )
        {
            warn!("the pacing log stops: {error}");
            tty.log = None;
        }
        self.shell
            .performance
            .shown(tick.flip.ended, tick.at, tick.late, None);
        if self.shell.locked.is_some() {
            self.lock_drawn();
        }
        if self.frame_queued() {
            self.queue_frame();
        }
    }

    fn tty_shown(&mut self, flip: KmsFlip) {
        let Some(tty) = self.tty() else {
            return;
        };
        if let Some(shown) = finish_tty_flip(tty, flip) {
            self.shell
                .performance
                .shown(shown.drawn, shown.refreshed, shown.late, shown.hitch);
            self.finish_shown_refresh(shown.refreshed, shown.followed, shown.seamless_discovered);
            // Its commit held back, the cursor goes where the pointer is.
            if shown.followed {
                self.outputs_drawn(std::slice::from_ref(&shown.output));
                let leads = self.cursor_leads();
                self.backend.pointer_moved(&self.shell, leads);
            }
        }
        if self.shell.locked.is_some() {
            self.lock_drawn();
        }
        if self.frame_queued() {
            self.queue_frame();
        }
    }

    fn finish_shown_refresh(
        &mut self,
        refreshed: Instant,
        followed: bool,
        seamless_discovered: bool,
    ) {
        if seamless_discovered {
            self.tty_refresh_policy();
            self.publish_outputs();
        }
        let adaptive = self.shell.desktop.idle_refresh_step_down;
        if should_arm_idle_refresh(adaptive, self.shell.animating(), followed) {
            self.arm_tty_idle_refresh(refreshed);
        }
    }
}

struct ShownFlip {
    output: Output,
    drawn: Instant,
    refreshed: Instant,
    late: bool,
    hitch: Option<(Duration, u32)>,
    followed: bool,
    seamless_discovered: bool,
}

fn finish_tty_flip(tty: &mut super::Tty, flip: KmsFlip) -> Option<ShownFlip> {
    let monotonic = tty.device.caps().monotonic;
    let screen = tty
        .screens
        .iter_mut()
        .find(|screen| screen.crtc.handle == flip.crtc)?;
    if tty.log.is_some() {
        screen.flip.fenced = screen.pending.as_ref().and_then(screen::Pending::fenced);
    }
    if screen.flip.submitted.is_some() {
        if let (Some(ticket), Some(submitted), Some(drawn)) = (
            screen.flip.ticket,
            screen.flip.submitted,
            screen.pending.as_ref().and_then(screen::Pending::drawn),
        ) {
            tty.wake
                .shown(ticket, submitted, drawn, screen.flip.unfinished);
        } else {
            tty.wake.cancelled();
        }
    }
    let commit_at = screen
        .pending
        .as_ref()
        .map_or(screen.flip.frame, |pending| pending.at);
    screen.shown();
    let now = Instant::now();
    let (stamped, hw_clock) = flip_shown_timestamp(
        flip.time,
        clock::now(),
        now,
        commit_at,
        monotonic,
        screen.flip.torn,
    );
    let nominal = screen.nominal_period();
    let flip_following = screen.following() || screen.flip.torn;
    screen.refreshed = if flip_following {
        screen.grid.forget();
        stamped
    } else {
        screen.grid.place(stamped, nominal)
    };
    let period = screen.period();
    if screen.ahead.is_none() {
        screen.drawn_for.shown(screen.refreshed, period);
    }
    screen.sequence = Some(u64::from(flip.sequence));
    let late = screen
        .flip
        .aimed
        .is_some_and(|aimed| screen.refreshed > aimed + period / 2);
    let game_commits = std::mem::take(&mut screen.queued_game_commits);
    let game = game_commits > 0;
    let cadence = flip_cadence(screen, game, period);
    screen.flip.hitch = hitch(
        screen.refreshed,
        screen.flipped,
        screen.flip.asked,
        screen.flip.aimed,
        period,
        cadence,
    );
    screen.flipped = Some(screen.refreshed);
    if game {
        screen.rhythm.shown(screen.refreshed, game_commits);
    }
    screen.flip.moved = screen.take_cursor_moved();
    if let Some(log) = &mut tty.log
        && let Err(error) = log.write(
            &screen.output.name(),
            stamped,
            Some(flip.sequence),
            &screen.flip,
            game,
            late,
        )
    {
        warn!("the pacing log stops: {error}");
        tty.log = None;
    }
    if let Some(feedback) = screen.feedback.take() {
        send_flip_feedback(feedback, screen, flip.sequence, hw_clock);
    }
    let seamless_discovered = screen.ensure_seamless_probed(&tty.device);
    let had_ahead = screen.ahead.is_some();
    let followed = tty.session.is_active() && screen.commit_ahead(&tty.device);
    if had_ahead && !followed {
        tty.wake.cancelled();
    }
    Some(ShownFlip {
        output: screen.output.clone(),
        drawn: screen.flip.ended,
        refreshed: screen.refreshed,
        late,
        hitch: screen.flip.hitch,
        followed,
        seamless_discovered,
    })
}

pub(super) fn should_arm_idle_refresh(
    adaptive_enabled: bool,
    animating: bool,
    suppressed: bool,
) -> bool {
    adaptive_enabled && !animating && !suppressed
}

pub(super) fn should_rearm_idle_timer(armed_due: Option<Instant>, wanted_due: Instant) -> bool {
    armed_due.is_none_or(|armed| wanted_due < armed)
}

fn disarm_idle_refresh(tty: &mut super::Tty) {
    if let Some((token, _)) = tty.idle_refresh_timer.take() {
        tty.handle.remove(token);
    }
}

fn arm_idle_refresh_at(tty: &mut super::Tty, due: Instant) {
    let armed_due = tty.idle_refresh_timer.map(|(_, at)| at);
    if !should_rearm_idle_timer(armed_due, due) {
        return;
    }
    disarm_idle_refresh(tty);
    if let Ok(token) = tty
        .handle
        .insert_source(Timer::from_deadline(due), |_, (), state| {
            state.tty_idle_refresh();
            TimeoutAction::Drop
        })
    {
        tty.idle_refresh_timer = Some((token, due));
    }
}

fn send_flip_feedback(feedback: Presented, screen: &Screen, sequence: u32, hw_clock: bool) {
    let mut flags = Kind::Vsync | Kind::HwCompletion;
    flags.set(Kind::HwClock, hw_clock);
    flags.set(Kind::ZeroCopy, screen.flip.direct);
    flags.set(Kind::Vsync, !screen.flip.torn);
    let refresh = if screen.flip.torn {
        Refresh::Variable(screen.period())
    } else {
        screen.refresh()
    };
    feedback.presented(
        clock::of(screen.refreshed),
        refresh,
        u64::from(sequence),
        flags,
    );
}

/// Largest future lead a hardware pageflip timestamp may carry ahead of
/// userspace wakeup before it is treated as invalid (e.g. start-of-active stamps).
const MAX_FUTURE_FLIP_STAMP: Duration = Duration::from_millis(50);

pub(super) fn flip_shown_timestamp(
    event_time: Duration,
    clock_now: Duration,
    received: Instant,
    committed_at: Instant,
    monotonic: bool,
    torn: bool,
) -> (Instant, bool) {
    if !monotonic {
        return (received, false);
    }
    let stamped = if let Some(ahead) = event_time.checked_sub(clock_now) {
        if ahead > MAX_FUTURE_FLIP_STAMP {
            return (received, false);
        }
        received + ahead
    } else {
        received
            .checked_sub(clock_now.saturating_sub(event_time))
            .unwrap_or(received)
    };
    // Some drivers stamp async page-flip events with the preceding vblank.
    if torn && stamped < committed_at {
        return (received, false);
    }
    (stamped, true)
}

fn flip_cadence(screen: &Screen, game: bool, period: Duration) -> Duration {
    cadence_for(
        &screen.rhythm,
        screen.following() || screen.flip.torn,
        game,
        screen.flip.lead,
        period,
    )
}

pub(super) fn cadence_for(
    rhythm: &Rhythm,
    following: bool,
    game: bool,
    lead: Option<Duration>,
    period: Duration,
) -> Duration {
    let within_period = lead.is_some_and(|lead| lead <= period);
    if !game || !within_period {
        return period;
    }
    if following {
        rhythm.steady_interval(period).unwrap_or(period)
    } else {
        period.saturating_mul(rhythm.steady_multiple(period))
    }
}

#[cfg(test)]
mod tests;
