//! Compositor-side app-startup progress cursor lifecycle.
//!
//! Tracks pending user-initiated app launches (from `xdg_activation_v1` tokens
//! and compositor `spawner` calls) with a short grace delay so fast apps never
//! flash a spinner, a single calloop timer for grace/expiry transitions (zero
//! polling), pidfd early-exit watches for spawned processes, and non-clobbering
//! suppression during interactive pointer grabs or session lock.

use std::{
    collections::VecDeque,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, channel,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};

use crate::{seat::pointer::PointerGrab, state::State, window::WindowId};

/// Grace period before showing [`CursorIcon::Progress`](super::CursorIcon::Progress)
/// so fast-mapping apps never flash a spinner.
pub(crate) const STARTUP_GRACE: Duration = Duration::from_millis(120);
/// Upper bound on how long a single pending launch may keep the progress cursor
/// active if no matching window maps and the process stays alive.
pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(8);
// Caps concurrent tracked launches so repeated requests cannot grow memory or
// scan time unboundedly.
const MAX_PENDING_LAUNCHES: usize = 32;

/// Unique identifier for a tracked pending app launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LaunchId(u64);

/// Asynchronous lifecycle reports sent from spawner worker threads back onto
/// the compositor event loop.
#[derive(Debug)]
pub(crate) enum LaunchEvent {
    Named { id: LaunchId, app_id: String },
    Started { id: LaunchId, ended: OwnedFd },
    Failed { id: LaunchId },
}

#[derive(Debug)]
struct PendingLaunch {
    id: LaunchId,
    token: Option<String>,
    app_id: Option<String>,
    show_at: Instant,
    expires_at: Instant,
    exit_watch: Option<RegistrationToken>,
}

/// Bounded queue of in-flight app launches driving the startup progress cursor.
#[derive(Debug, Default)]
pub struct StartupLaunches {
    next_id: u64,
    pending: VecDeque<PendingLaunch>,
    timer: Option<(Instant, RegistrationToken)>,
    events: Option<channel::Sender<LaunchEvent>>,
}

impl StartupLaunches {
    pub(crate) fn attach(handle: &LoopHandle<'static, State>) -> anyhow::Result<Self> {
        let (tx, rx) = channel::channel();
        handle
            .insert_source(rx, |event, (), state: &mut State| {
                if let channel::Event::Msg(launch_event) = event {
                    state.handle_launch_event(launch_event);
                }
            })
            .map_err(|error| anyhow::anyhow!("listening for startup launches: {error}"))?;
        Ok(Self {
            events: Some(tx),
            ..Self::default()
        })
    }

    pub(crate) fn events_sender(&self) -> Option<channel::Sender<LaunchEvent>> {
        self.events.clone()
    }

