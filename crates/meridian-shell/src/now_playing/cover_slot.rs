//! Revision-guarded cover art transition state for Now Playing.

use meridian_toolkit::style::Color;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ActiveCover<T> {
    pub(super) generation: u64,
    pub(super) payload: T,
    pub(super) color: Option<Color>,
    pub(super) decoded_card_px: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CoverDecision {
    Keep,
    Load {
        generation: u64,
        url: String,
        entry: String,
        player: String,
        card_px: u32,
        small_px: u32,
    },
    ScheduleClear {
        generation: u64,
    },
    Cleared,
}

#[derive(Debug)]
pub(super) struct CoverSlot<T> {
    generation: u64,
    url: String,
    player: String,
    track_key: String,
    entry: String,
    active: Option<ActiveCover<T>>,
    last_color: Color,
    pending_card_px: u32,
}

impl<T> Default for CoverSlot<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            url: String::new(),
            player: String::new(),
            track_key: String::new(),
            entry: String::new(),
            active: None,
            last_color: [0.0; 4],
            pending_card_px: 0,
        }
    }
}

impl<T> CoverSlot<T> {
    pub(super) fn active(&self) -> Option<&ActiveCover<T>> {
        self.active.as_ref()
    }

    pub(super) fn last_color(&self) -> Color {
        self.last_color
    }

    /// Reconciles the currently shown track and display pixel targets,
    /// returning whether to start a new off-thread decode, arm a grace clear
    /// timer, or keep the current cover untouched.
    pub(super) fn sync(
        &mut self,
        player: &str,
        entry: &str,
        url: &str,
        track_key: &str,
        card_px: u32,
        small_px: u32,
    ) -> CoverDecision {
        let same_player = !player.is_empty() && player == self.player;
        let same_url = url == self.url;
        let same_track = track_key == self.track_key;
        let file_reused = same_url
            && !same_track
            && url
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"));
        let needs_higher_res = !url.is_empty()
            && self
                .active
                .as_ref()
                .is_some_and(|active| card_px > active.decoded_card_px)
            && card_px > self.pending_card_px;

        if same_player && same_url && !file_reused && !needs_higher_res {
            return CoverDecision::Keep;
        }

        self.player.clear();
        self.player.push_str(player);
        self.entry.clear();
        self.entry.push_str(entry);
        self.url.clear();
        self.url.push_str(url);
        self.track_key.clear();
        self.track_key.push_str(track_key);
        self.generation = self.generation.wrapping_add(1);

        if url.is_empty() {
            self.pending_card_px = 0;
            if same_player && self.active.is_some() {
                return CoverDecision::ScheduleClear {
                    generation: self.generation,
                };
            }
            self.active = None;
            return CoverDecision::Cleared;
        }

        self.pending_card_px = card_px;
        CoverDecision::Load {
            generation: self.generation,
            url: url.to_owned(),
            entry: entry.to_owned(),
            player: player.to_owned(),
            card_px,
            small_px,
        }
    }

    /// Re-requests the current cover at higher resolution when the display
    /// scale increases, keeping the previous cover visible until ready.
    pub(super) fn on_scale_changed(&mut self, card_px: u32, small_px: u32) -> CoverDecision {
        if self.url.is_empty() || self.player.is_empty() {
            return CoverDecision::Keep;
        }
        let current_px = self
            .active
            .as_ref()
            .map_or(self.pending_card_px, |active| active.decoded_card_px);
        if card_px <= current_px.max(self.pending_card_px) {
            return CoverDecision::Keep;
        }
        self.generation = self.generation.wrapping_add(1);
        self.pending_card_px = card_px;
        CoverDecision::Load {
            generation: self.generation,
            url: self.url.clone(),
            entry: self.entry.clone(),
            player: self.player.clone(),
            card_px,
            small_px,
        }
    }

    /// Applies an off-thread cover completion if `generation` is still current.
    /// Returns `true` when state changed.
    pub(super) fn finish_load(
        &mut self,
        generation: u64,
        decoded_card_px: u32,
        loaded: Option<(T, Option<Color>)>,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending_card_px = 0;
        match loaded {
            Some((payload, color)) => {
                if let Some(color) = color {
                    self.last_color = color;
                }
                self.active = Some(ActiveCover {
                    generation,
                    payload,
                    color,
                    decoded_card_px,
                });
            }
            None => {
                self.active = None;
            }
        }
        true
    }

