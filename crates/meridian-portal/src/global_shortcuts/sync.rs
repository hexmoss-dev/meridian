use std::{
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::{Arc, PoisonError},
    time::Duration,
};

use futures_util::StreamExt;
use meridian_config::{
    Store,
    groups::{self, AppShortcut},
};
use zbus::ObjectPath;

use super::{AppSession, Held, MAX_DENIED_APPS, NAME, Proposed, Shortcuts, desktop_conflict};
use crate::{
    options,
    portal::{Bus, OBJECT_PATH, Properties},
    protocols::shortcuts::meridian_shortcut_v1,
    wayland::{Sink, Wayland},
};

// Bounds waiting on the compositor wl_display.sync round-trip so a dropped
// Wayland connection cannot hold bind_turn forever.
pub(super) const SYNC_TIMEOUT: Duration = Duration::from_secs(5);
// Bounds untrusted D-Bus activation_token strings before forwarding to XDG_ACTIVATION_TOKEN.
const MAX_ACTIVATION_TOKEN_BYTES: usize = 256;
// Bounded retries handle the cross-process inotify race when the portal reads
// shortcuts.toml before the compositor drops a replaced desktop chord.
const REFUSED_RETRY_DELAYS: [Duration; 4] = [
    Duration::from_millis(25),
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
];

struct ShortcutsSyncGuard(Weak<Shortcuts>);

impl Drop for ShortcutsSyncGuard {
    fn drop(&mut self) {
        if let Some(shortcuts) = self.0.upgrade() {
            shortcuts.sync_running.set(false);
        }
    }
}

pub(super) fn release_keys(session: &AppSession, which: impl Fn(&str) -> bool) {
    let mut bound = session.bound.lock().unwrap_or_else(PoisonError::into_inner);
    let mut refused = session
        .refused
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for held in session.held.borrow_mut().iter_mut() {
        if !which(&held.id) {
            continue;
        }
        if let Some(shortcut) = held.shortcut.take() {
            shortcut.destroy();
        }
        bound.remove(&held.id);
        refused.remove(&held.id);
    }
}

pub(super) fn bind_keys(wayland: &Wayland, session: &AppSession, which: impl Fn(&str) -> bool) {
    for held in session.held.borrow_mut().iter_mut() {
        if !which(&held.id) || held.accelerator.is_empty() {
            continue;
        }
        let id = held.id.clone();
        let bound = Arc::clone(&session.bound);
        let refused = Arc::clone(&session.refused);
        let presses = session.presses.clone();
        held.shortcut = wayland.bind_shortcut(
            &held.accelerator,
            Sink::new(move |event| match event {
                meridian_shortcut_v1::Event::Bound => {
                    refused
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&id);
                    bound
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id.clone());
                }
                meridian_shortcut_v1::Event::Refused => {
                    bound
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&id);
                    refused
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id.clone());
                }
                meridian_shortcut_v1::Event::Pressed { time } => {
                    let _ = presses.unbounded_send((id.clone(), true, time));
                }
                meridian_shortcut_v1::Event::Released { time } => {
                    let _ = presses.unbounded_send((id.clone(), false, time));
                }
                _ => {}
            }),
        );
    }
}

pub(super) async fn wayland_sync(wayland: &Wayland) {
    let (sink, mut answered) = Sink::channel();
    wayland.sync(sink);
    answered.next().await;
}

pub(super) async fn take_keys(
    wayland: &Wayland,
    session: &AppSession,
    which: impl Fn(&str) -> bool,
) {
    // Destroy every changed shortcut before binding any replacement so swapping
    // a chord from a later entry to an earlier one never hits compositor Refused.
    release_keys(session, &which);
    bind_keys(wayland, session, &which);
    wayland_sync(wayland).await;
}

