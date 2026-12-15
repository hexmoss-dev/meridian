use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use meridian_desktop::StartupWindowMode;

use crate::{
    control::{Response, TrayItemUpdate},
    state::State,
    window::WindowId,
};

// Bounds pending autostart entries so repeated socket calls cannot grow memory
// or map-time scans unboundedly.
const MAX_PENDING_AUTOSTART: usize = 128;
// Matches the shell tray item limit so compositor tray tracking stays bounded.
const MAX_TRAY_ITEMS: usize = 64;
// Covers slow cold-boot apps mapping their first window while leaving later
// user-initiated launches unaffected.
const AUTOSTART_GRACE: Duration = Duration::from_secs(30);
// Gives session shell startup and slow tray toolkits time to register before
// falling back to normal minimized so no running app is left unreachable.
const DEFAULT_TRAY_GRACE: Duration = Duration::from_secs(15);
// Bounds `/proc/<pid>/stat` ancestry walks when user systemd scopes are absent.
const MAX_ANCESTORS: usize = 32;
// Caps identifier strings taken over the control socket.
pub(crate) const MAX_FIELD_BYTES: usize = 256;

#[derive(Debug, Clone)]
pub(crate) struct PendingEntry {
    pub mode: StartupWindowMode,
    pub app_id: String,
    pub wm_class: Option<String>,
    pub pid: Option<u32>,
    pub scope: Option<String>,
    pub expires: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayItem {
    key: String,
    pid: Option<u32>,
    app_id: Option<String>,
    scope: Option<String>,
}

#[derive(Debug)]
struct HiddenWindow {
    window: WindowId,
    entry_app_id: String,
    wm_class: Option<String>,
    pid: Option<u32>,
    scope: Option<String>,
    fallback_timer: Option<RegistrationToken>,
}

#[derive(Debug)]
pub struct Autostart {
    pending: VecDeque<PendingEntry>,
    tray: Vec<TrayItem>,
    hidden: Vec<HiddenWindow>,
    tray_grace: Duration,
}

impl Default for Autostart {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Autostart {
    #[must_use]
    pub fn new(tray_grace: Option<Duration>) -> Self {
        Self {
            pending: VecDeque::new(),
            tray: Vec::new(),
            hidden: Vec::new(),
            tray_grace: tray_grace.unwrap_or(DEFAULT_TRAY_GRACE),
        }
    }

    fn prune_expired(&mut self, now: Instant) {
        self.pending.retain(|entry| entry.expires > now);
    }

    fn register(&mut self, entry: PendingEntry, now: Instant) {
        self.prune_expired(now);
        if self.pending.len() >= MAX_PENDING_AUTOSTART {
            self.pending.pop_front();
        }
        self.pending.push_back(entry);
    }

    fn attach(&mut self, app_id: &str, pid: Option<u32>, scope: Option<String>, now: Instant) {
        self.prune_expired(now);
        if let Some(entry) = self
            .pending
            .iter_mut()
            .rev()
            .find(|entry| entry.pid.is_none() && same_id(&entry.app_id, app_id))
        {
            entry.pid = pid;
            entry.scope = scope;
            return;
        }
        if let Some(hidden) = self.hidden.iter_mut().rev().find(|hidden| {
            (hidden.pid.is_none() || hidden.scope.is_none())
                && same_id(&hidden.entry_app_id, app_id)
        }) {
            if hidden.pid.is_none() {
                hidden.pid = pid;
            }
            if hidden.scope.is_none() {
                hidden.scope = scope;
            }
        }
    }

    fn cancel_pending(&mut self, app_id: &str, now: Instant) {
        self.prune_expired(now);
        self.pending.retain(|entry| {
            !matches_name(&entry.app_id, app_id)
                && !entry
                    .wm_class
                    .as_deref()
                    .is_some_and(|class| matches_name(class, app_id))
        });
    }

    fn take_match(
        &mut self,
        win_app_id: &str,
        win_pid: Option<u32>,
        win_scope: Option<&str>,
        now: Instant,
    ) -> Option<PendingEntry> {
        self.prune_expired(now);
        let at = self
            .pending
            .iter()
            .position(|entry| entry_matches_window(entry, win_app_id, win_pid, win_scope))?;
        self.pending.remove(at)
    }

    fn upsert_tray(&mut self, item: TrayItem) {
        if let Some(existing) = self.tray.iter_mut().find(|kept| kept.key == item.key) {
            *existing = item;
            return;
        }
        if self.tray.len() >= MAX_TRAY_ITEMS {
            return;
        }
        self.tray.push(item);
    }

    fn remove_tray(&mut self, key: &str) {
        self.tray.retain(|item| item.key != key);
    }

