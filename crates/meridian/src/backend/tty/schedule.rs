use std::time::{Duration, Instant};

use super::super::RefreshTarget;
use super::{
    Tty,
    pacing::{
        LastFlip, Lead, Wake, after_a_rest, ahead_lead, callback_time, deadline, direct_lead, lead,
        left_for_later, rested_lead, sequence_at, shown_at, uses_direct_lead,
    },
    render::target_show_time,
    screen::Screen,
    virtual_display::VirtualDisplay,
};
use crate::{outputs::Output, performance::Draws, presentation::Refresh};

impl Tty {
    /// When a frame drawn on an output at `now` would be shown, how the
    /// display refreshes, and the sequence that refresh would have.
    pub fn next_refresh(&self, output: &Output, now: Instant) -> Option<(Instant, Refresh, u64)> {
        if let Some(display) = self.virtual_display(output) {
            return Some(display.next_refresh(now));
        }
        let screen = self.screen(output)?;
        let refresh = screen.refresh();
        let period = screen.period();
        let variable = matches!(refresh, Refresh::Variable(_));
        let at = shown_at(now, screen.refreshed, period, variable);
        let sequence = screen
            .sequence
            .map_or(0, |last| sequence_at(last, screen.refreshed, at, period));
        Some((at, refresh, sequence))
    }

    /// Target scanout time and lead matching `render()` for `output` at `now`.
    pub fn refresh_target(
        &self,
        output: &Output,
        now: Instant,
        draws: Draws,
        cursor_only: bool,
    ) -> Option<RefreshTarget> {
        let wait = self.wake.expected(now);
        if let Some(display) = self.virtual_display(output) {
            let period = display.period();
            let base = drawn_lead(draws, &self.wake, wait, now, period);
            let chosen = if display.is_queued() {
                base.behind_one(period)
            } else {
                base
            };
            return Some(RefreshTarget {
                shown: display.drawn_for(now, chosen),
                period,
                variable: false,
                lead_ahead: chosen.ahead,
                lead_least: chosen.least,
            });
        }
        let screen = self.screen(output)?;
        let period = screen.period();
        let ahead = ahead_of(screen, draws, &self.wake, wait, now);
        let (chosen, shown) =
            target_show_time(screen, ahead, draws, &self.wake, now, period, cursor_only);
        Some(RefreshTarget {
            shown,
            period,
            variable: screen.following(),
            lead_ahead: chosen.ahead,
            lead_least: chosen.least,
        })
    }

    /// The time frame callbacks told on an output at `now` carry.
    pub fn callback_time(&mut self, output: &Output, now: Instant) -> Option<Instant> {
        if let Some(display) = self.virtual_display_mut(output) {
            return Some(display.callback_time(now));
        }
        let screen = self.screen_mut(output)?;
        let period = screen.period();
        let variable = matches!(screen.refresh(), Refresh::Variable(_));
        let at = callback_time(now, screen.refreshed, period, variable, screen.told);
        screen.told = Some(at);
        Some(at)
    }

    /// Whether a frame drawn now could be queued on some display, or drawn
    /// to follow the one queued, frames taking as long as `draws` tells.
    pub fn takes_frame(&self, draws: Draws) -> bool {
        let now = Instant::now();
        let wait = self.wake.expected(now);
        !self.session.is_active()
            || (self.screens.is_empty() && self.virtuals.is_empty())
            || self.screens.iter().any(|screen| {
                !screen.queued
                    || screen.lost(now).is_some()
                    || ahead_of(screen, draws, &self.wake, wait, now).is_some()
            })
            || self.virtuals.iter().any(|display| !display.is_queued())
    }

    /// Whether a frame drawn now on an output's display is drawn to follow
    /// the one queued there, frames taking as long as `draws` tells.
    pub fn draws_ahead_on(&self, output: &Output, draws: Draws) -> bool {
        let now = Instant::now();
        let wait = self.wake.expected(now);
        self.screen(output)
            .is_some_and(|screen| ahead_of(screen, draws, &self.wake, wait, now).is_some())
    }

    /// Earliest scanout instant rendered for active displays in the last pass,
    /// falling back to `now` when any display was deferred or drew ahead.
    pub fn rendered_at(&self, now: Instant, later: &[Output]) -> Instant {
        let has_ahead = self.screens.iter().any(|screen| screen.ahead.is_some());
        let targets = self
            .screens
            .iter()
            .filter(|screen| !screen.dark)
            .map(|screen| screen.drawn_for.refresh())
            .chain(
                self.virtuals
                    .iter()
                    .filter(|display| !display.dark)
                    .map(|display| display.drawn_for.refresh()),
            );
        animation_settle_time(now, later.is_empty(), has_ahead, targets)
    }

    /// When the next frame is to be drawn: at the earliest deadline of the
    /// lit displays free to take one, else of those waiting to show one.
    /// `draws` tells how long frames took to draw lately; what the GPU is
    /// expected to wait after its rest is added to it.
    pub fn frame_due(&self, now: Instant, draws: Draws, cursor_only: bool) -> Option<Instant> {
        if !self.session.is_active() {
            return None;
        }
        let lit = || self.screens.iter().filter(|screen| !screen.dark);
        let wait = self.wake.expected(now);
        let due = |screen: &Screen| self.due_on(screen, now, draws, wait, cursor_only);
        let lit_virtuals = || self.virtuals.iter().filter(|display| !display.dark);
        let due_virtual = |display: &VirtualDisplay| {
            display.due(now, |period| {
                drawn_lead(draws, &self.wake, wait, now, period)
            })
        };
        lit()
            .filter(|screen| {
                !screen.queued || ahead_of(screen, draws, &self.wake, wait, now).is_some()
            })
            .map(due)
            .chain(
                lit_virtuals()
                    .filter(|display| !display.is_queued())
                    .map(due_virtual),
            )
            .min()
            .or_else(|| lit().map(due).chain(lit_virtuals().map(due_virtual)).min())
    }