pub(super) async fn sync_kept_sessions(weak: Weak<Shortcuts>, bus: Bus, wayland: Rc<Wayland>) {
    let _guard = ShortcutsSyncGuard(weak.clone());
    loop {
        let Some(shortcuts) = weak.upgrade() else {
            return;
        };
        if !shortcuts.sync_dirty.replace(false) {
            return;
        }
        let Some(retry) = sync_once(&shortcuts, &bus, &wayland).await else {
            return;
        };
        if !retry.is_empty() && !retry_refused(&weak, &bus, &wayland, retry).await {
            return;
        }
    }
}

type RetryEntry = (Rc<AppSession>, Vec<(String, String)>);
type RetryList = Vec<RetryEntry>;

async fn rebind_sessions(wayland: &Wayland, batch: &[(Rc<AppSession>, Vec<String>)]) -> bool {
    for (session, ids) in batch {
        release_keys(session, |id| ids.iter().any(|item| item == id));
    }
    for (session, ids) in batch {
        bind_keys(wayland, session, |id| ids.iter().any(|item| item == id));
    }
    if meridian_loop::within(SYNC_TIMEOUT, wayland_sync(wayland))
        .await
        .is_none()
    {
        for (session, _) in batch {
            session.held.borrow_mut().clear();
        }
        wayland.flush();
        return false;
    }
    true
}

async fn sync_once(shortcuts: &Shortcuts, bus: &Bus, wayland: &Wayland) -> Option<RetryList> {
    let (kept, clipboard_history) = Shortcuts::read_kept().await;
    let mut sessions: Vec<Rc<AppSession>> = shortcuts.sessions.borrow().values().cloned().collect();
    sessions.sort_by(|a, b| a.path.cmp(&b.path));
    let mut guards = Vec::with_capacity(sessions.len());
    for session in &sessions {
        guards.push(session.bind_turn.lock().await);
    }
    let changed_sessions: Vec<(Rc<AppSession>, Vec<String>)> = sessions
        .iter()
        .filter(|session| shortcuts.is_active(session))
        .filter_map(|session| {
            let changed =
                sync_held_accelerators(&session.app_id, &mut session.held.borrow_mut(), &kept.apps);
            (!changed.is_empty()).then(|| (Rc::clone(session), changed))
        })
        .collect();
    if changed_sessions.is_empty() {
        return Some(Vec::new());
    }
    if !rebind_sessions(wayland, &changed_sessions).await {
        return None;
    }
    let mut retry = Vec::new();
    for (session, changed) in &changed_sessions {
        if !shortcuts.is_active(session) {
            continue;
        }
        emit_shortcuts_changed(bus, session);
        let pending = refused_retry_entries(session, changed, &kept, clipboard_history);
        if !pending.is_empty() {
            retry.push((Rc::clone(session), pending));
        }
    }
    drop(guards);
    Some(retry)
}

async fn retry_refused(
    weak: &Weak<Shortcuts>,
    bus: &Bus,
    wayland: &Wayland,
    mut pending: RetryList,
) -> bool {
    for delay in REFUSED_RETRY_DELAYS {
        meridian_loop::sleep(delay).await;
        let Some(shortcuts) = weak.upgrade() else {
            return false;
        };
        if shortcuts.sync_dirty.get() {
            return true;
        }
        let Some(remaining) = run_retry_step(&shortcuts, bus, wayland, &pending).await else {
            return false;
        };
        if remaining.is_empty() {
            return true;
        }
        pending = remaining;
    }
    true
}