    fn clear_tray(&mut self) {
        self.tray.clear();
    }

    fn has_matching_tray(&self, hidden: &HiddenWindow, win_app_id: &str) -> bool {
        self.tray
            .iter()
            .any(|item| tray_matches_hidden(item, hidden, win_app_id))
    }
}

impl State {
    pub(crate) fn register_autostart_background(
        &mut self,
        mode: StartupWindowMode,
        app_id: String,
        wm_class: Option<String>,
        pid: Option<u32>,
        scope: Option<String>,
    ) -> Response {
        if mode == StartupWindowMode::Normal || app_id.is_empty() {
            return Response::Done;
        }
        let now = Instant::now();
        self.autostart.register(
            PendingEntry {
                mode,
                app_id,
                wm_class,
                pid,
                scope,
                expires: now + AUTOSTART_GRACE,
            },
            now,
        );
        Response::Done
    }

    pub(crate) fn attach_autostart_background(
        &mut self,
        app_id: &str,
        pid: Option<u32>,
        scope: Option<String>,
    ) -> Response {
        self.autostart.attach(app_id, pid, scope, Instant::now());
        self.reconcile_hidden_windows(false);
        Response::Done
    }

    pub(crate) fn tray_item_update(&mut self, update: TrayItemUpdate) -> Response {
        let removed = match update {
            TrayItemUpdate::Add {
                key,
                pid,
                app_id,
                scope,
            } => {
                self.autostart.upsert_tray(TrayItem {
                    key,
                    pid,
                    app_id,
                    scope,
                });
                false
            }
            TrayItemUpdate::Remove(key) => {
                self.autostart.remove_tray(&key);
                true
            }
            TrayItemUpdate::Clear => {
                self.autostart.clear_tray();
                true
            }
        };
        self.reconcile_hidden_windows(removed);
        Response::Done
    }

    pub(crate) fn reveal_autostart_app(&mut self, app_id: &str) -> Response {
        Response::Revealed(self.autostart_activated_app(app_id))
    }

    pub(crate) fn autostart_activated_app(&mut self, app_id: &str) -> bool {
        if app_id.is_empty() {
            return false;
        }
        self.autostart.cancel_pending(app_id, Instant::now());
        let target = self
            .autostart
            .hidden
            .iter()
            .find(|hidden| self.hidden_matches_app(hidden, app_id))
            .map(|hidden| hidden.window);
        let Some(id) = target else {
            return false;
        };
        self.activate_window(id);
        true
    }

    pub(crate) fn take_autostart_on_map(&mut self, id: WindowId) -> Option<StartupWindowMode> {
        let win_app_id = self.shell.window(id)?.app_id();
        let win_pid = self
            .shell
            .window(id)
            .and_then(|window| self.app_pid(window))
            .and_then(|pid| u32::try_from(pid).ok());
        let win_scope = win_pid.and_then(meridian_desktop::access::scope_unit);
        let matched = self.autostart.take_match(
            &win_app_id,
            win_pid,
            win_scope.as_deref(),
            Instant::now(),
        )?;
        let mode = matched.mode;
        if mode == StartupWindowMode::Hidden {
            self.track_hidden_window(id, matched, win_pid, win_scope, &win_app_id);
        }
        Some(mode)
    }

    fn track_hidden_window(
        &mut self,
        id: WindowId,
        matched: PendingEntry,
        win_pid: Option<u32>,
        win_scope: Option<String>,
        win_app_id: &str,
    ) {
        self.forget_hidden_window(id);
        let mut hidden = HiddenWindow {
            window: id,
            entry_app_id: matched.app_id,
            wm_class: matched.wm_class,
            pid: win_pid.or(matched.pid),
            scope: win_scope.or(matched.scope),
            fallback_timer: None,
        };
        if !self.autostart.has_matching_tray(&hidden, win_app_id) {
            let grace = self.autostart.tray_grace;
            hidden.fallback_timer = self
                .loop_handle
                .insert_source(Timer::from_duration(grace), move |_, (), state| {
                    state.tray_grace_expired(id);
                    TimeoutAction::Drop
                })
                .ok();
        }
        self.autostart.hidden.push(hidden);
    }

    pub(crate) fn forget_hidden_window(&mut self, id: WindowId) {
        let mut removed = Vec::new();
        self.autostart.hidden.retain_mut(|hidden| {
            if hidden.window == id {
                if let Some(token) = hidden.fallback_timer.take() {
                    removed.push(token);
                }
                false
            } else {
                true
            }
        });
        for token in removed {
            self.loop_handle.remove(token);
        }
        if let Some(window) = self.shell.window_mut(id) {
            window.tray_hidden = false;
        }
    }