    pub(crate) fn begin(
        &mut self,
        token: Option<String>,
        app_id: Option<String>,
        now: Instant,
    ) -> (LaunchId, Vec<RegistrationToken>) {
        let mut stale = self.prune_expired(now);
        if self.pending.len() >= MAX_PENDING_LAUNCHES
            && let Some(evicted) = self.pending.pop_front()
            && let Some(watch) = evicted.exit_watch
        {
            stale.push(watch);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = LaunchId(self.next_id);
        let app_id = app_id.filter(|name| !name.is_empty());
        self.pending.push_back(PendingLaunch {
            id,
            token: token.filter(|name| !name.is_empty()),
            app_id,
            show_at: now + STARTUP_GRACE,
            expires_at: now + STARTUP_TIMEOUT,
            exit_watch: None,
        });
        (id, stale)
    }

    pub(crate) fn contains(&self, id: LaunchId) -> bool {
        self.pending.iter().any(|entry| entry.id == id)
    }

    pub(crate) fn set_app_id(&mut self, id: LaunchId, app_id: String) {
        if app_id.is_empty() {
            return;
        }
        if let Some(entry) = self.pending.iter_mut().find(|entry| entry.id == id) {
            entry.app_id = Some(app_id);
        }
    }

    pub(crate) fn set_exit_watch(
        &mut self,
        id: LaunchId,
        watch: RegistrationToken,
    ) -> Option<RegistrationToken> {
        let Some(entry) = self.pending.iter_mut().find(|entry| entry.id == id) else {
            return Some(watch);
        };
        entry.exit_watch.replace(watch)
    }

    pub(crate) fn complete_by_token(
        &mut self,
        token: &str,
        now: Instant,
    ) -> Vec<RegistrationToken> {
        let mut removed = self.prune_expired(now);
        if token.is_empty() {
            return removed;
        }
        if let Some(index) = self
            .pending
            .iter()
            .position(|entry| entry.token.as_deref() == Some(token))
            && let Some(entry) = self.pending.remove(index)
            && let Some(watch) = entry.exit_watch
        {
            removed.push(watch);
        }
        removed
    }

    pub(crate) fn complete_by_id(
        &mut self,
        id: LaunchId,
        remove_own_watch: bool,
        now: Instant,
    ) -> Vec<RegistrationToken> {
        let mut removed = self.prune_expired(now);
        if let Some(index) = self.pending.iter().position(|entry| entry.id == id)
            && let Some(entry) = self.pending.remove(index)
            && remove_own_watch
            && let Some(watch) = entry.exit_watch
        {
            removed.push(watch);
        }
        removed
    }

    pub(crate) fn complete_on_map(
        &mut self,
        window_app_id: &str,
        now: Instant,
    ) -> Vec<RegistrationToken> {
        let mut removed = self.prune_expired(now);
        let matched = (!window_app_id.is_empty())
            .then(|| {
                self.pending.iter().position(|entry| {
                    entry
                        .app_id
                        .as_deref()
                        .is_some_and(|wanted| crate::autostart::matches_name(window_app_id, wanted))
                })
            })
            .flatten()
            .or_else(|| self.pending.iter().position(|entry| entry.token.is_none()))
            .or_else(|| self.pending.iter().position(|entry| entry.app_id.is_none()));
        if let Some(index) = matched
            && let Some(entry) = self.pending.remove(index)
            && let Some(watch) = entry.exit_watch
        {
            removed.push(watch);
        }
        removed
    }

    pub(crate) fn prune_expired(&mut self, now: Instant) -> Vec<RegistrationToken> {
        let mut removed = Vec::new();
        let mut kept = VecDeque::with_capacity(self.pending.len());
        while let Some(entry) = self.pending.pop_front() {
            if entry.expires_at <= now {
                if let Some(watch) = entry.exit_watch {
                    removed.push(watch);
                }
            } else {
                kept.push_back(entry);
            }
        }
        self.pending = kept;
        removed
    }

    pub(crate) fn should_show(&self, now: Instant) -> bool {
        self.pending
            .iter()
            .any(|entry| now >= entry.show_at && now < entry.expires_at)
    }

    pub(crate) fn next_deadline(&self, now: Instant) -> Option<Instant> {
        if self.should_show(now) {
            self.pending
                .iter()
                .filter(|entry| entry.expires_at > now)
                .map(|entry| entry.expires_at)
                .min()
        } else {
            self.pending
                .iter()
                .filter(|entry| entry.expires_at > now)
                .map(|entry| entry.show_at)
                .min()
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn timer_deadline(&self) -> Option<Instant> {
        self.timer.map(|(deadline, _)| deadline)
    }
}

impl State {
    pub(crate) fn begin_activation_launch(
        &mut self,
        token: String,
        app_id: Option<String>,
        now: Instant,
    ) -> LaunchId {
        let (id, stale) = self.runtime.startup_cursor.begin(Some(token), app_id, now);
        self.remove_startup_watches(stale);
        self.sync_startup_cursor(now);
        id
    }

    pub(crate) fn begin_spawner_launch(
        &mut self,
        app_id: Option<String>,
        now: Instant,
    ) -> LaunchId {
        let (id, stale) = self.runtime.startup_cursor.begin(None, app_id, now);
        self.remove_startup_watches(stale);
        self.sync_startup_cursor(now);
        id
    }

    pub(crate) fn complete_activation_launch(&mut self, token: &str, now: Instant) {
        let stale = self.runtime.startup_cursor.complete_by_token(token, now);
        self.remove_startup_watches(stale);
        self.sync_startup_cursor(now);
    }

    pub(crate) fn complete_startup_launch_on_map(&mut self, id: WindowId, now: Instant) {
        let window_app_id = self
            .shell
            .window(id)
            .map(crate::window::Window::app_id)
            .unwrap_or_default();
        let stale = self
            .runtime
            .startup_cursor
            .complete_on_map(&window_app_id, now);
        self.remove_startup_watches(stale);
        self.sync_startup_cursor(now);
    }

    pub(crate) fn complete_startup_launch_by_id(&mut self, id: LaunchId, now: Instant) {
        let stale = self.runtime.startup_cursor.complete_by_id(id, true, now);
        self.remove_startup_watches(stale);
        self.sync_startup_cursor(now);
    }

    pub(crate) fn startup_cursor_suppressed(&self) -> bool {
        self.locked()
            || self.shell.drag_icon.is_some()
            || self.overview_pressed()
            || matches!(
                self.seat.pointer.grab(),
                Some(
                    PointerGrab::Move(_)
                        | PointerGrab::Resize(_)
                        | PointerGrab::Pick(_)
                        | PointerGrab::Drag(_)
                )
            )
    }

    pub(crate) fn sync_startup_cursor(&mut self, now: Instant) {
        let stale = self.runtime.startup_cursor.prune_expired(now);
        self.remove_startup_watches(stale);
        let active =
            !self.startup_cursor_suppressed() && self.runtime.startup_cursor.should_show(now);
        if self.shell.cursor.set_startup(active) {
            self.queue_frame();
        }
        self.reschedule_startup_cursor_timer(now);
    }

    fn handle_launch_event(&mut self, event: LaunchEvent) {
        let now = Instant::now();
        match event {
            LaunchEvent::Named { id, app_id } => self.runtime.startup_cursor.set_app_id(id, app_id),
            LaunchEvent::Failed { id } => self.complete_startup_launch_by_id(id, now),
            LaunchEvent::Started { id, ended } => self.attach_launch_exit_watch(id, ended),
        }
    }

    fn attach_launch_exit_watch(&mut self, id: LaunchId, ended: OwnedFd) {
        if !self.runtime.startup_cursor.contains(id) {
            return;
        }
        let source = Generic::new(ended, Interest::READ, Mode::OneShot);
        match self
            .loop_handle
            .insert_source(source, move |_, _, state: &mut State| {
                let now = Instant::now();
                let stale = state.runtime.startup_cursor.complete_by_id(id, false, now);
                state.remove_startup_watches(stale);
                state.sync_startup_cursor(now);
                Ok(PostAction::Remove)
            }) {
            Ok(token) => {
                if let Some(previous) = self.runtime.startup_cursor.set_exit_watch(id, token) {
                    self.loop_handle.remove(previous);
                }
            }
            Err(error) => tracing::warn!("cannot watch startup process exit: {error}"),
        }
    }

    fn on_startup_cursor_timer(&mut self, now: Instant) {
        self.runtime.startup_cursor.timer = None;
        self.sync_startup_cursor(now);
    }

    fn reschedule_startup_cursor_timer(&mut self, now: Instant) {
        let wanted = self.runtime.startup_cursor.next_deadline(now);
        if self.runtime.startup_cursor.timer.map(|(at, _)| at) == wanted {
            return;
        }
        if let Some((_, token)) = self.runtime.startup_cursor.timer.take() {
            self.loop_handle.remove(token);
        }
        let Some(deadline) = wanted else {
            return;
        };
        match self.loop_handle.insert_source(
            Timer::from_deadline(deadline),
            |_, (), state: &mut State| {
                state.on_startup_cursor_timer(Instant::now());
                TimeoutAction::Drop
            },
        ) {
            Ok(token) => self.runtime.startup_cursor.timer = Some((deadline, token)),
            Err(error) => tracing::warn!("cannot schedule startup cursor timer: {error}"),
        }
    }

    fn remove_startup_watches(&mut self, watches: Vec<RegistrationToken>) {
        for token in watches {
            self.loop_handle.remove(token);
        }
    }
}
