//! Call audio focus: pauses playing MPRIS media players when a voice or video
//! call starts and resumes only the players Meridian paused once the call
//! settles (and after Bluetooth HFP restores to A2DP). Also tracks the AVRCP
//! play-key suppression window around calls and HFP transitions.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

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
}

impl CallFocus {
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
                if now >= settle.deadline() {
                    resume_after_call(context, snapshot, players, &mut effects);
                    Phase::Idle
                } else {
                    Phase::Settling { context, settle }
                }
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

        for player in players {
            if player.status == PlaybackStatus::Playing
                && player.can_pause
                && !player_is_call_client(player, &snapshot.call_clients)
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
                    && !player_is_call_client(player, &snapshot.call_clients)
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

        CallContext {
            started_output_device,
            started_on_bluez,
            hfp_devices_seen,
            paused_by_us,
        }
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

fn player_is_call_client(player: &PlayerSnapshot, call_clients: &[CallClient]) -> bool {
    call_clients.iter().any(|client| {
        player.pid.is_some_and(|pid| client.pid == Some(pid))
            || player
                .flatpak_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .is_some_and(|id| client.sandboxed.as_deref() == Some(id))
    })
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
                resume_after_call(context, snapshot, players, effects);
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
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        thread_local!(static START: Instant = Instant::now());
        START.with(|start| *start + Duration::from_millis(ms))
    }

    fn player(name: &str, status: PlaybackStatus) -> PlayerSnapshot {
        PlayerSnapshot {
            player: name.to_owned(),
            status,
            can_pause: true,
            can_play: true,
            pid: Some(1234),
            flatpak_id: None,
            desktop_entry: String::new(),
        }
    }

    fn call_client() -> CallClient {
        CallClient {
            pid: Some(9000),
            sandboxed: None,
            app_id: Some("call-app".to_owned()),
        }
    }

    fn desktop_snapshot(in_call: bool) -> CallSnapshot {
        CallSnapshot {
            call_clients: if in_call {
                vec![call_client()]
            } else {
                Vec::new()
            },
            bluez_hfp_devices: Vec::new(),
            bluez_devices: Vec::new(),
            default_output_device: Some(1),
            default_output_ready: true,
        }
    }

    #[derive(Clone, Copy)]
    enum BtMode {
        A2dp,
        Hfp,
        Disconnected,
    }

    fn bt_snapshot(in_call: bool, mode: BtMode, ready: bool) -> CallSnapshot {
        let connected = !matches!(mode, BtMode::Disconnected);
        let hfp = matches!(mode, BtMode::Hfp);
        CallSnapshot {
            call_clients: if in_call {
                vec![call_client()]
            } else {
                Vec::new()
            },
            bluez_hfp_devices: if hfp { vec![10] } else { Vec::new() },
            bluez_devices: if connected { vec![10] } else { Vec::new() },
            default_output_device: if connected { Some(10) } else { Some(1) },
            default_output_ready: ready,
        }
    }

    #[test]
    fn pauses_playing_player_and_resumes_after_debounce_without_touching_paused_or_stopped() {
        let mut focus = CallFocus::default();
        let players = vec![
            player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing),
            player("org.mpris.MediaPlayer2.paused", PlaybackStatus::Paused),
            player("org.mpris.MediaPlayer2.stopped", PlaybackStatus::Stopped),
        ];

        let fx = focus.on_pipewire(&desktop_snapshot(true), &players, at(1_000));
        assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(fx.suppress_avrcp_play);

        let paused_players = vec![
            player("org.mpris.MediaPlayer2.music", PlaybackStatus::Paused),
            player("org.mpris.MediaPlayer2.paused", PlaybackStatus::Paused),
            player("org.mpris.MediaPlayer2.stopped", PlaybackStatus::Stopped),
        ];
        focus.on_players(&paused_players, at(1_100));

        let fx = focus.on_pipewire(&desktop_snapshot(false), &paused_players, at(2_000));
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, Some(at(2_000) + CALL_END_DEBOUNCE));

