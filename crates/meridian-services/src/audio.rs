//! Shared `io.github.meridian_de.Audio` D-Bus client helpers, volume bounds,
//! and slider-hold state while daemon updates catch up.

use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use meridian_loop::bus;
use serde::Serialize;
use zbus::{Message, zvariant::DynamicType};

pub const DAEMON: &str = "io.github.meridian_de.Daemon";
pub const PATH: &str = "/io/github/meridian_de/Audio";
pub const INTERFACE: &str = "io.github.meridian_de.Audio";

/// Over-amplified ceiling when louder-than-100% is enabled.
pub const LOUDER: f64 = 1.5;

/// How long a released slider keeps its user-set value while the audio daemon
/// catches up over D-Bus.
pub const HELD: Duration = Duration::from_millis(500);

/// An application audio stream reported by `io.github.meridian_de.Audio`:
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

/// Calls `method` on `io.github.meridian_de.Audio` over the session bus.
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

/// Extracts `(output, input)` peak levels from an `io.github.meridian_de.Audio.Levels` signal.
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

    use zbus::Message;

    use super::{
        HELD, HeldSlider, INTERFACE, LOUDER, PATH, SliderHolds, levels_from_signal, max_volume,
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
}
