//! When the frames of a canvas the toolkit draws are shown, as
//! presentation feedback tells: each frame is drawn for the refresh it is
//! shown at, matching the compositor's presentation-time animation model.

use std::{
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use rustix::time::ClockId;

use wayland_client::{Connection, Dispatch, QueueHandle, protocol::wl_surface::WlSurface};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::{self, WpPresentation},
    wp_presentation_feedback::{self, WpPresentationFeedback},
};

use crate::display::Heard;

/// The most refreshes after the first one it could make a frame is taken
/// to be shown at: past that it was a stall, not how the compositor paces
/// the surface.
const MAX_BEHIND: u32 = 3;
// Leaves compositor compositing and KMS latch headroom ahead of the next
// refresh when hinting GPU clock boost deadlines on the frame sync file.
const MAX_DEADLINE_MARGIN: Duration = Duration::from_millis(2);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
    shown: Instant,
    refresh: Duration,
}

#[derive(Debug, Default)]
pub(crate) struct Shown {
    grid: Option<Grid>,
    behind: u32,
}

impl Shown {
    pub(crate) fn aimed(&self, now: Instant) -> (Instant, Instant) {
        let Some(grid) = self.grid else {
            return (now, now);
        };
        let first = first_refresh_after(grid, now);
        (first, first + grid.refresh * self.behind)
    }

    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        let grid = self.grid?;
        let first = first_refresh_after(grid, now);
        let margin = (grid.refresh / 4).min(MAX_DEADLINE_MARGIN);
        Some(first.checked_sub(margin).unwrap_or(now))
    }

    fn presented(&mut self, first: Instant, shown: Instant, refresh: Duration) {
        if refresh.is_zero() {
            *self = Self::default();
            return;
        }
        self.grid = Some(Grid { shown, refresh });
        let late = shown.saturating_duration_since(first).as_nanos();
        let behind = (late + refresh.as_nanos() / 2) / refresh.as_nanos();
        self.behind = u32::try_from(behind).unwrap_or(MAX_BEHIND).min(MAX_BEHIND);
    }
}

fn first_refresh_after(grid: Grid, now: Instant) -> Instant {
    let Some(since) = now.checked_duration_since(grid.shown) else {
        return grid.shown;
    };
    let refreshes = since.as_nanos() / grid.refresh.as_nanos() + 1;
    grid.shown + grid.refresh * u32::try_from(refreshes).unwrap_or(u32::MAX)
}

/// The clocks a compositor may tell the times frames are shown on.
const CLOCKS: [ClockId; 6] = [
    ClockId::Monotonic,
    ClockId::MonotonicRaw,
    ClockId::MonotonicCoarse,
    ClockId::Boottime,
    ClockId::Realtime,
    ClockId::RealtimeCoarse,
];

pub(crate) type Clock = Arc<OnceLock<ClockId>>;

pub(crate) struct Feedback {
    first: Instant,
    aimed: Instant,
    clock: ClockId,
    shown: Arc<Mutex<Shown>>,
}

pub(crate) fn ask(
    (presentation, clock): (&WpPresentation, ClockId),
    surface: &WlSurface,
    handle: &QueueHandle<Heard>,
    (first, aimed): (Instant, Instant),
    shown: &Arc<Mutex<Shown>>,
) {
    presentation.feedback(
        surface,
        handle,
        Arc::new(Feedback {
            first,
            aimed,
            clock,
            shown: Arc::clone(shown),
        }),
    );
}

fn instant_of(clock: ClockId, seconds: u64, nanos: u32) -> Option<Instant> {
    let then = Duration::new(seconds, nanos);
    let clock = rustix::time::clock_gettime(clock);
    let now = Duration::new(
        u64::try_from(clock.tv_sec).ok()?,
        u32::try_from(clock.tv_nsec).ok()?,
    );
    let instant = Instant::now();
    match now.checked_sub(then) {
        Some(ago) => instant.checked_sub(ago),
        None => instant.checked_add(then.saturating_sub(now)),
    }
}

impl Dispatch<WpPresentation, Clock> for Heard {
    fn event(
        _: &mut Self,
        _: &WpPresentation,
        event: wp_presentation::Event,
        told: &Clock,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event
            && let Some(&clock) = CLOCKS.iter().find(|&&clock| clock as u32 == clk_id)
        {
            let _ = told.set(clock);
        }
    }
}

impl Dispatch<WpPresentationFeedback, Arc<Feedback>> for Heard {
    fn event(
        _: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        feedback: &Arc<Feedback>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation_feedback::Event::Presented {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
            refresh,
            ..
        } = event
        {
            let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
            let Some(shown) = instant_of(feedback.clock, seconds, tv_nsec) else {
                return;
            };
            let off = |earlier: Instant, later: Instant| {
                later.saturating_duration_since(earlier).as_secs_f64()
                    - earlier.saturating_duration_since(later).as_secs_f64()
            };
            tracing::trace!(
                shown_after_aimed_ms = off(feedback.aimed, shown) * 1e3,
                refresh_ms = f64::from(refresh) / 1e6,
                "frame shown"
            );
            feedback
                .shown
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .presented(feedback.first, shown, Duration::from_nanos(refresh.into()));
        }
    }
}

#[cfg(test)]
mod tests;
