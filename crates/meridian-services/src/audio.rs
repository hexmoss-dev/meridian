//! Shared `org.hexmoss.meridian.Audio` D-Bus client helpers, volume bounds,
//! and slider-hold state while daemon updates catch up.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    future::Future,
    hash::Hash,
    pin::Pin,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_loop::bus;
use serde::Serialize;
use zbus::{Connection, Message, message::Flags, zvariant::DynamicType};

pub const DAEMON: &str = "org.hexmoss.meridian.Daemon";
pub const PATH: &str = "/org/hexmoss/meridian/Audio";
pub const INTERFACE: &str = "org.hexmoss.meridian.Audio";
pub const KEY_PRESS: &str = "keyboard-key-press";
pub const KEY_ACTION: &str = "keyboard-key-action";

/// Over-amplified ceiling when louder-than-100% is enabled.
pub const LOUDER: f64 = 1.5;

/// How long a released slider keeps its user-set value while the audio daemon
/// catches up over D-Bus.
pub const HELD: Duration = Duration::from_millis(500);

/// Minimum interval between dispatched updates while a slider is held, aligned
/// with PipeWire's 20 ms DSP quantum and smooth enough to avoid audible steps.
pub const SLIDER_PACE: Duration = Duration::from_millis(33);

/// Sub-pixel tremor threshold ignored while a slider stays held.
pub const SLIDER_DEADBAND: f64 = 0.002;

/// Minimum spacing between volume-key feedback clicks during continuous hold.
pub const KEY_SOUND_COOLDOWN: Duration = Duration::from_millis(150);

/// An application audio stream reported by `org.hexmoss.meridian.Audio`:
/// `(id, name, icon_name, app_id, volume, muted, target)`.
pub type Stream = (u32, String, String, String, f64, bool, String);

/// Upper volume limit for the current louder-than-100% setting.
pub fn max_volume(louder: bool) -> f64 {
    if louder { LOUDER } else { 1.0 }
}

/// One slider held by the user or recently released while D-Bus catches up.
pub struct HeldSlider<K> {
    slider: K,
    value: f64,
    held: bool,
    at: Instant,
}

impl<K: PartialEq> HeldSlider<K> {
    pub fn new(slider: K, value: f64, held: bool, at: Instant) -> Self {
        Self {
            slider,
            value,
            held,
            at,
        }
    }

    pub fn slider(&self) -> &K {
        &self.slider
    }

    pub fn shown(&self, slider: &K, now: Instant) -> Option<f64> {
        (self.slider == *slider && (self.held || now.saturating_duration_since(self.at) < HELD))
            .then_some(self.value)
    }

    pub fn same_value(&self, slider: &K, value: f64) -> bool {
        self.held && self.slider == *slider && (self.value - value).abs() <= f64::EPSILON
    }

    pub fn settled(&self, now: Instant) -> bool {
        !self.held && now.saturating_duration_since(self.at) >= HELD
    }
}

/// Per-slider hold map for pages with several independent volume or balance sliders.
pub struct SliderHolds<K> {
    entries: HashMap<K, (f64, bool, Instant)>,
}

impl<K> Default for SliderHolds<K> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> SliderHolds<K> {
    pub fn set(&mut self, slider: K, value: f64, held: bool, now: Instant) {
        self.entries.insert(slider, (value, held, now));
    }

    pub fn shown(&self, slider: &K, fallback: f64, now: Instant) -> f64 {
        match self.entries.get(slider) {
            Some(&(value, held, at)) if held || now.saturating_duration_since(at) < HELD => value,
            _ => fallback,
        }
    }
}

/// Decision returned by [`SliderPace::submit`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaceAction {
    /// Dispatch `value` to the service right away.
    SendNow(f64),
    /// Arm a flush timer for the returned delay; the latest value is queued.
    Defer(Duration),
    /// Ignore a duplicate or sub-deadband tremor while held.
    Skip,
}

struct PacedSlider {
    last_sent: Option<(f64, Instant)>,
    pending: Option<f64>,
}

/// Coalesces high-rate slider drags to [`SLIDER_PACE`] while filtering
/// sub-pixel touchscreen jitter and flushing the exact value on release.
pub struct SliderPace<K> {
    entries: HashMap<K, PacedSlider>,
}

