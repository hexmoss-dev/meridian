//! Content updates held back until they are due: until the update before
//! is shown (fifo), as games presenting in FIFO mode ask, or until a time
//! (commit-timing), as video players and Vulkan's FIFO mode ask. Fifo
//! updates on shown surfaces are let through as each frame is drawn; timed
//! ones as the first frame shown no sooner than their time is drawn.
//! Windows out of sight are let to draw and lower their fifo barriers about
//! once a second, as is every surface while the session's terminal is
//! switched away.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use wayland_server::{Client, Resource, protocol::wl_surface::WlSurface};

use crate::{
    backend::RefreshTarget,
    clock,
    compositor::{
        Barrier, SurfaceAttributes, TraversalAction, add_blocker, add_pre_commit_hook, get_parent,
        with_states, with_surface_tree_downward,
    },
    layers::map_of,
    outputs::Output,
    presentation::{self, Presented},
    state::State,
    window::WindowId,
};

pub(crate) mod commit_timing;
pub(crate) mod fifo;

const HIDDEN_PACE: Duration = Duration::from_secs(1);
/// Maximum future lead accepted by commit-timing; video players and swapchains
/// schedule at most a few seconds ahead, while clamping to 60 s keeps slow
/// pipelines intact without letting a client pin entries indefinitely.
const MAX_TIMED_HORIZON: Duration = Duration::from_mins(1);
/// Maximum pending commit-timing entries held for one surface at once; a
/// client schedules a small swapchain ahead, and later commits stay ordered
/// behind earlier blockers in the surface's transaction queue.
const MAX_TIMED_PER_SURFACE: usize = 16;
/// Global cap on queued commit-timing entries across all clients, sized above
/// the per-client transaction limit (1024) while bounding per-frame scans.
const MAX_TIMED_TOTAL: usize = 2048;

#[derive(Debug, Default)]
struct PendingTimed(Arc<AtomicUsize>);

struct PendingSlot(Arc<AtomicUsize>);

impl PendingSlot {
    fn acquire(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(counter))
    }
}

impl Drop for PendingSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct Timed {
    surface: WlSurface,
    due: Duration,
    barrier: Barrier,
    _pending: PendingSlot,
}

pub(crate) struct TimedRelease {
    pub wake: Option<Instant>,
    pub applied: bool,
    pub signalled: bool,
    pub not_before: Vec<(Output, Instant)>,
}

impl TimedRelease {
    pub(crate) fn queues_frame(&self, has_unfinished: bool) -> bool {
        self.applied || (self.signalled && has_unfinished)
    }
}

impl State {
    fn lower_fifo_roots(&mut self, roots: &[WlSurface]) -> TimedRelease {
        if self.pacing.fifo_surfaces == 0 {
            return TimedRelease {
                wake: None,
                applied: false,
                signalled: false,
                not_before: Vec::new(),
            };
        }
        let mut released: Vec<Client> = Vec::new();
        let mut signalled_on = Vec::new();
        for root in roots {
            with_surface_tree_downward(
                root,
                &(),
                |_, _, ()| TraversalAction::DoChildren(()),
                |surface, states, ()| {
                    let signalled = fifo::lower(states);
                    if signalled {
                        signalled_on.push(surface.id().protocol_id());
                    }
                    if signalled
                        && let Some(client) = surface.client()
                        && !released.iter().any(|seen| seen.id() == client.id())
                    {
                        released.push(client);
                    }
                },
                |_, _, ()| true,
            );
        }
        for id in signalled_on {
            self.backend
                .log_event("released", format_args!("surface={id}"));
        }
        let signalled = !released.is_empty();
        let mut applied = false;
        for client in released {
            applied |= crate::compositor::blocker_cleared(self, &client);
        }
        TimedRelease {
            wake: None,
            applied,
            signalled,
            not_before: Vec::new(),
        }
    }

    pub(crate) fn release_due_updates(&mut self, taking: &[Output]) -> bool {
        if self.pacing.fifo_surfaces == 0 || !self.backend.showing() {
            return false;
        }
        let roots: Vec<WlSurface> = self
            .client_roots_excluding(&self.pacing.out_of_sight)
            .into_iter()
            .filter_map(|(root, output)| {
                output
                    .is_none_or(|output| taking.contains(&output))
                    .then_some(root)
            })
            .collect();
        let release = self.lower_fifo_roots(&roots);
        let queue = release.queues_frame(!self.pacing.unfinished.is_empty());
        if queue && !release.applied {
            self.backend.update_let_through();
        }
        queue
    }

