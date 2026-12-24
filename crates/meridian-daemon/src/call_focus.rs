//! Call audio focus: pauses playing MPRIS media players when a voice or video
//! call starts and resumes only the players Meridian paused once the call
//! settles (and after Bluetooth HFP restores to A2DP). Also tracks the AVRCP
//! play-key suppression window around calls and HFP transitions.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

use meridian_desktop::DesktopEntry;
use meridian_mpris::{PlaybackStatus, PlayerSnapshot};

use crate::mixer::{CallClient, CallSnapshot};

/// Grace period after sending `Pause` before treating `Playing` as a manual
/// mid-call resume by the user.
const PAUSE_CONFIRM_GRACE: Duration = Duration::from_millis(1_500);
/// Debounce after non-Bluetooth call streams end so brief stream restarts or
/// channel switches do not trigger a premature resume.
const CALL_END_DEBOUNCE: Duration = Duration::from_millis(750);
/// Upper bound waiting for WirePlumber's default 4 s Bluetooth HFP restore
/// timeout before falling back to resuming or returning to idle.
const HFP_RESTORE_TIMEOUT: Duration = Duration::from_millis(6_000);
/// Settle window after HFP switches back to A2DP so WirePlumber stream linking
/// finishes before resumed playback starts.
const POST_A2DP_SETTLE: Duration = Duration::from_millis(400);
/// Duration after HFP -> A2DP completion during which headset AVRCP `Play`
/// presses are suppressed to absorb unsolicited firmware auto-resume packets.
const AVRCP_GUARD: Duration = Duration::from_millis(2_500);
/// Rolling window tracking players paused right before call detection on HFP
/// entry (for example by WirePlumber's MPRIS pause hook on A2DP teardown).
const RECENT_PLAY_WINDOW: Duration = Duration::from_millis(1_000);
/// Matches `meridian-mpris`'s player cap to bound tracked player maps.
const MAX_TRACKED_PLAYERS: usize = 64;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FocusEffects {
    pub pause: Vec<String>,
    pub play: Vec<String>,
    pub next_deadline: Option<Instant>,
    pub suppress_avrcp_play: bool,
}

#[derive(Debug, Clone, Copy)]
struct PausedByUs {
    paused_at: Instant,
    confirmed_paused: bool,
}

#[derive(Debug)]
struct CallContext {
    started_output_device: Option<u32>,
    started_on_bluez: bool,
    hfp_devices_seen: HashSet<u32>,
    paused_by_us: HashMap<String, PausedByUs>,
}

#[derive(Debug, Clone, Copy)]
enum SettleWait {
    Debounce { until: Instant },
    WaitingHfp { timeout_at: Instant },
    PostA2dp { until: Instant },
}

impl SettleWait {
    fn deadline(self) -> Instant {
        match self {
            Self::Debounce { until } | Self::PostA2dp { until } => until,
            Self::WaitingHfp { timeout_at } => timeout_at,
        }
    }
}

#[derive(Debug, Default)]
enum Phase {
    #[default]
    Idle,
    InCall(CallContext),
    Settling {
        context: CallContext,
        settle: SettleWait,
    },
}

#[derive(Debug, Default)]
pub struct CallFocus {
    phase: Phase,
    last_status: HashMap<String, PlaybackStatus>,
    recently_paused: HashMap<String, Instant>,
    last_hfp_devices: HashSet<u32>,
    last_hfp_entered_at: Option<Instant>,
    avrcp_guard_until: Option<Instant>,
    browser_apps: HashSet<String>,
}

impl CallFocus {
    pub fn set_browser_apps(&mut self, ids: HashSet<String>) {
        self.browser_apps = ids;
    }

    pub fn on_pipewire(
        &mut self,
        snapshot: &CallSnapshot,
        players: &[PlayerSnapshot],
        now: Instant,
    ) -> FocusEffects {
        self.prune_expired(now);
        self.record_player_transitions(players, now);
        self.track_hfp_transitions(snapshot, now);

        let mut effects = FocusEffects::default();
        let phase = std::mem::take(&mut self.phase);
        self.phase = match phase {
            Phase::Idle => {
                if snapshot.call_clients.is_empty() {
                    Phase::Idle
                } else {
                    Phase::InCall(self.enter_call(snapshot, players, now, &mut effects))
                }
            }
            Phase::InCall(mut context) => {
                context
                    .hfp_devices_seen
                    .extend(snapshot.bluez_hfp_devices.iter().copied());
                reconcile_paused(&mut context.paused_by_us, players, now);
                if snapshot.call_clients.is_empty() {
                    let settle = begin_settle(&context, snapshot, now);
                    Phase::Settling { context, settle }
                } else {
                    Phase::InCall(context)
                }
            }
            Phase::Settling {
                mut context,
                settle,
            } => {
                reconcile_paused(&mut context.paused_by_us, players, now);
                if snapshot.call_clients.is_empty() {
                    advance_settling(context, settle, snapshot, players, now, &mut effects)
                } else {
                    context
                        .hfp_devices_seen
                        .extend(snapshot.bluez_hfp_devices.iter().copied());
                    self.pause_active_players(
                        snapshot,
                        players,
                        now,
                        &mut context.paused_by_us,
                        &mut effects,
                    );
                    Phase::InCall(context)
                }
            }
        };

        self.finalize_effects(effects, now)
    }