impl<K> Default for SliderPace<K> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> SliderPace<K> {
    pub fn submit(&mut self, key: K, value: f64, held: bool, now: Instant) -> PaceAction {
        if !held {
            let duplicate = self
                .entries
                .remove(&key)
                .and_then(|entry| entry.last_sent)
                .is_some_and(|(sent, _)| (sent - value).abs() <= f64::EPSILON);
            return if duplicate {
                PaceAction::Skip
            } else {
                PaceAction::SendNow(value)
            };
        }
        let entry = self.entries.entry(key).or_insert(PacedSlider {
            last_sent: None,
            pending: None,
        });
        let Some((sent, at)) = entry.last_sent else {
            entry.pending = None;
            entry.last_sent = Some((value, now));
            return PaceAction::SendNow(value);
        };
        let crossing_zero = value <= 0.0 && sent > 0.0;
        if !crossing_zero && (value - sent).abs() < SLIDER_DEADBAND {
            entry.pending = None;
            return PaceAction::Skip;
        }
        let elapsed = now.saturating_duration_since(at);
        if elapsed >= SLIDER_PACE {
            entry.pending = None;
            entry.last_sent = Some((value, now));
            PaceAction::SendNow(value)
        } else {
            entry.pending = Some(value);
            PaceAction::Defer(SLIDER_PACE.saturating_sub(elapsed))
        }
    }

    /// Returns all pending updates whose pace window has elapsed, plus the
    /// earliest remaining delay if another slider is still waiting to flush.
    pub fn flush_due(&mut self, now: Instant) -> (Vec<(K, f64)>, Option<Duration>) {
        let mut ready = Vec::new();
        let mut next_wait: Option<Duration> = None;
        for (key, entry) in &mut self.entries {
            let Some(value) = entry.pending else {
                continue;
            };
            let wait = entry
                .last_sent
                .map(|(_, at)| SLIDER_PACE.saturating_sub(now.saturating_duration_since(at)))
                .unwrap_or_default();
            if wait.is_zero() {
                entry.pending = None;
                entry.last_sent = Some((value, now));
                ready.push((key.clone(), value));
            } else {
                next_wait = Some(next_wait.map_or(wait, |prev| prev.min(wait)));
            }
        }
        (ready, next_wait)
    }

    pub fn clear(&mut self, key: &K) {
        self.entries.remove(key);
    }

    pub fn clear_all(&mut self) {
        self.entries.clear();
    }
}

/// Rate-limits volume-key feedback sounds so holding a volume key produces
/// spaced ticks instead of rapid PipeWire stream churn.
#[derive(Default)]
pub struct KeySoundPace {
    last_played: Option<Instant>,
}

impl KeySoundPace {
    pub fn should_play(&mut self, now: Instant) -> bool {
        let ready = self
            .last_played
            .is_none_or(|prev| now.saturating_duration_since(prev) >= KEY_SOUND_COOLDOWN);
        if ready {
            self.last_played = Some(now);
        }
        ready
    }
}

type QueuedCall = Box<dyn FnOnce(Connection) -> Pin<Box<dyn Future<Output = ()>>> + 'static>;

#[derive(Default)]
struct QueueState {
    connection: Option<Connection>,
    pending: VecDeque<QueuedCall>,
    running: bool,
}

/// Serializes `org.hexmoss.meridian.Audio` D-Bus calls in strict FIFO order so
/// concurrent tasks cannot reorder volume updates or sound feedback.
#[derive(Clone, Default)]
pub struct CallQueue(Rc<RefCell<QueueState>>);

impl CallQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn on(connection: Connection) -> Self {
        Self(Rc::new(RefCell::new(QueueState {
            connection: Some(connection),
            pending: VecDeque::new(),
            running: false,
        })))
    }

    pub fn call(&self, method: &'static str, body: impl Serialize + DynamicType + 'static) {
        let job: QueuedCall = Box::new(move |connection| {
            Box::pin(async move {
                if let Err(error) = connection
                    .call_method(Some(DAEMON), PATH, Some(INTERFACE), method, &body)
                    .await
                {
                    tracing::warn!("{method} failed: {error}");
                }
            })
        });
        let should_start = {
            let mut state = self.0.borrow_mut();
            state.pending.push_back(job);
            let start = !state.running;
            state.running = true;
            start
        };
        if should_start {
            let state = Rc::clone(&self.0);
            meridian_loop::spawn(async move {
                drain_queue(state).await;
            });
        }
    }
}

