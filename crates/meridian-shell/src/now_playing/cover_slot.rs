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
mod tests;