    pub(crate) fn time_commits(surface: &WlSurface) {
        add_pre_commit_hook(surface, |state, surface| {
            let Some(raw_due) = with_states(surface, commit_timing::take_timestamp) else {
                return;
            };
            let Some((due, left)) = clamp_due(raw_due, clock::now()) else {
                return;
            };
            let pending = pending_counter(surface);
            if !accept_timed(
                &mut state.pacing.timed,
                pending.load(Ordering::Relaxed),
                |entry| entry.surface.is_alive(),
                |entry| entry.barrier.signal(),
            ) {
                return;
            }
            state.backend.log_event(
                "timed",
                format_args!(
                    "surface={} in={:.3}",
                    surface.id().protocol_id(),
                    left.as_secs_f64() * 1000.0
                ),
            );
            let barrier = Barrier::new(false);
            add_blocker(surface, barrier.clone());
            state.pacing.timed.push(Timed {
                surface: surface.clone(),
                due,
                barrier,
                _pending: PendingSlot::acquire(&pending),
            });
            let instant = Instant::now();
            let roots = state.client_roots();
            let first = state.shell.outputs.first();
            let output = surface_output(surface, &roots, first);
            let target = state.timed_target(output.as_ref(), instant);
            let wake = wake_for(left, instant, target);
            state.arm_timed_wake(wake);
        });
    }

    pub(crate) fn release_timed_updates(&mut self, now: Instant) -> TimedRelease {
        if self.pacing.timed.is_empty() {
            return TimedRelease {
                wake: None,
                applied: false,
                signalled: false,
                not_before: Vec::new(),
            };
        }
        let roots = self.client_roots();
        let first = self.shell.outputs.first().cloned();
        let (clock, instant) = (clock::now(), Instant::now().max(now));
        let mut released: Vec<Client> = Vec::new();
        let mut wake: Option<Instant> = None;
        let mut signalled = false;
        let mut not_before: Vec<(Output, Instant)> = Vec::new();
        for timed in std::mem::take(&mut self.pacing.timed) {
            let output = surface_output(&timed.surface, &roots, first.as_ref());
            let target = self.timed_target(output.as_ref(), instant);
            // One whose surface is gone goes, not to hold up those after it.
            if timed.surface.is_alive() && !is_due(timed.due, clock, instant, target) {
                let left = timed.due.saturating_sub(clock);
                if let Some(at) = wake_for(left, instant, target) {
                    wake = Some(wake.map_or(at, |wake| wake.min(at)));
                }
                self.pacing.timed.push(timed);
                continue;
            }
            timed.barrier.signal();
            if timed.surface.is_alive() {
                signalled = true;
                if let (Some(output), Some(due_at)) =
                    (output, vrr_not_before(timed.due, clock, instant, target))
                {
                    merge_not_before(&mut not_before, output.clone(), due_at);
                    merge_not_before(&mut self.pacing.timed_not_before, output, due_at);
                }
            }
            let id = timed.surface.id().protocol_id();
            self.backend.log_event("due", format_args!("surface={id}"));
            if let Some(client) = timed.surface.client()
                && !released.iter().any(|seen| seen.id() == client.id())
            {
                released.push(client);
            }
        }
        let mut applied = false;
        for client in released {
            applied |= crate::compositor::blocker_cleared(self, &client);
        }
        TimedRelease {
            wake,
            applied,
            signalled,
            not_before,
        }
    }

    fn timed_target(&self, output: Option<&Output>, now: Instant) -> Option<RefreshTarget> {
        let output = output?;
        let draws = self.shell.performance.draws(now);
        self.backend
            .refresh_target(output, now, draws, self.cursor_only_expected())
    }

    pub(crate) fn arm_timed_wake(&mut self, wake: Option<Instant>) {
        if let Some(wake) = wake {
            self.pacing.timed_wake = Some(self.pacing.timed_wake.map_or(wake, |at| at.min(wake)));
        }
    }

    pub(crate) fn set_timed_wake(&mut self, wake: Option<Instant>) {
        self.pacing.timed_wake = None;
        self.come_back_for_timed(wake);
    }