async fn drain_queue(state: Rc<RefCell<QueueState>>) {
    loop {
        let (connection, next) = {
            let mut guard = state.borrow_mut();
            let Some(next) = guard.pending.pop_front() else {
                guard.running = false;
                return;
            };
            (guard.connection.clone(), next)
        };
        let connection = match connection {
            Some(connection) => connection,
            None => match bus::session().await {
                Ok(connection) => {
                    state.borrow_mut().connection = Some(connection.clone());
                    connection
                }
                Err(error) => {
                    tracing::warn!("audio session bus unavailable: {error}");
                    let mut guard = state.borrow_mut();
                    guard.pending.clear();
                    guard.running = false;
                    return;
                }
            },
        };
        next(connection).await;
    }
}

/// Calls `method` on `org.hexmoss.meridian.Audio` over the session bus.
pub fn call(method: &'static str, body: impl Serialize + DynamicType + 'static) {
    meridian_loop::spawn(async move {
        let called = async {
            bus::session()
                .await?
                .call_method(Some(DAEMON), PATH, Some(INTERFACE), method, &body)
                .await
        };
        if let Err(error) = called.await {
            tracing::warn!("{method} failed: {error}");
        }
    });
}

fn build_play_key_message(name: &str, volume: f64) -> zbus::Result<Message> {
    Message::method_call(PATH, "PlayKey")?
        .destination(DAEMON)?
        .interface(INTERFACE)?
        .with_flags(Flags::NoAutoStart)?
        .with_flags(Flags::NoReplyExpected)?
        .build(&(name, volume))
}

