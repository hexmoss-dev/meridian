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
        self.entries
            .retain(|_, &mut (_, active, at)| active || now.saturating_duration_since(at) < HELD);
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

// Caps queued audio calls so a stalled daemon or bus cannot grow memory without bound.
const MAX_PENDING_CALLS: usize = 64;
// Bounds each queued D-Bus call so a wedged audio daemon does not block later updates forever.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

type QueuedCall = Box<dyn FnOnce(Connection) -> Pin<Box<dyn Future<Output = bool>>> + 'static>;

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
                match meridian_loop::within(
                    CALL_TIMEOUT,
                    connection.call_method(Some(DAEMON), PATH, Some(INTERFACE), method, &body),
                )
                .await
                {
                    Some(Ok(_)) => false,
                    Some(Err(error)) => {
                        let disconnected = matches!(error, zbus::Error::InputOutput(_));
                        tracing::warn!("{method} failed: {error}");
                        disconnected
                    }
                    None => {
                        tracing::warn!("{method} timed out");
                        true
                    }
                }
            })
        });
        let should_start = {
            let mut state = self.0.borrow_mut();
            if state.pending.len() >= MAX_PENDING_CALLS {
                state.pending.pop_front();
            }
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
        if next(connection).await {
            state.borrow_mut().connection = None;
        }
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
mod tests;