    fn tray_grace_expired(&mut self, id: WindowId) {
        let Some(at) = self
            .autostart
            .hidden
            .iter()
            .position(|hidden| hidden.window == id)
        else {
            return;
        };
        self.autostart.hidden[at].fallback_timer = None;
        let win_app_id = self
            .shell
            .window(id)
            .map(crate::window::Window::app_id)
            .unwrap_or_default();
        if self
            .autostart
            .has_matching_tray(&self.autostart.hidden[at], &win_app_id)
        {
            return;
        }
        self.autostart.hidden.remove(at);
        self.fallback_hidden_to_minimized(id);
    }

    fn reconcile_hidden_windows(&mut self, fallback_missing: bool) {
        let mut timers_to_cancel = Vec::new();
        let mut fallbacks = Vec::new();
        let mut index = 0;
        while index < self.autostart.hidden.len() {
            let id = self.autostart.hidden[index].window;
            let win_app_id = self
                .shell
                .window(id)
                .map(crate::window::Window::app_id)
                .unwrap_or_default();
            let has_tray = self
                .autostart
                .has_matching_tray(&self.autostart.hidden[index], &win_app_id);
            if has_tray {
                if let Some(token) = self.autostart.hidden[index].fallback_timer.take() {
                    timers_to_cancel.push(token);
                }
                index += 1;
            } else if fallback_missing && self.autostart.hidden[index].fallback_timer.is_none() {
                self.autostart.hidden.remove(index);
                fallbacks.push(id);
            } else {
                index += 1;
            }
        }
        for token in timers_to_cancel {
            self.loop_handle.remove(token);
        }
        for id in fallbacks {
            self.fallback_hidden_to_minimized(id);
        }
    }

    fn fallback_hidden_to_minimized(&mut self, id: WindowId) {
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        if !window.tray_hidden {
            return;
        }
        window.tray_hidden = false;
        self.queue_frame();
    }

    fn hidden_matches_app(&self, hidden: &HiddenWindow, app_id: &str) -> bool {
        if matches_name(&hidden.entry_app_id, app_id)
            || hidden
                .wm_class
                .as_deref()
                .is_some_and(|class| matches_name(class, app_id))
        {
            return true;
        }
        self.shell
            .window(hidden.window)
            .is_some_and(|window| matches_name(&window.app_id(), app_id))
    }
}

fn entry_matches_window(
    entry: &PendingEntry,
    win_app_id: &str,
    win_pid: Option<u32>,
    win_scope: Option<&str>,
) -> bool {
    if let (Some(entry_scope), Some(win_scope)) = (entry.scope.as_deref(), win_scope)
        && entry_scope == win_scope
    {
        return true;
    }
    if let Some(win_scope) = win_scope
        && scope_matches_app_id(win_scope, &entry.app_id)
    {
        return true;
    }
    if let (Some(entry_pid), Some(win_pid)) = (entry.pid, win_pid)
        && (entry_pid == win_pid || is_descendant(win_pid, entry_pid))
    {
        return true;
    }
    if matches_name(win_app_id, &entry.app_id) {
        return true;
    }
    entry
        .wm_class
        .as_deref()
        .is_some_and(|class| matches_name(win_app_id, class))
}

fn tray_matches_hidden(tray: &TrayItem, hidden: &HiddenWindow, win_app_id: &str) -> bool {
    if let (Some(tray_scope), Some(hidden_scope)) = (tray.scope.as_deref(), hidden.scope.as_deref())
        && tray_scope == hidden_scope
    {
        return true;
    }
    if let Some(tray_scope) = tray.scope.as_deref()
        && scope_matches_app_id(tray_scope, &hidden.entry_app_id)
    {
        return true;
    }
    if let (Some(tray_pid), Some(hidden_pid)) = (tray.pid, hidden.pid)
        && (tray_pid == hidden_pid
            || is_descendant(tray_pid, hidden_pid)
            || is_descendant(hidden_pid, tray_pid))
    {
        return true;
    }
    let Some(tray_app) = tray.app_id.as_deref() else {
        return false;
    };
    matches_name(&hidden.entry_app_id, tray_app)
        || matches_name(win_app_id, tray_app)
        || hidden
            .wm_class
            .as_deref()
            .is_some_and(|class| matches_name(class, tray_app))
}

fn scope_matches_app_id(scope: &str, app_id: &str) -> bool {
    if app_id.is_empty() {
        return false;
    }
    let meridian_prefix = format!(
        "app-meridian-{}-",
        meridian_desktop::system::unit_escape(app_id)
    );
    if scope.starts_with(&meridian_prefix) {
        return true;
    }
    let flatpak_prefix = format!("app-flatpak-{app_id}-");
    scope.starts_with(&flatpak_prefix)
}

fn same_id(left: &str, right: &str) -> bool {
    !left.is_empty() && left.eq_ignore_ascii_case(right)
}

fn matches_name(left: &str, right: &str) -> bool {
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let left_last = left.rsplit('.').next().unwrap_or(left);
    let right_last = right.rsplit('.').next().unwrap_or(right);
    left.eq_ignore_ascii_case(right)
        || left_last.eq_ignore_ascii_case(right)
        || left.eq_ignore_ascii_case(right_last)
}

fn is_descendant(pid: u32, ancestor: u32) -> bool {
    let mut current = pid;
    for _ in 0..MAX_ANCESTORS {
        let Some(parent) = parent_pid(current) else {
            return false;
        };
        if parent == ancestor {
            return true;
        }
        if parent <= 1 || parent == current {
            return false;
        }
        current = parent;
    }
    false
}

fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(mode: StartupWindowMode, app_id: &str, scope: Option<&str>) -> PendingEntry {
        PendingEntry {
            mode,
            app_id: app_id.to_owned(),
            wm_class: None,
            pid: None,
            scope: scope.map(str::to_owned),
            expires: Instant::now() + AUTOSTART_GRACE,
        }
    }