    fn due_on(
        &self,
        screen: &Screen,
        now: Instant,
        draws: Draws,
        wait: Duration,
        cursor_only: bool,
    ) -> Instant {
        let period = screen.period();
        deadline(
            now,
            screen.refreshed,
            screen.drawn_for.refresh(),
            period,
            ahead_of(screen, draws, &self.wake, wait, now)
                .unwrap_or_else(|| lead_of(screen, draws, &self.wake, now, period, cursor_only)),
            screen.following(),
            screen.queued,
        )
    }

    /// The displays a frame drawn at `now` leaves to their own deadlines:
    /// free displays at a fixed rate, and virtual ones, while another lit
    /// display's deadline has come. Each with its deadline where a frame
    /// was asked for it that it has not drawn, by this frame when `asked`:
    /// one drawn only for a display left before leaves the others to the
    /// next frame asked for, or two displays would draw for each other's
    /// deadlines with nothing asked.
    pub fn left_for_later(
        &self,
        now: Instant,
        draws: Draws,
        asked: bool,
        cursor_only: bool,
    ) -> Vec<(Output, Option<Instant>)> {
        if !self.session.is_active() {
            return Vec::new();
        }
        let wait = self.wake.expected(now);
        let screens = self
            .screens
            .iter()
            .filter(|screen| {
                !screen.dark
                    && (!screen.queued || ahead_of(screen, draws, &self.wake, wait, now).is_some())
            })
            .map(|screen| {
                let may_wait = !screen.queued && !screen.following();
                let due = self.due_on(screen, now, draws, wait, cursor_only);
                let owed = deferred_screen_owed(screen.asked.is_some(), screen.signal_changed());
                (&screen.output, due, may_wait, owed)
            });
        let virtuals = self
            .virtuals
            .iter()
            .filter(|display| !display.dark && !display.is_queued())
            .map(|display| {
                let due = display.due(now, |period| {
                    drawn_lead(draws, &self.wake, wait, now, period)
                });
                (display.output(), due, true, display.asked.is_some())
            });
        let dues: Vec<(&Output, Instant, bool, bool)> = screens.chain(virtuals).collect();
        let times: Vec<Instant> = dues.iter().map(|&(_, due, _, _)| due).collect();
        let left = left_for_later(&times, now, draws.drawing.unwrap_or_default());
        dues.into_iter()
            .zip(left)
            .filter(|&((_, _, may_wait, _), left)| may_wait && left)
            .map(|((output, due, _, owed), _)| (output.clone(), (asked || owed).then_some(due)))
            .collect()
    }
}

pub(super) fn deferred_screen_owed(screen_asked: bool, signal_changed: bool) -> bool {
    screen_asked || signal_changed
}

pub(super) fn ahead_of(
    screen: &Screen,
    draws: Draws,
    wake: &Wake,
    wait: Duration,
    now: Instant,
) -> Option<Lead> {
    let period = screen.period();
    screen
        .draws_ahead()
        .then(|| ahead_lead(draws, wake, wait, period, now))
        .flatten()
}

pub(super) fn drawn_lead(
    draws: Draws,
    wake: &Wake,
    wait: Duration,
    now: Instant,
    period: Duration,
) -> Lead {
    match draws.for_lead().or(draws.before) {
        Some(draw) if after_a_rest(wake, now, period) => rested_lead(draw, wait, period),
        draw => lead(draw, wait, period),
    }
}

pub(super) fn lead_of(
    screen: &Screen,
    draws: Draws,
    wake: &Wake,
    now: Instant,
    period: Duration,
    cursor_only: bool,
) -> Lead {
    let last = if screen.flip.direct {
        LastFlip::DirectScanout
    } else if screen.flipped.is_some() && screen.flip.submitted.is_none() {
        LastFlip::CursorOnly {
            shown: screen.cursor_shown() && screen.cursor_recently_moved(now),
        }
    } else {
        LastFlip::Drawn
    };
    if uses_direct_lead(last, cursor_only) {
        return direct_lead(period);
    }
    let wait = wake.expected(now);
    let lead = drawn_lead(draws, wake, wait, now, period);
    if screen.queued {
        lead.behind_one(period)
    } else {
        lead
    }
}

pub(super) fn animation_settle_time(
    now: Instant,
    later_empty: bool,
    has_ahead: bool,
    targets: impl IntoIterator<Item = Option<Instant>>,
) -> Instant {
    if !later_empty || has_ahead {
        return now;
    }
    let mut earliest: Option<Instant> = None;
    for target in targets {
        let Some(at) = target else {
            return now;
        };
        earliest = Some(earliest.map_or(at, |best| best.min(at)));
    }
    earliest.map_or(now, |at| at.max(now))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::animation_settle_time;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn animation_settle_time_uses_earliest_rendered_target_unless_deferred_or_ahead() {
        let now = Instant::now();
        let target_a = now + 4 * MS;
        let target_b = now + 8 * MS;
        assert_eq!(
            animation_settle_time(now, true, false, [Some(target_a), Some(target_b)]),
            target_a
        );
        assert_eq!(
            animation_settle_time(now, false, false, [Some(target_a)]),
            now
        );
        assert_eq!(
            animation_settle_time(now, true, true, [Some(target_a)]),
            now
        );
        assert_eq!(
            animation_settle_time(now, true, false, [Some(target_a), None]),
            now
        );
        assert_eq!(
            animation_settle_time(now, true, false, [now.checked_sub(2 * MS)]),
            now
        );
        assert_eq!(animation_settle_time(now, true, false, []), now);
    }
}
