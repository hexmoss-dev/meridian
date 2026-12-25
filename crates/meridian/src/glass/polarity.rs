use std::time::{Duration, Instant};

use foldhash::HashMap;
use meridian_style::{BackdropPolarity, Choices, PolarityChange, Scheme, Style};

use crate::{
    animation::{Animated, Spring},
    scene::Id,
    settings::{Animations, Look},
};

// Matches toolkit GLASS_RECOLOR response so compositor overlays crossfade at
// the same rhythm as shell surfaces.
const CROSSFADE: Spring = Spring::new(0.33);
// Retention grace across multi-output frames before pruning closed panels.
const STALE_AFTER: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
struct PanelPolarity {
    backdrop: BackdropPolarity,
    motion: Animated,
    last_seen: Instant,
}

/// Live per-panel backdrop polarity and crossfade motion for compositor-drawn
/// adaptive glass overlays (switcher, snap layouts, overview pills, performance
/// overlay, rotation button, and remote stream controls).
#[derive(Debug, Default)]
pub struct PanelPolarities {
    entries: HashMap<Id, PanelPolarity>,
}

impl PanelPolarities {
    /// Current animated polarity (`0.0` smoky dark glass / white ink to `1.0`
    /// luminous pearl light glass / dark ink) for `id`.
    #[must_use]
    pub fn polarity(&self, id: Id, look: &Look, now: Instant) -> f32 {
        self.entries.get(&id).map_or_else(
            || fallback_polarity(look),
            |entry| entry.motion.value(now).clamp(0.0, 1.0) as f32,
        )
    }

    /// Feeds a measured backdrop lightness (`0..=255`) for panel `id`.
    pub fn update(
        &mut self,
        id: Id,
        light: u8,
        look: &Look,
        animations: Animations,
        now: Instant,
    ) -> bool {
        let style = style_for_look(look);
        let fallback = f64::from(fallback_polarity(look));
        let entry = self.entries.entry(id).or_insert_with(|| PanelPolarity {
            backdrop: BackdropPolarity::new(),
            motion: Animated::at(fallback),
            last_seen: now,
        });
        entry.last_seen = now;
        let change = entry.backdrop.update_at(&style, light, now);
        apply_change(entry, change, &style, animations, now)
    }

    /// Refreshes liveness for an active panel without altering its polarity.
    pub fn touch(&mut self, id: Id, now: Instant) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.last_seen = now;
        }
    }

    /// Advances any settle-delayed flips whose cooldown elapsed by `now`.
    pub fn tick(&mut self, look: &Look, animations: Animations, now: Instant) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        let style = style_for_look(look);
        let mut changed = false;
        for entry in self.entries.values_mut() {
            let change = entry.backdrop.tick_at(&style, now);
            changed |= apply_change(entry, change, &style, animations, now);
        }
        changed
    }

    /// Prunes entries unseen for longer than `STALE_AFTER`.
    pub fn prune(&mut self, now: Instant) {
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.last_seen) < STALE_AFTER);
    }

    /// Drops all tracked panel polarities (e.g. when glass is disabled).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Whether any compositor glass panel is mid-crossfade at `now`.
    #[must_use]
    pub fn animating(&self, now: Instant) -> bool {
        self.entries.values().any(|entry| !entry.motion.done(now))
    }

    /// Earliest settle deadline among panels waiting out `SWITCH_SETTLE`.
    #[must_use]
    pub fn next_wake(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter_map(|entry| entry.backdrop.next_wake())
            .min()
    }
}

fn fallback_polarity(look: &Look) -> f32 {
    if look.shell_is_dark() { 0.0 } else { 1.0 }
}

fn style_for_look(look: &Look) -> Style {
    Style::new(Choices {
        scheme: if look.shell_is_dark() {
            Scheme::Dark
        } else {
            Scheme::Light
        },
        glass: true,
        ..Choices::default()
    })
}

fn apply_change(
    entry: &mut PanelPolarity,
    change: PolarityChange,
    style: &Style,
    animations: Animations,
    now: Instant,
) -> bool {
    let PolarityChange::Changed { snap } = change else {
        return false;
    };
    let target = if entry.backdrop.dark_ink(style) {
        1.0
    } else {
        0.0
    };
    entry.motion = if snap {
        Animated::at(target)
    } else {
        entry
            .motion
            .toward(target, animations.spring(CROSSFADE), now)
    };
    true
}
