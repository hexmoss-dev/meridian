//! Playback timeline tracking and smooth scrubbing state for Now Playing.

use std::time::{Duration, Instant};

use meridian_mpris::Playing;

/// Grace window after releasing a seek during which stale or pre-flush
/// `Position` replies from slow players cannot snap the scrubber back.
const SEEK_SETTLE_GRACE: Duration = Duration::from_millis(750);

type TrackKey = (String, String, String, String, i64);

pub(super) struct Timeline {
    position: (i64, Instant),
    playing: bool,
    length: i64,
    rate: f64,
    jumps: u64,
    seeking: Option<f32>,
    seek_grace_until: Option<Instant>,
    position_gen: u64,
    track_key: TrackKey,
}

impl Timeline {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            position: (0, now),
            playing: false,
            length: 0,
            rate: 1.0,
            jumps: 0,
            seeking: None,
            seek_grace_until: None,
            position_gen: 0,
            track_key: TrackKey::default(),
        }
    }

    pub(super) fn position_gen(&self) -> u64 {
        self.position_gen
    }

    pub(super) fn should_poll(&self, now: Instant) -> bool {
        self.seeking.is_none() && !self.in_seek_grace(now)
    }

    /// Reconciles player property updates and returns whether the caller
    /// should query `Position` over D-Bus.
    pub(super) fn on_player_changed(
        &mut self,
        playing: Option<&Playing>,
        jumps: u64,
        seeked: Option<(i64, Instant)>,
        open: bool,
        now: Instant,
    ) -> bool {
        let next_key = track_key(playing);
        let track_changed = next_key != self.track_key;
        let next_playing = playing.is_some_and(|p| p.playing);
        let next_length = playing.map_or(0, |p| p.length.max(0));
        let next_rate = playing.map_or(1.0, Playing::rate);
        let state_flipped = next_playing != self.playing;
        let rate_changed = (next_rate - self.rate).abs() > 1e-4;

        if track_changed {
            self.track_key = next_key;
            self.position = (0, now);
            self.seeking = None;
            self.seek_grace_until = None;
            self.position_gen = self.position_gen.wrapping_add(1);
        } else if state_flipped || rate_changed {
            let current = self.extrapolated(now);
            self.position = (current, now);
        }

        self.playing = next_playing;
        self.length = next_length;
        self.rate = next_rate;

        let jumped = jumps != self.jumps;
        self.jumps = jumps;
        let mut need_seek_poll = false;
        if jumped && self.seeking.is_none() {
            if let Some((pos, at)) = seeked {
                self.position = (self.clamp(pos), at);
                self.seek_grace_until = None;
            } else {
                need_seek_poll = true;
            }
        }

        open && self.should_poll(now)
            && (track_changed || need_seek_poll || (state_flipped && self.playing))
    }

    /// Re-anchors the timeline when an optimistic play/pause toggle updates
    /// the displayed playback state before D-Bus confirms it.
    pub(super) fn set_optimistic_playing(&mut self, playing: bool, now: Instant) {
        if playing == self.playing {
            return;
        }
        let current = self.extrapolated(now);
        self.position = (current, now);
        self.playing = playing;
    }

    /// Handles a slider drag or release event. Returns `Some(microseconds)`
    /// only when a seek should be committed over D-Bus (on release or step).
    pub(super) fn on_seek(
        &mut self,
        share: f32,
        held: bool,
        can_seek: bool,
        now: Instant,
    ) -> Option<i64> {
        if !can_seek || self.length <= 0 {
            self.seeking = None;
            return None;
        }
        let clamped = share.clamp(0.0, 1.0);
        if held {
            self.seeking = Some(clamped);
            return None;
        }
        let target = self.clamp((f64::from(clamped) * self.length as f64).round() as i64);
        self.seeking = None;
        self.position = (target, now);
        self.position_gen = self.position_gen.wrapping_add(1);
        self.seek_grace_until = Some(now + SEEK_SETTLE_GRACE);
        Some(target)
    }

    /// Accepts an asynchronous `Position` reply if it matches the current
    /// generation and is not superseded by an active scrub or post-seek grace.
    pub(super) fn on_position_reply(&mut self, generation: u64, pos: i64, now: Instant) -> bool {
        if generation != self.position_gen || !self.should_poll(now) {
            return false;
        }
        self.position = (self.clamp(pos), now);
        true
    }

    pub(super) fn on_skip(&mut self, now: Instant) {
        self.position = (0, now);
        self.seeking = None;
        self.seek_grace_until = None;
        self.position_gen = self.position_gen.wrapping_add(1);
    }

    pub(super) fn cancel_scrub(&mut self) {
        self.seeking = None;
    }

    /// Returns `(displayed_microseconds, length, slider_share)` for rendering.
    pub(super) fn displayed(&self, now: Instant) -> (i64, i64, f32) {
        if let Some(share) = self.seeking {
            let pos = if self.length > 0 {
                self.clamp((f64::from(share) * self.length as f64).round() as i64)
            } else {
                0
            };
            return (pos, self.length, share);
        }
        let pos = self.extrapolated(now);
        let share = if self.length > 0 {
            (pos as f32 / self.length as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (pos, self.length, share)
    }

    fn extrapolated(&self, now: Instant) -> i64 {
        let (said, at) = self.position;
        let delta = if self.playing {
            let elapsed_us =
                i64::try_from(now.saturating_duration_since(at).as_micros()).unwrap_or(i64::MAX);
            (elapsed_us as f64 * self.rate) as i64
        } else {
            0
        };
        self.clamp(said.saturating_add(delta))
    }

    fn clamp(&self, pos: i64) -> i64 {
        if self.length > 0 {
            pos.clamp(0, self.length)
        } else {
            pos.max(0)
        }
    }

    fn in_seek_grace(&self, now: Instant) -> bool {
        self.seek_grace_until.is_some_and(|until| now < until)
    }
}

fn track_key(playing: Option<&Playing>) -> TrackKey {
    playing
        .map(|p| {
            (
                p.player.clone(),
                p.track_id.clone(),
                p.title.clone(),
                p.artist.clone(),
                p.length.max(0),
            )
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, length: i64, can_seek: bool) -> Playing {
        Playing {
            player: "org.mpris.MediaPlayer2.firefox".to_owned(),
            identity: "Firefox".to_owned(),
            desktop_entry: "org.mozilla.firefox".to_owned(),
            track_id: format!("/track/{title}"),
            title: title.to_owned(),
            artist: "Artist".to_owned(),
            playing: true,
            can_play_pause: true,
            can_seek,
            length,
            rate_millis: 1000,
            ..Playing::default()
        }
    }

    #[test]
    fn scrubbing_updates_display_without_flooding_dbus_or_jumping_back() {
        let t0 = Instant::now();
        let mut timeline = Timeline::new(t0);
        let song = track("Song A", 200_000_000, true);
        assert!(timeline.on_player_changed(Some(&song), 0, None, true, t0));
        let pre_seek_gen = timeline.position_gen();
        assert!(timeline.on_position_reply(pre_seek_gen, 20_000_000, t0));

        // Dragging updates displayed time live without committing D-Bus seeks.
        let t1 = t0 + Duration::from_millis(50);
        assert_eq!(timeline.on_seek(0.25, true, true, t1), None);
        assert_eq!(timeline.displayed(t1), (50_000_000, 200_000_000, 0.25));
        assert_eq!(timeline.on_seek(0.75, true, true, t1), None);
        assert_eq!(timeline.displayed(t1), (150_000_000, 200_000_000, 0.75));

        // Stale position replies during drag are ignored.
        assert!(!timeline.on_position_reply(pre_seek_gen, 21_000_000, t1));
        assert_eq!(timeline.displayed(t1).0, 150_000_000);

        // Releasing commits once and ignores stale pre-seek replies and grace-window polls.
        let t2 = t1 + Duration::from_millis(20);
        assert_eq!(timeline.on_seek(0.75, false, true, t2), Some(150_000_000));
        assert!(!timeline.on_position_reply(pre_seek_gen, 22_000_000, t2));
        assert!(!timeline.on_position_reply(timeline.position_gen(), 22_000_000, t2));
        assert_eq!(timeline.displayed(t2).0, 150_000_000);

        // After the settle grace passes, fresh replies are accepted again.
        let t3 = t2 + SEEK_SETTLE_GRACE + Duration::from_millis(10);
        assert!(timeline.on_position_reply(timeline.position_gen(), 151_000_000, t3));
        assert_eq!(timeline.displayed(t3).0, 151_000_000);
    }

    #[test]
    fn seek_respects_can_seek_and_zero_length() {
        let t0 = Instant::now();
        let mut timeline = Timeline::new(t0);
        let unseekable = track("Live", 200_000_000, false);
        timeline.on_player_changed(Some(&unseekable), 0, None, true, t0);
        assert_eq!(timeline.on_seek(0.5, false, false, t0), None);
        assert_eq!(timeline.displayed(t0).0, 0);

        let unknown_len = track("Stream", 0, true);
        timeline.on_player_changed(Some(&unknown_len), 0, None, true, t0);
        assert_eq!(timeline.on_seek(0.5, false, true, t0), None);
        assert_eq!(timeline.displayed(t0), (0, 0, 0.0));
    }

    #[test]
    fn track_change_resets_position_and_rate_scales_progression() {
        let t0 = Instant::now();
        let mut timeline = Timeline::new(t0);
        let mut fast = track("Fast", 200_000_000, true);
        fast.rate_millis = 2000;
        timeline.on_player_changed(Some(&fast), 0, None, true, t0);
        let rev = timeline.position_gen();
        timeline.on_position_reply(rev, 10_000_000, t0);

        // 5 seconds elapsed at 2.0x rate => +10 seconds => 20s.
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(timeline.displayed(t1).0, 20_000_000);

        // Switching to a new track with the same length resets to 0 and invalidates stale replies.
        let next = track("Next", 200_000_000, true);
        assert!(timeline.on_player_changed(Some(&next), 0, None, true, t1));
        assert_eq!(timeline.displayed(t1).0, 0);
        assert!(!timeline.on_position_reply(rev, 20_000_000, t1));
    }

    #[test]
    fn seeked_signal_updates_position_and_ends_grace_immediately() {
        let t0 = Instant::now();
        let mut timeline = Timeline::new(t0);
        let song = track("Song", 200_000_000, true);
        timeline.on_player_changed(Some(&song), 0, None, true, t0);
        assert_eq!(timeline.on_seek(0.5, false, true, t0), Some(100_000_000));

        let t1 = t0 + Duration::from_millis(80);
        let should_poll =
            timeline.on_player_changed(Some(&song), 1, Some((99_500_000, t1)), true, t1);
        assert!(
            !should_poll,
            "Seeked signal already supplied exact position"
        );
        assert_eq!(timeline.displayed(t1).0, 99_500_000);
    }
}