/// Plays a tactile key sound through `meridian-daemon` without auto-starting
/// the daemon or waiting for a reply.
pub fn play_key(name: &'static str, volume: f64) {
    if !volume.is_finite() || volume <= 0.0 {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    let message = match build_play_key_message(name, volume) {
        Ok(message) => message,
        Err(error) => {
            tracing::debug!("{name} not built: {error}");
            return;
        }
    };
    meridian_loop::spawn(async move {
        let sent = async { bus::session().await?.send(&message).await };
        if let Err(error) = sent.await {
            tracing::debug!("{name} not played: {error}");
        }
    });
}

/// Extracts `(output, input)` peak levels from an `org.hexmoss.meridian.Audio.Levels` signal.
pub fn levels_from_signal(signal: &Message) -> Option<(f64, f64)> {
    let header = signal.header();
    let is_levels = header.path().is_some_and(|path| path.as_str() == PATH)
        && header
            .member()
            .is_some_and(|member| member.as_str() == "Levels");
    is_levels.then(|| bus::body::<(f64, f64)>(signal)).flatten()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use zbus::{Message, message::Flags};

    use super::{
        HELD, HeldSlider, INTERFACE, KEY_ACTION, KEY_PRESS, KEY_SOUND_COOLDOWN, KeySoundPace,
        LOUDER, PATH, PaceAction, SLIDER_DEADBAND, SLIDER_PACE, SliderHolds, SliderPace,
        build_play_key_message, levels_from_signal, max_volume,
    };

    fn at(ms: u64) -> Instant {
        thread_local!(static START: Instant = Instant::now());
        START.with(|start| *start + Duration::from_millis(ms))
    }

    #[test]
    fn max_volume_respects_louder_setting() {
        assert!((max_volume(false) - 1.0).abs() <= f64::EPSILON);
        assert!((max_volume(true) - LOUDER).abs() <= f64::EPSILON);
    }

    #[test]
    fn held_slider_retains_value_while_held_and_until_settled() {
        let held = HeldSlider::new("vol", 0.75, true, at(1_000));
        assert_eq!(held.shown(&"vol", at(10_000)), Some(0.75));
        assert_eq!(held.shown(&"in", at(1_000)), None);
        assert!(held.same_value(&"vol", 0.75));
        assert!(!held.same_value(&"vol", 0.80));
        assert!(!held.settled(at(10_000)));

        let released = HeldSlider::new("vol", 0.75, false, at(1_000));
        assert!(!released.same_value(&"vol", 0.75));
        assert_eq!(released.shown(&"vol", at(1_100)), Some(0.75));
        assert!(!released.settled(at(1_100)));
        assert_eq!(released.shown(&"vol", at(1_000) + HELD), None);
        assert!(released.settled(at(1_000) + HELD));
    }

    #[test]
    fn slider_holds_tracks_independent_sliders_across_hold_and_release() {
        let mut holds = SliderHolds::default();
        holds.set("out", 0.8, true, at(1_000));
        holds.set("bal", -0.2, false, at(1_000));

        assert!((holds.shown(&"out", 0.4, at(5_000)) - 0.8).abs() <= f64::EPSILON);
        assert!((holds.shown(&"bal", 0.0, at(1_200)) - (-0.2)).abs() <= f64::EPSILON);
        assert!((holds.shown(&"bal", 0.0, at(1_000) + HELD) - 0.0).abs() <= f64::EPSILON);
    }

    #[test]
    fn levels_from_signal_matches_audio_path_and_member() {
        let levels = Message::signal(PATH, INTERFACE, "Levels")
            .expect("signal")
            .build(&(0.5_f64, 0.25_f64))
            .expect("body");
        assert_eq!(levels_from_signal(&levels), Some((0.5, 0.25)));

        let other = Message::signal("/other", INTERFACE, "Levels")
            .expect("signal")
            .build(&(0.5_f64, 0.25_f64))
            .expect("body");
        assert_eq!(levels_from_signal(&other), None);
    }

    #[test]
    fn slider_pace_filters_held_jitter_coalesces_bursts_and_flushes_release() {
        let mut pace = SliderPace::default();
        assert_eq!(
            pace.submit("vol", 0.50, true, at(1_000)),
            PaceAction::SendNow(0.50)
        );
        // Sub-deadband finger tremor while held is ignored.
        assert_eq!(
            pace.submit("vol", 0.50 + SLIDER_DEADBAND * 0.4, true, at(1_004)),
            PaceAction::Skip
        );
        // Rapid drag within SLIDER_PACE defers and keeps only the latest value.
        assert_eq!(
            pace.submit("vol", 0.55, true, at(1_008)),
            PaceAction::Defer(SLIDER_PACE.saturating_sub(Duration::from_millis(8)))
        );
        assert_eq!(
            pace.submit("vol", 0.62, true, at(1_016)),
            PaceAction::Defer(SLIDER_PACE.saturating_sub(Duration::from_millis(16)))
        );
        assert_eq!(
            pace.flush_due(at(1_020)),
            (
                Vec::new(),
                Some(SLIDER_PACE.saturating_sub(Duration::from_millis(20)))
            )
        );
        assert_eq!(
            pace.flush_due(at(1_000) + SLIDER_PACE),
            (vec![("vol", 0.62)], None)
        );
        // Release immediately flushes exact final position even inside pace window.
        assert_eq!(
            pace.submit(
                "vol",
                0.6205,
                false,
                at(1_000) + SLIDER_PACE + Duration::from_millis(4)
            ),
            PaceAction::SendNow(0.6205)
        );
        // A later click at the same spot after release (e.g. after an external
        // volume change) still sends immediately.
        assert_eq!(
            pace.submit("vol", 0.6205, true, at(2_000)),
            PaceAction::SendNow(0.6205)
        );
        // Releasing at the exact same spot as the drag sent does not duplicate.
        assert_eq!(
            pace.submit("vol", 0.6205, false, at(2_004)),
            PaceAction::Skip
        );
    }

    #[test]
    fn slider_pace_allows_reaching_exact_zero_inside_deadband() {
        let mut pace = SliderPace::default();
        assert_eq!(
            pace.submit("vol", 0.001, true, at(2_000)),
            PaceAction::SendNow(0.001)
        );
        assert_eq!(
            pace.submit("vol", 0.0, true, at(2_000) + SLIDER_PACE),
            PaceAction::SendNow(0.0)
        );
    }

    #[test]
    fn key_sound_pace_throttles_repeats_to_cooldown() {
        let mut pace = KeySoundPace::default();
        assert!(pace.should_play(at(1_000)));
        assert!(!pace.should_play(at(1_033)));
        assert!(
            !pace.should_play(
                at(1_000) + KEY_SOUND_COOLDOWN.saturating_sub(Duration::from_millis(1))
            )
        );
        assert!(pace.should_play(at(1_000) + KEY_SOUND_COOLDOWN));
    }

    #[test]
    fn play_key_message_sets_no_reply_and_no_auto_start_flags() {
        for (name, volume) in [(KEY_PRESS, 0.5), (KEY_ACTION, 0.75)] {
            let message = build_play_key_message(name, volume).expect("method call builds");
            let header = message.header();
            let flags = header.primary().flags();
            assert!(flags.contains(Flags::NoReplyExpected));
            assert!(flags.contains(Flags::NoAutoStart));
            assert_eq!(
                header.member().map(zbus::names::MemberName::as_str),
                Some("PlayKey")
            );
            assert_eq!(
                header.interface().map(zbus::names::InterfaceName::as_str),
                Some(INTERFACE)
            );
            let body: (String, f64) = message.body().deserialize().expect("body deserializes");
            assert_eq!(body.0, name);
            assert!((body.1 - volume).abs() < f64::EPSILON);
        }
    }
}