async fn run_retry_step(
    shortcuts: &Shortcuts,
    bus: &Bus,
    wayland: &Wayland,
    pending: &[RetryEntry],
) -> Option<RetryList> {
    let mut guards = Vec::with_capacity(pending.len());
    for (session, _) in pending {
        guards.push(session.bind_turn.lock().await);
    }
    let active: RetryList = pending
        .iter()
        .filter(|(session, _)| shortcuts.is_active(session))
        .filter_map(|(session, entries)| {
            let matching: Vec<(String, String)> = {
                let held = session.held.borrow();
                entries
                    .iter()
                    .filter(|(id, accel)| {
                        held.iter()
                            .any(|item| item.id == *id && item.accelerator == *accel)
                    })
                    .cloned()
                    .collect()
            };
            (!matching.is_empty()).then(|| (Rc::clone(session), matching))
        })
        .collect();
    if active.is_empty() {
        return Some(Vec::new());
    }
    let batch: Vec<(Rc<AppSession>, Vec<String>)> = active
        .iter()
        .map(|(session, entries)| {
            (
                Rc::clone(session),
                entries.iter().map(|(id, _)| id.clone()).collect(),
            )
        })
        .collect();
    if !rebind_sessions(wayland, &batch).await {
        return None;
    }
    let still_refused = collect_remaining_refused(shortcuts, bus, active);
    drop(guards);
    Some(still_refused)
}

fn collect_remaining_refused(shortcuts: &Shortcuts, bus: &Bus, active: RetryList) -> RetryList {
    let mut still_refused = Vec::new();
    for (session, entries) in active {
        if !shortcuts.is_active(&session) {
            continue;
        }
        let bound = session
            .bound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let refused = session
            .refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if entries.iter().any(|(id, _)| bound.contains(id)) {
            emit_shortcuts_changed(bus, &session);
        }
        let left: Vec<(String, String)> = entries
            .into_iter()
            .filter(|(id, _)| refused.contains(id) && !bound.contains(id))
            .collect();
        if !left.is_empty() {
            still_refused.push((session, left));
        }
    }
    still_refused
}

fn emit_shortcuts_changed(bus: &Bus, session: &AppSession) {
    let path = ObjectPath::try_from(session.path.as_str()).expect("a session's path");
    bus.emit(
        OBJECT_PATH,
        NAME,
        "ShortcutsChanged",
        &(path, session.described()),
    );
}

pub(super) fn refused_retry_ids(
    held: &[Held],
    changed: &[String],
    refused: &HashSet<String>,
    kept: &groups::Shortcuts,
    clipboard_history: bool,
) -> Vec<(String, String)> {
    held.iter()
        .filter(|entry| {
            !entry.accelerator.is_empty()
                && changed.iter().any(|id| id == &entry.id)
                && refused.contains(&entry.id)
                && !desktop_conflict(&entry.accelerator, kept, clipboard_history)
        })
        .map(|entry| (entry.id.clone(), entry.accelerator.clone()))
        .collect()
}

fn refused_retry_entries(
    session: &AppSession,
    changed: &[String],
    kept: &groups::Shortcuts,
    clipboard_history: bool,
) -> Vec<(String, String)> {
    let refused = session
        .refused
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    refused_retry_ids(
        &session.held.borrow(),
        changed,
        &refused,
        kept,
        clipboard_history,
    )
}

pub(super) fn record_denied_app(denied: &mut Vec<String>, app_id: &str) -> bool {
    if app_id.is_empty()
        || denied.len() >= MAX_DENIED_APPS
        || denied.iter().any(|existing| existing == app_id)
    {
        return false;
    }
    denied.push(app_id.to_owned());
    true
}

pub(super) fn clear_denied_app(denied: &mut Vec<String>, app_id: &str) -> bool {
    if app_id.is_empty() {
        return false;
    }
    let before = denied.len();
    denied.retain(|existing| existing != app_id);
    denied.len() != before
}

pub(super) fn apply_saved_shortcuts(
    shortcuts: &mut groups::Shortcuts,
    app_id: &str,
    updates: &[AppShortcut],
) -> bool {
    let mut changed = clear_denied_app(&mut shortcuts.denied_apps, app_id);
    for entry in updates {
        if let Some(existing) = shortcuts
            .apps
            .iter_mut()
            .find(|existing| existing.app_id == entry.app_id && existing.id == entry.id)
        {
            if !entry.description.is_empty() && existing.description != entry.description {
                existing.description.clone_from(&entry.description);
                changed = true;
            }
        } else {
            shortcuts.apps.push(entry.clone());
            changed = true;
        }
    }
    changed
}