    pub fn on_players(&mut self, players: &[PlayerSnapshot], now: Instant) -> FocusEffects {
        self.prune_expired(now);
        self.record_player_transitions(players, now);
        match &mut self.phase {
            Phase::Idle => {}
            Phase::InCall(context) | Phase::Settling { context, .. } => {
                reconcile_paused(&mut context.paused_by_us, players, now);
            }
        }
        self.finalize_effects(FocusEffects::default(), now)
    }

    pub fn on_timer(
        &mut self,
        snapshot: &CallSnapshot,
        players: &[PlayerSnapshot],
        now: Instant,
    ) -> FocusEffects {
        self.prune_expired(now);
        self.record_player_transitions(players, now);

        let mut effects = FocusEffects::default();
        let phase = std::mem::take(&mut self.phase);
        self.phase = match phase {
            Phase::Settling {
                mut context,
                settle,
            } => {
                reconcile_paused(&mut context.paused_by_us, players, now);
                advance_settling(context, settle, snapshot, players, now, &mut effects)
            }
            other => other,
        };

        self.finalize_effects(effects, now)
    }

    pub fn on_pipewire_lost(&mut self) -> FocusEffects {
        self.phase = Phase::Idle;
        self.recently_paused.clear();
        self.last_hfp_devices.clear();
        self.last_hfp_entered_at = None;
        self.avrcp_guard_until = None;
        FocusEffects::default()
    }

    fn suppress_avrcp_play(&self, now: Instant) -> bool {
        matches!(self.phase, Phase::InCall(_) | Phase::Settling { .. })
            || self.avrcp_guard_until.is_some_and(|until| now < until)
    }

    fn prune_expired(&mut self, now: Instant) {
        if self.avrcp_guard_until.is_some_and(|until| now >= until) {
            self.avrcp_guard_until = None;
        }
        self.recently_paused
            .retain(|_, at| now.saturating_duration_since(*at) <= RECENT_PLAY_WINDOW);
    }

    fn record_player_transitions(&mut self, players: &[PlayerSnapshot], now: Instant) {
        self.last_status
            .retain(|name, _| players.iter().any(|player| player.player == *name));
        self.recently_paused
            .retain(|name, _| players.iter().any(|player| player.player == *name));

        for player in players {
            let previous = self.last_status.get(&player.player).copied();
            if previous == Some(PlaybackStatus::Playing) && player.status == PlaybackStatus::Paused
            {
                if self.recently_paused.len() < MAX_TRACKED_PLAYERS
                    || self.recently_paused.contains_key(&player.player)
                {
                    self.recently_paused.insert(player.player.clone(), now);
                }
            } else if player.status != PlaybackStatus::Paused {
                self.recently_paused.remove(&player.player);
            }
            if self.last_status.len() < MAX_TRACKED_PLAYERS
                || self.last_status.contains_key(&player.player)
            {
                self.last_status
                    .insert(player.player.clone(), player.status);
            }
        }
    }

    fn track_hfp_transitions(&mut self, snapshot: &CallSnapshot, now: Instant) {
        let entered_hfp = snapshot
            .bluez_hfp_devices
            .iter()
            .any(|device| !self.last_hfp_devices.contains(device));
        if entered_hfp {
            self.last_hfp_entered_at = Some(now);
        }

        // Extend the AVRCP guard whenever a still-connected Bluetooth device
        // exits HFP back to A2DP, absorbing unsolicited earbud Play packets.
        let exited_hfp_to_a2dp = self.last_hfp_devices.iter().any(|device| {
            !snapshot.bluez_hfp_devices.contains(device) && snapshot.bluez_devices.contains(device)
        });
        if exited_hfp_to_a2dp {
            let guard = now + AVRCP_GUARD;
            self.avrcp_guard_until = Some(
                self.avrcp_guard_until
                    .map_or(guard, |existing| existing.max(guard)),
            );
        }

        self.last_hfp_devices.clear();
        self.last_hfp_devices
            .extend(snapshot.bluez_hfp_devices.iter().copied());
    }