    pub(crate) fn come_back_for_timed(&mut self, wake: Option<Instant>) {
        match wake {
            Some(wake) if wake > Instant::now() => {
                self.pacing.timed_wake =
                    Some(self.pacing.timed_wake.map_or(wake, |at| at.min(wake)));
            }
            Some(_) => {
                self.backend.update_let_through();
                self.queue_frame();
            }
            None => {}
        }
    }

    /// The time frame callbacks told now on `output` carry, which clients
    /// time their animations by, on the presentation clock: at a fixed rate
    /// its display's last refresh, so callbacks come a whole number of
    /// periods apart; else now. Told once for all told together.
    pub(crate) fn callback_time(&mut self, output: &Output) -> Duration {
        self.backend
            .callback_time(output, Instant::now())
            .map_or_else(clock::now, clock::of)
    }

    pub(crate) fn tell_hidden(&mut self, hidden: &[WindowId]) -> Option<Instant> {
        let output = self.shell.outputs.first()?.clone();
        let now = Instant::now();
        if now >= self.pacing.hidden_told + HIDDEN_PACE {
            self.pacing.hidden_told = now;
            let time = clock::now();
            let mut feedback = Presented::new(&output);
            let mut roots = Vec::new();
            for window in self
                .shell
                .windows
                .iter()
                .filter(|window| hidden.contains(&window.id))
            {
                window.send_frame(time);
                window.take_presentation_feedback(&mut feedback);
                roots.extend(window.surface_trees());
            }
            feedback.discarded();
            self.lower_fifo_roots(&roots);
        }
        self.shell
            .windows
            .iter()
            .filter(|window| hidden.contains(&window.id))
            .any(|window| window.surface_trees().any(|surface| awaits_frame(&surface)))
            .then_some(self.pacing.hidden_told + HIDDEN_PACE)
    }

    pub(crate) fn tell_unseen(&mut self) -> Option<Instant> {
        let first = self.shell.outputs.first()?.clone();
        let roots = self.client_roots();
        let now = Instant::now();
        if now >= self.pacing.hidden_told + HIDDEN_PACE {
            self.pacing.hidden_told = now;
            let time = clock::now();
            for (root, home) in &roots {
                let output = home.as_ref().unwrap_or(&first);
                let mut feedback = Presented::new(output);
                crate::scene::frame_done(root, time);
                feedback.take(root);
                feedback.discarded();
            }
            let surfaces: Vec<WlSurface> = roots.iter().map(|(root, _)| root.clone()).collect();
            self.lower_fifo_roots(&surfaces);
        }
        roots
            .iter()
            .any(|(root, _)| awaits_frame(root))
            .then_some(self.pacing.hidden_told + HIDDEN_PACE)
    }

    fn client_roots(&self) -> Vec<(WlSurface, Option<Output>)> {
        self.client_roots_excluding(&[])
    }

    fn client_roots_excluding(&self, excluded: &[WindowId]) -> Vec<(WlSurface, Option<Output>)> {
        let mut roots: Vec<(WlSurface, Option<Output>)> = self
            .shell
            .windows
            .iter()
            .filter(|window| !excluded.contains(&window.id))
            .map(|window| (window.wl_surface().clone(), self.home_of(window)))
            .collect();
        for output in &self.shell.outputs {
            roots.extend(
                map_of(output)
                    .layers()
                    .map(|layer| (layer.wl_surface().clone(), Some(output.clone()))),
            );
            roots.extend(
                self.shell
                    .locked
                    .as_ref()
                    .and_then(|locked| locked.surface_on(output))
                    .map(|surface| (surface.clone(), Some(output.clone()))),
            );
        }
        roots.extend(
            self.shell
                .drag_icon
                .as_ref()
                .map(|icon| (icon.surface.clone(), None)),
        );
        if let crate::cursor::CursorImage::Surface(surface) = &self.shell.cursor.status {
            roots.push((surface.clone(), None));
        }
        roots.extend(
            self.shell
                .text_input
                .popups()
                .iter()
                .map(|popup| (popup.surface.clone(), None)),
        );
        let popups: Vec<(WlSurface, Option<Output>)> = roots
            .iter()
            .flat_map(|(root, output)| {
                crate::xdg::popups_of(root)
                    .into_iter()
                    .map(move |(popup, _)| (popup.wl_surface().clone(), output.clone()))
            })
            .collect();
        roots.extend(popups);
        roots
    }
}