        let fx = focus.on_timer(
            &desktop_snapshot(false),
            &paused_players,
            at(2_000) + CALL_END_DEBOUNCE,
        );
        assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
        assert!(!fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, None);
    }

    #[test]
    fn manual_resume_mid_call_drops_player_from_resume_list() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        let fx = focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
        assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);

        // Player confirms Paused, then user manually presses Play mid-call.
        focus.on_players(&paused, at(1_100));
        focus.on_players(&playing, at(1_300));
        // Even if the user pauses it again before the call ends, Meridian must not resume it.
        focus.on_players(&paused, at(1_500));

        focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));
        let fx = focus.on_timer(
            &desktop_snapshot(false),
            &paused,
            at(2_000) + CALL_END_DEBOUNCE,
        );
        assert_eq!(fx.play, Vec::<String>::new());
    }

    #[test]
    fn player_closed_and_reopened_mid_call_is_never_resumed() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
        focus.on_players(&paused, at(1_100));
        // Player vanishes and later reappears under the same bus name while paused.
        focus.on_players(&[], at(1_500));
        focus.on_players(&paused, at(1_700));

        focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));
        let fx = focus.on_timer(
            &desktop_snapshot(false),
            &paused,
            at(2_000) + CALL_END_DEBOUNCE,
        );
        assert_eq!(fx.play, Vec::<String>::new());
    }

    #[test]
    fn brief_call_drop_inside_debounce_keeps_paused_players_without_early_resume() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
        focus.on_players(&paused, at(1_100));
        focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));

        // Call resumes before CALL_END_DEBOUNCE expires.
        let fx = focus.on_pipewire(&desktop_snapshot(true), &paused, at(2_300));
        assert_eq!(fx.play, Vec::<String>::new());
        assert_eq!(fx.pause, Vec::<String>::new());

        // Timer at the old deadline is a no-op while back in InCall.
        let fx = focus.on_timer(&desktop_snapshot(true), &paused, at(2_800));
        assert_eq!(fx.play, Vec::<String>::new());

        // Real call end resumes after full debounce.
        focus.on_pipewire(&desktop_snapshot(false), &paused, at(4_000));
        let fx = focus.on_timer(
            &desktop_snapshot(false),
            &paused,
            at(4_000) + CALL_END_DEBOUNCE,
        );
        assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
    }

    #[test]
    fn bluetooth_hfp_waits_for_a2dp_and_holds_avrcp_guard() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        // Call starts on BT A2DP, then WirePlumber switches to HFP 500 ms later.
        let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::A2dp, true), &playing, at(1_000));
        assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);
        focus.on_players(&paused, at(1_100));
        focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &paused, at(1_500));

        // Call ends while headset is still in HFP.
        let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, Some(at(5_000) + HFP_RESTORE_TIMEOUT));

        // 4 seconds later, HFP exits to A2DP; output is momentarily not ready, then ready.
        let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, false), &paused, at(9_000));
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(fx.suppress_avrcp_play);

        let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(9_100));
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, Some(at(9_100) + POST_A2DP_SETTLE));

        // After POST_A2DP_SETTLE, player resumes while AVRCP guard stays active until t=9000+2500.
        let fx = focus.on_timer(
            &bt_snapshot(false, BtMode::A2dp, true),
            &paused,
            at(9_100) + POST_A2DP_SETTLE,
        );
        assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
        assert!(fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, Some(at(9_000) + AVRCP_GUARD));

        // When AVRCP guard expires, SuppressAvrcpPlay clears.
        let fx = focus.on_timer(
            &bt_snapshot(false, BtMode::A2dp, true),
            &playing,
            at(9_000) + AVRCP_GUARD,
        );
        assert!(!fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, None);
    }

    #[test]
    fn bluetooth_disconnect_mid_call_does_not_resume_onto_speakers() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &playing, at(1_000));
        focus.on_players(&paused, at(1_100));

        // Headset disconnects and call ends; fallback speakers are ready.
        let fx = focus.on_pipewire(
            &bt_snapshot(false, BtMode::Disconnected, true),
            &paused,
            at(3_000),
        );
        assert_eq!(fx.play, Vec::<String>::new());
        let fx = focus.on_timer(
            &bt_snapshot(false, BtMode::Disconnected, true),
            &paused,
            at(3_000) + CALL_END_DEBOUNCE,
        );
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(!fx.suppress_avrcp_play);
    }

    #[test]
    fn recovers_player_paused_by_hfp_teardown_inside_recent_window_but_not_older_pauses() {
        let mut focus = CallFocus::default();
        let old_playing = vec![
            player("org.mpris.MediaPlayer2.old", PlaybackStatus::Playing),
            player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Playing),
        ];
        focus.on_players(&old_playing, at(1_000));

        // `old` is paused long before the call (> RECENT_PLAY_WINDOW).
        let old_paused = vec![
            player("org.mpris.MediaPlayer2.old", PlaybackStatus::Paused),
            player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Playing),
        ];
        focus.on_players(&old_paused, at(1_200));

        // 2 seconds later, `recent` is paused right as HFP teardown hits, 100 ms before call detection.
        let both_paused = vec![
            player("org.mpris.MediaPlayer2.old", PlaybackStatus::Paused),
            player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Paused),
        ];
        focus.on_players(&both_paused, at(3_200));
        let fx = focus.on_pipewire(
            &bt_snapshot(true, BtMode::Hfp, true),
            &both_paused,
            at(3_300),
        );
        assert_eq!(fx.pause, Vec::<String>::new());

        // Call ends and HFP restores to A2DP: only `recent` resumes.
        focus.on_pipewire(
            &bt_snapshot(false, BtMode::Hfp, true),
            &both_paused,
            at(5_000),
        );
        focus.on_pipewire(
            &bt_snapshot(false, BtMode::A2dp, true),
            &both_paused,
            at(9_000),
        );
        let fx = focus.on_timer(
            &bt_snapshot(false, BtMode::A2dp, true),
            &both_paused,
            at(9_000) + POST_A2DP_SETTLE,
        );
        assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.recent"]);
    }

    #[test]
    fn pipewire_lost_resets_state_and_clears_avrcp_suppression() {
        let mut focus = CallFocus::default();
        let playing = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Playing,
        )];
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &playing, at(1_000));
        assert!(fx.suppress_avrcp_play);

        let fx = focus.on_pipewire_lost();
        assert!(!fx.suppress_avrcp_play);
        assert_eq!(fx.play, Vec::<String>::new());
        assert_eq!(fx.next_deadline, None);

        // PipeWire returns idle: nothing is resumed.
        let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(2_000));
        assert_eq!(fx.play, Vec::<String>::new());
        assert!(!fx.suppress_avrcp_play);
    }

    #[test]
    fn non_call_hfp_exit_still_arms_avrcp_guard() {
        let mut focus = CallFocus::default();
        let paused = vec![player(
            "org.mpris.MediaPlayer2.music",
            PlaybackStatus::Paused,
        )];

        focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(1_000));
        let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(2_000));
        assert!(fx.suppress_avrcp_play);
        assert_eq!(fx.next_deadline, Some(at(2_000) + AVRCP_GUARD));

        let fx = focus.on_timer(
            &bt_snapshot(false, BtMode::A2dp, true),
            &paused,
            at(2_000) + AVRCP_GUARD,
        );
        assert!(!fx.suppress_avrcp_play);
    }

    #[test]
    fn skips_mpris_players_matching_active_call_client_by_pid_or_flatpak_id() {
        let mut focus = CallFocus::default();
        let snapshot = CallSnapshot {
            call_clients: vec![
                CallClient {
                    pid: Some(9000),
                    sandboxed: None,
                    app_id: Some("org.example.NativeCall".to_owned()),
                },
                CallClient {
                    pid: Some(9100),
                    sandboxed: Some("org.example.FlatpakCall".to_owned()),
                    app_id: Some("org.example.FlatpakCall".to_owned()),
                },
            ],
            bluez_hfp_devices: Vec::new(),
            bluez_devices: Vec::new(),
            default_output_device: Some(1),
            default_output_ready: true,
        };
        let same_pid = PlayerSnapshot {
            pid: Some(9000),
            ..player(
                "org.mpris.MediaPlayer2.native_call",
                PlaybackStatus::Playing,
            )
        };
        let same_flatpak = PlayerSnapshot {
            pid: Some(9101),
            flatpak_id: Some("org.example.FlatpakCall".to_owned()),
            ..player(
                "org.mpris.MediaPlayer2.flatpak_call",
                PlaybackStatus::Playing,
            )
        };
        let unrelated = player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing);

        let fx = focus.on_pipewire(&snapshot, &[same_pid, same_flatpak, unrelated], at(1_000));
        assert_eq!(
            fx.pause,
            vec!["org.mpris.MediaPlayer2.music"],
            "players matching an active call client by pid or flatpak_id must not be paused"
        );
    }
}