    fn enter_call(
        &self,
        snapshot: &CallSnapshot,
        players: &[PlayerSnapshot],
        now: Instant,
        effects: &mut FocusEffects,
    ) -> CallContext {
        let clients: Vec<String> = snapshot
            .call_clients
            .iter()
            .map(crate::mixer::CallClient::label)
            .collect();
        tracing::debug!(?clients, "call audio focus active");

        let started_output_device = snapshot.default_output_device;
        let started_on_bluez =
            started_output_device.is_some_and(|device| snapshot.bluez_devices.contains(&device));
        let hfp_devices_seen: HashSet<u32> = snapshot.bluez_hfp_devices.iter().copied().collect();
        let mut paused_by_us = HashMap::new();
        self.pause_active_players(snapshot, players, now, &mut paused_by_us, effects);

        CallContext {
            started_output_device,
            started_on_bluez,
            hfp_devices_seen,
            paused_by_us,
        }
    }

    fn pause_active_players(
        &self,
        snapshot: &CallSnapshot,
        players: &[PlayerSnapshot],
        now: Instant,
        paused_by_us: &mut HashMap<String, PausedByUs>,
        effects: &mut FocusEffects,
    ) {
        for player in players {
            if player.status == PlaybackStatus::Playing
                && player.can_pause
                && !self.player_is_call_client(player, &snapshot.call_clients)
                && !paused_by_us.contains_key(&player.player)
                && paused_by_us.len() < MAX_TRACKED_PLAYERS
            {
                effects.pause.push(player.player.clone());
                paused_by_us.insert(
                    player.player.clone(),
                    PausedByUs {
                        paused_at: now,
                        confirmed_paused: false,
                    },
                );
            }
        }

        let hfp_recently_entered = self
            .last_hfp_entered_at
            .is_some_and(|at| now.saturating_duration_since(at) <= RECENT_PLAY_WINDOW);
        if hfp_recently_entered {
            for player in players {
                if player.status == PlaybackStatus::Paused
                    && player.can_play
                    && !self.player_is_call_client(player, &snapshot.call_clients)
                    && !paused_by_us.contains_key(&player.player)
                    && paused_by_us.len() < MAX_TRACKED_PLAYERS
                    && self
                        .recently_paused
                        .get(&player.player)
                        .is_some_and(|at| now.saturating_duration_since(*at) <= RECENT_PLAY_WINDOW)
                {
                    paused_by_us.insert(
                        player.player.clone(),
                        PausedByUs {
                            paused_at: now,
                            confirmed_paused: true,
                        },
                    );
                }
            }
        }
    }

    fn is_browser_player(&self, player: &PlayerSnapshot) -> bool {
        if self.browser_apps.is_empty() {
            return false;
        }
        let matches =
            |raw: &str| normalize_app_id(raw).is_some_and(|id| self.browser_apps.contains(&id));
        matches(&player.desktop_entry)
            || player.flatpak_id.as_deref().is_some_and(matches)
            || mpris_bus_player_id(&player.player).is_some_and(matches)
    }

    fn player_is_call_client(&self, player: &PlayerSnapshot, call_clients: &[CallClient]) -> bool {
        // Web browsers expose media elements on MPRIS separately from WebRTC calls,
        // so a call in one tab still pauses media in another tab of the same browser.
        if self.is_browser_player(player) {
            return false;
        }
        call_clients.iter().any(|client| {
            player.pid.is_some_and(|pid| client.pid == Some(pid))
                || player
                    .flatpak_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .is_some_and(|id| client.sandboxed.as_deref() == Some(id))
        })
    }

    fn finalize_effects(&self, mut effects: FocusEffects, now: Instant) -> FocusEffects {
        effects.suppress_avrcp_play = self.suppress_avrcp_play(now);
        let settle_deadline = match &self.phase {
            Phase::Settling { settle, .. } => Some(settle.deadline()),
            Phase::Idle | Phase::InCall(_) => None,
        };
        let guard_deadline = self.avrcp_guard_until.filter(|until| *until > now);
        effects.next_deadline = match (settle_deadline, guard_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        effects
    }
}

const GENERIC_BROWSER_STEMS: &[&str] = &[
    "app",
    "application",
    "browser",
    "client",
    "desktop",
    "gui",
    "gtk",
    "qt",
];

const LAUNCHER_BINARIES: &[&str] = &["bwrap", "env", "flatpak", "sh", "bash", "dash", "zsh"];

fn normalize_app_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let bare = trimmed.strip_suffix(".desktop").unwrap_or(trimmed);
    (!bare.is_empty()).then(|| bare.to_ascii_lowercase())
}