fn pending_counter(surface: &WlSurface) -> Arc<AtomicUsize> {
    with_states(surface, |states| {
        states.data_map.insert_if_missing(PendingTimed::default);
        Arc::clone(
            &states
                .data_map
                .get::<PendingTimed>()
                .expect("surface pending timed counter")
                .0,
        )
    })
}

fn clamp_due(due: Duration, now: Duration) -> Option<(Duration, Duration)> {
    let left = due.checked_sub(now).filter(|left| !left.is_zero())?;
    let clamped = left.min(MAX_TIMED_HORIZON);
    Some((now.saturating_add(clamped), clamped))
}

fn accept_timed<T>(
    entries: &mut Vec<T>,
    surface_pending: usize,
    is_alive: impl Fn(&T) -> bool,
    mut on_prune: impl FnMut(&T),
) -> bool {
    if surface_pending >= MAX_TIMED_PER_SURFACE {
        return false;
    }
    if entries.len() >= MAX_TIMED_TOTAL {
        entries.retain(|entry| {
            let alive = is_alive(entry);
            if !alive {
                on_prune(entry);
            }
            alive
        });
        if entries.len() >= MAX_TIMED_TOTAL {
            return false;
        }
    }
    true
}

fn awaits_frame(surface: &WlSurface) -> bool {
    let mut waits = false;
    with_surface_tree_downward(
        surface,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            waits |= !states
                .cached_state
                .get::<SurfaceAttributes>()
                .current()
                .frame_callbacks
                .is_empty()
                || presentation::asked(states)
                || fifo::raised(states);
        },
        |_, _, ()| true,
    );
    waits
}

fn surface_output(
    surface: &WlSurface,
    roots: &[(WlSurface, Option<Output>)],
    first: Option<&Output>,
) -> Option<Output> {
    let root = root_of(surface);
    roots
        .iter()
        .find(|(seen, _)| *seen == root)
        .and_then(|(_, output)| output.clone())
        .or_else(|| first.cloned())
}

fn is_due(due: Duration, clock: Duration, now: Instant, target: Option<RefreshTarget>) -> bool {
    let shown = match target {
        Some(target) if target.variable => now
            .checked_add(target.lead_ahead)
            .map_or(target.shown, |lead_at| target.shown.max(lead_at)),
        Some(target) => target.shown,
        None => now,
    };
    clock.saturating_add(shown.saturating_duration_since(now)) >= due
}

fn vrr_not_before(
    due: Duration,
    clock: Duration,
    instant: Instant,
    target: Option<RefreshTarget>,
) -> Option<Instant> {
    target.filter(|target| target.variable)?;
    let ahead = due.checked_sub(clock).filter(|left| !left.is_zero())?;
    instant.checked_add(ahead)
}

fn merge_not_before(entries: &mut Vec<(Output, Instant)>, output: Output, due_at: Instant) {
    if let Some((_, existing)) = entries.iter_mut().find(|(seen, _)| *seen == output) {
        *existing = (*existing).max(due_at);
    } else {
        entries.push((output, due_at));
    }
}

fn wake_for(left: Duration, now: Instant, target: Option<RefreshTarget>) -> Option<Instant> {
    let due_at = now.checked_add(left)?;
    let Some(target) = target else {
        return Some(due_at);
    };
    if target.shown >= due_at {
        return Some(now);
    }
    if target.variable {
        return Some(
            due_at
                .checked_sub(target.lead_ahead)
                .unwrap_or(now)
                .max(now),
        );
    }
    if target.period.is_zero() {
        return Some(due_at);
    }
    let period_ns = target.period.as_nanos();
    let steps = due_at
        .saturating_duration_since(target.shown)
        .as_nanos()
        .div_ceil(period_ns);
    let offset = u64::try_from(steps.checked_mul(period_ns)?)
        .ok()
        .map(Duration::from_nanos)?;
    let refresh_at = target.shown.checked_add(offset)?;
    let draw_at = refresh_at.checked_sub(target.lead_ahead).unwrap_or(now);
    let prev = refresh_at.checked_sub(target.period).unwrap_or(now);
    let switch_at = prev
        .checked_sub(target.lead_least)
        .and_then(|at| at.checked_add(Duration::from_nanos(1)))
        .unwrap_or(now);
    Some(draw_at.max(switch_at).max(now))
}

pub(crate) fn root_of(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

#[cfg(test)]
mod tests;