    #[test]
    fn matching_prefers_scope_and_respects_expiration_and_bounds() {
        let mut autostart = Autostart::default();
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        autostart.register(
            PendingEntry {
                mode: StartupWindowMode::Minimized,
                app_id: "org.example.Expired".to_owned(),
                wm_class: None,
                pid: None,
                scope: None,
                expires: now,
            },
            now,
        );
        assert!(
            autostart
                .take_match("org.example.Expired", None, None, later)
                .is_none()
        );

        for index in 0..(MAX_PENDING_AUTOSTART + 8) {
            autostart.register(
                pending(
                    StartupWindowMode::Minimized,
                    &format!("org.example.App{index}"),
                    None,
                ),
                now,
            );
        }
        assert_eq!(autostart.pending.len(), MAX_PENDING_AUTOSTART);

        autostart.register(
            pending(
                StartupWindowMode::Hidden,
                "org.example.Chat",
                Some("app-meridian-org.example.Chat-99-1.scope"),
            ),
            now,
        );
        let matched = autostart
            .take_match(
                "unrelated-window-id",
                None,
                Some("app-meridian-org.example.Chat-99-1.scope"),
                now,
            )
            .expect("exact scope matches");
        assert_eq!(matched.mode, StartupWindowMode::Hidden);
        assert!(
            autostart
                .take_match(
                    "org.example.Chat",
                    None,
                    Some("app-meridian-org.example.Chat-99-1.scope"),
                    now
                )
                .is_none(),
            "match is one-shot"
        );
    }

    #[test]
    fn tray_matching_handles_scope_pid_and_app_name() {
        let mut autostart = Autostart::default();
        let hidden = HiddenWindow {
            window: WindowId(1),
            entry_app_id: "org.example.Sync".to_owned(),
            wm_class: Some("SyncClient".to_owned()),
            pid: Some(4200),
            scope: Some("app-flatpak-org.example.Sync-77.scope".to_owned()),
            fallback_timer: None,
        };
        assert!(!autostart.has_matching_tray(&hidden, "org.example.Sync"));

        autostart.upsert_tray(TrayItem {
            key: ":1.9/StatusNotifierItem".to_owned(),
            pid: Some(4200),
            app_id: Some("sync-bin".to_owned()),
            scope: None,
        });
        assert!(autostart.has_matching_tray(&hidden, "org.example.Sync"));

        autostart.remove_tray(":1.9/StatusNotifierItem");
        assert!(!autostart.has_matching_tray(&hidden, "org.example.Sync"));

        autostart.upsert_tray(TrayItem {
            key: ":1.10/StatusNotifierItem".to_owned(),
            pid: None,
            app_id: None,
            scope: Some("app-flatpak-org.example.Sync-77.scope".to_owned()),
        });
        assert!(autostart.has_matching_tray(&hidden, "different"));
    }

    #[test]
    fn tray_registry_respects_max_items_bound() {
        let mut autostart = Autostart::default();
        for index in 0..(MAX_TRAY_ITEMS + 10) {
            autostart.upsert_tray(TrayItem {
                key: format!(":1.{index}/item"),
                pid: None,
                app_id: Some(format!("app-{index}")),
                scope: None,
            });
        }
        assert_eq!(autostart.tray.len(), MAX_TRAY_ITEMS);
    }
}