/// Collects lowercased identifiers for installed `WebBrowser` desktop entries.
pub fn browser_apps_in(entries: &[DesktopEntry]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for entry in entries {
        if !entry
            .categories()
            .iter()
            .any(|category| category == "WebBrowser")
        {
            continue;
        }
        if let Some(app_id) = normalize_app_id(entry.app_id()) {
            if let Some((_, leaf)) = app_id.rsplit_once('.')
                && !leaf.is_empty()
                && !GENERIC_BROWSER_STEMS.contains(&leaf)
            {
                ids.insert(leaf.to_owned());
            }
            ids.insert(app_id);
        }
        if let Some(wm_class) = entry
            .startup_wm_class()
            .as_deref()
            .and_then(normalize_app_id)
            && !GENERIC_BROWSER_STEMS.contains(&wm_class.as_str())
        {
            ids.insert(wm_class);
        }
        if let Some(program) = entry.program()
            && let Some(basename) = Path::new(&program)
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(normalize_app_id)
            && !LAUNCHER_BINARIES.contains(&basename.as_str())
            && !GENERIC_BROWSER_STEMS.contains(&basename.as_str())
        {
            ids.insert(basename);
        }
    }
    ids
}

fn mpris_bus_player_id(bus_name: &str) -> Option<&str> {
    let rest = bus_name.strip_prefix("org.mpris.MediaPlayer2.")?;
    if rest.is_empty() {
        return None;
    }
    if let Some((prefix, last)) = rest.rsplit_once('.')
        && !prefix.is_empty()
        && last.starts_with("instance")
    {
        return Some(prefix);
    }
    Some(rest)
}

fn advance_settling(
    context: CallContext,
    settle: SettleWait,
    snapshot: &CallSnapshot,
    players: &[PlayerSnapshot],
    now: Instant,
    effects: &mut FocusEffects,
) -> Phase {
    if bluetooth_disconnected(&context, snapshot) {
        return Phase::Idle;
    }
    match settle {
        SettleWait::WaitingHfp { timeout_at } => {
            let hfp_still_active = context
                .hfp_devices_seen
                .iter()
                .any(|device| snapshot.bluez_hfp_devices.contains(device));
            if !hfp_still_active && snapshot.default_output_ready {
                Phase::Settling {
                    context,
                    settle: SettleWait::PostA2dp {
                        until: now + POST_A2DP_SETTLE,
                    },
                }
            } else if now >= timeout_at {
                // Stay paused when HFP never restored to A2DP or the output is
                // still unavailable, avoiding resuming music into mono HFP.
                Phase::Idle
            } else {
                Phase::Settling { context, settle }
            }
        }
        SettleWait::Debounce { until } | SettleWait::PostA2dp { until } => {
            if now >= until {
                resume_after_call(context, snapshot, players, effects);
                Phase::Idle
            } else {
                Phase::Settling { context, settle }
            }
        }
    }
}

fn begin_settle(context: &CallContext, snapshot: &CallSnapshot, now: Instant) -> SettleWait {
    let waiting_hfp = context
        .hfp_devices_seen
        .iter()
        .any(|device| snapshot.bluez_hfp_devices.contains(device));
    if waiting_hfp {
        SettleWait::WaitingHfp {
            timeout_at: now + HFP_RESTORE_TIMEOUT,
        }
    } else {
        SettleWait::Debounce {
            until: now + CALL_END_DEBOUNCE,
        }
    }
}

fn bluetooth_disconnected(context: &CallContext, snapshot: &CallSnapshot) -> bool {
    context.started_on_bluez
        && context
            .started_output_device
            .is_some_and(|device| !snapshot.bluez_devices.contains(&device))
}

fn reconcile_paused(
    paused_by_us: &mut HashMap<String, PausedByUs>,
    players: &[PlayerSnapshot],
    now: Instant,
) {
    paused_by_us.retain(|name, entry| {
        let Some(player) = players.iter().find(|player| player.player == *name) else {
            return false;
        };
        match player.status {
            PlaybackStatus::Paused => {
                entry.confirmed_paused = true;
                true
            }
            PlaybackStatus::Stopped => false,
            PlaybackStatus::Playing => {
                !entry.confirmed_paused
                    && now.saturating_duration_since(entry.paused_at) < PAUSE_CONFIRM_GRACE
            }
        }
    });
}

fn resume_after_call(
    context: CallContext,
    snapshot: &CallSnapshot,
    players: &[PlayerSnapshot],
    effects: &mut FocusEffects,
) {
    if bluetooth_disconnected(&context, snapshot) {
        return;
    }
    let mut names: Vec<String> = context.paused_by_us.into_keys().collect();
    names.sort();
    for name in names {
        if players.iter().any(|player| {
            player.player == name && player.status == PlaybackStatus::Paused && player.can_play
        }) {
            effects.play.push(name);
        }
    }
}

#[cfg(test)]
mod tests;