    /// Clears the retained cover after the transient empty-art grace window if
    /// no newer cover request superseded `generation`.
    pub(super) fn finish_clear(&mut self, generation: u64) -> bool {
        if generation != self.generation || !self.url.is_empty() {
            return false;
        }
        self.active.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_track_skip_retains_previous_cover_and_discards_stale_completions() {
        let mut slot = CoverSlot::<&str>::default();

        let CoverDecision::Load {
            generation: gen_a, ..
        } = slot.sync("p1", "app", "https://ex/a.jpg", "t1", 560, 96)
        else {
            panic!("expected load for track A");
        };
        assert!(slot.finish_load(gen_a, 560, Some(("cover-a", Some([0.2, 0.3, 0.4, 1.0])))));
        assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

        // Skip rapidly B -> C while B has not finished yet.
        let CoverDecision::Load {
            generation: gen_b, ..
        } = slot.sync("p1", "app", "https://ex/b.jpg", "t2", 560, 96)
        else {
            panic!("expected load for track B");
        };
        // Previous cover stays displayed smoothly while B loads.
        assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

        let CoverDecision::Load {
            generation: gen_c, ..
        } = slot.sync("p1", "app", "https://ex/c.jpg", "t3", 560, 96)
        else {
            panic!("expected load for track C");
        };
        assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

        // Out-of-order completion from B must be discarded.
        assert!(!slot.finish_load(gen_b, 560, Some(("cover-b", None))));
        assert_eq!(slot.active().map(|c| c.payload), Some("cover-a"));

        // Even skipping back to A rejects an older A generation.
        assert!(!slot.finish_load(gen_a, 560, Some(("stale-a", None))));

        // Current track C completion swaps in cleanly.
        assert!(slot.finish_load(gen_c, 560, Some(("cover-c", None))));
        assert_eq!(slot.active().map(|c| c.payload), Some("cover-c"));
    }

    #[test]
    fn transient_empty_art_retains_cover_until_grace_expires_or_next_cover_arrives() {
        let mut slot = CoverSlot::<&str>::default();
        let CoverDecision::Load { generation: g1, .. } =
            slot.sync("p1", "app", "file:///tmp/1.png", "t1", 280, 48)
        else {
            panic!("expected load");
        };
        slot.finish_load(g1, 280, Some(("img-1", None)));

        // Same player briefly emits empty artUrl during track switch -> retain img-1.
        let CoverDecision::ScheduleClear {
            generation: clear_gen,
        } = slot.sync("p1", "app", "", "t2", 280, 48)
        else {
            panic!("expected deferred clear");
        };
        assert_eq!(slot.active().map(|c| c.payload), Some("img-1"));

        // New cover arrives before grace fires -> old clear becomes a no-op.
        let CoverDecision::Load { generation: g2, .. } =
            slot.sync("p1", "app", "file:///tmp/2.png", "t2", 280, 48)
        else {
            panic!("expected load");
        };
        assert!(!slot.finish_clear(clear_gen));
        assert_eq!(slot.active().map(|c| c.payload), Some("img-1"));
        slot.finish_load(g2, 280, Some(("img-2", None)));
        assert_eq!(slot.active().map(|c| c.payload), Some("img-2"));

        // Switching to a different player with no art clears immediately.
        assert_eq!(
            slot.sync("p2", "other", "", "t3", 280, 48),
            CoverDecision::Cleared
        );
        assert!(slot.active().is_none());
    }

    #[test]
    fn scale_increase_and_reused_file_url_trigger_reload_without_blanking() {
        let mut slot = CoverSlot::<&str>::default();
        let CoverDecision::Load { generation: g1, .. } =
            slot.sync("p1", "app", "file:///tmp/cover.png", "t1", 280, 48)
        else {
            panic!("expected load");
        };
        slot.finish_load(g1, 280, Some(("1x-cover", None)));

        // Moving to 2x HiDPI triggers re-decode while retaining 1x cover.
        let CoverDecision::Load {
            generation: g2,
            card_px,
            small_px,
            ..
        } = slot.on_scale_changed(560, 96)
        else {
            panic!("expected 2x reload");
        };
        assert_eq!((card_px, small_px), (560, 96));
        assert_eq!(slot.active().map(|c| c.payload), Some("1x-cover"));
        slot.finish_load(g2, 560, Some(("2x-cover", None)));
        assert_eq!(slot.active().map(|c| c.payload), Some("2x-cover"));

        // Same file:// URL on a new track reloads in place.
        assert!(matches!(
            slot.sync("p1", "app", "file:///tmp/cover.png", "t2", 560, 96),
            CoverDecision::Load { .. }
        ));
    }
}