pub(super) fn apply_kept_descriptions(
    apps: &mut [AppShortcut],
    app_id: &str,
    updates: &HashMap<String, String>,
) -> bool {
    let mut changed = false;
    for existing in apps.iter_mut().filter(|entry| entry.app_id == app_id) {
        if let Some(description) = updates.get(&existing.id)
            && !description.is_empty()
            && existing.description != *description
        {
            existing.description.clone_from(description);
            changed = true;
        }
    }
    changed
}

pub(super) async fn save_allowed(app_id: &str, proposed: &[Proposed]) {
    let app_id = app_id.to_owned();
    let allowed: Vec<AppShortcut> = proposed
        .iter()
        .map(|entry| AppShortcut {
            app_id: app_id.clone(),
            id: entry.id.clone(),
            description: entry.description.clone(),
            accelerator: entry.accelerator.clone(),
        })
        .collect();
    let kept = meridian_loop::off_thread(move || {
        Store::desktop().update(|shortcuts: &mut groups::Shortcuts| {
            apply_saved_shortcuts(shortcuts, &app_id, &allowed);
        })
    })
    .await;
    match kept {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("cannot keep the shortcuts allowed: {error}"),
        Err(_) => tracing::warn!("saving allowed shortcuts panicked"),
    }
}

pub(super) async fn save_denied(app_id: &str) {
    if app_id.is_empty() {
        return;
    }
    let app_id = app_id.to_owned();
    let saved = meridian_loop::off_thread(move || {
        Store::desktop().update(|shortcuts: &mut groups::Shortcuts| {
            record_denied_app(&mut shortcuts.denied_apps, &app_id);
        })
    })
    .await;
    match saved {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("cannot keep declined global shortcuts app: {error}"),
        Err(_) => tracing::warn!("saving declined global shortcuts app panicked"),
    }
}

pub(super) async fn sync_kept_descriptions(app_id: &str, updates: HashMap<String, String>) {
    if updates.is_empty() {
        return;
    }
    let app_id = app_id.to_owned();
    let saved = meridian_loop::off_thread(move || {
        Store::desktop().update(|shortcuts: &mut groups::Shortcuts| {
            apply_kept_descriptions(&mut shortcuts.apps, &app_id, &updates);
        })
    })
    .await;
    match saved {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("cannot update shortcut descriptions: {error}"),
        Err(_) => tracing::warn!("updating shortcut descriptions panicked"),
    }
}

pub(super) fn sync_held_accelerators(
    app_id: &str,
    held: &mut [Held],
    kept: &[AppShortcut],
) -> Vec<String> {
    let mut changed = Vec::new();
    for entry in held {
        let next = kept
            .iter()
            .find(|kept| kept.app_id == app_id && kept.id == entry.id)
            .map_or("", |kept| kept.accelerator.as_str());
        if next != entry.accelerator {
            entry.accelerator = next.to_owned();
            changed.push(entry.id.clone());
        }
    }
    changed
}

pub(super) fn activation_token(options: &Properties) -> Option<String> {
    let token = options::text(options, "activation_token");
    if token.is_empty()
        || token.len() > MAX_ACTIVATION_TOKEN_BYTES
        || token.chars().any(char::is_control)
    {
        return None;
    }
    Some(token)
}

pub(super) fn settings_command(token: Option<&str>) -> std::process::Command {
    let mut command = std::process::Command::new("meridian-settings");
    command.arg("shortcuts");
    for name in meridian_watchdog::VARIABLES {
        command.env_remove(name);
    }
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    } else {
        command.env_remove("XDG_ACTIVATION_TOKEN");
    }
    meridian_loop::unblock_signals(&mut command);
    command
}

pub(super) fn open_settings(token: Option<&str>) {
    let command = settings_command(token);
    if let Err(error) = async_process::Command::from(command).spawn() {
        tracing::warn!("cannot open Settings at the shortcuts: {error}");
    }
}
