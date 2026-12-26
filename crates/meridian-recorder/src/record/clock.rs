use std::{collections::VecDeque, time::Duration};

use crate::sound;

/// How much of a frame's interval a frame may come early by and be kept,
/// so that shown a little before its time, it is not left for the next.
const EARLY: u32 = 8;
/// Caps audio packets buffered before the first video frame anchors the
/// recording timeline (~10 s of 20 ms Opus packets).
pub(super) const MAX_PRE_VIDEO_AUDIO_PACKETS: usize = 500;

pub(super) struct FrameClock {
    started_at: Duration,
    interval: Duration,
    origin: Option<Duration>,
    last_raw: Option<Duration>,
    last_at: Option<Duration>,
    due: Option<Duration>,
}

impl FrameClock {
    pub(super) fn new(started_at: Duration, rate: u32) -> Self {
        Self {
            started_at,
            interval: Duration::from_secs(1) / rate.max(1),
            origin: None,
            last_raw: None,
            last_at: None,
            due: None,
        }
    }

    pub(super) fn accept(&mut self, shown: Option<Duration>, now: Duration) -> Option<Duration> {
        let raw = shown.unwrap_or(now);
        if self.last_raw.is_some_and(|last| raw <= last) {
            return None;
        }
        let origin = *self.origin.get_or_insert(raw);
        let at = raw.saturating_sub(origin);
        let early = self.interval / EARLY;
        // Half an interval preserves fractional refresh ratios (such as
        // alternating 2/3 refreshes for 60 fps on 144 Hz) while blocking
        // sub-period catch-up bursts after late frames.
        let min_step = self.interval / 2;
        if self
            .last_at
            .is_some_and(|last| at.saturating_sub(last) < min_step)
        {
            return None;
        }
        if self.due.is_some_and(|due| at.saturating_add(early) < due) {
            return None;
        }
        self.last_raw = Some(raw);
        self.last_at = Some(at);
        self.due = Some(match self.due {
            Some(due) if at < due.saturating_add(self.interval) => due
                .saturating_add(self.interval)
                .max(at.saturating_add(min_step)),
            _ => at.saturating_add(self.interval),
        });
        Some(at)
    }

    pub(super) fn anchored_origin(&self) -> Option<Duration> {
        self.origin
    }

    fn origin(&self) -> Duration {
        self.origin.unwrap_or(self.started_at)
    }

    pub(super) fn align_sound(&self, packet_at: Duration) -> Option<Duration> {
        let origin = self.origin?;
        (packet_at.saturating_add(sound::PACKET_DURATION) > origin)
            .then(|| packet_at.saturating_sub(origin))
    }

    pub(super) fn finish_at(&self, now: Duration) -> Duration {
        now.saturating_sub(self.origin())
    }
}

#[derive(Default)]
pub(super) struct PreOriginAudio {
    pub(super) packets: VecDeque<sound::Packet>,
}

impl PreOriginAudio {
    pub(super) fn push(&mut self, packet: sound::Packet) {
        if self.packets.len() >= MAX_PRE_VIDEO_AUDIO_PACKETS {
            self.packets.pop_front();
        }
        self.packets.push_back(packet);
    }

    pub(super) fn drain_aligned(&mut self, clock: &FrameClock) -> Vec<(Duration, Vec<u8>)> {
        if clock.anchored_origin().is_none() {
            return Vec::new();
        }
        self.packets
            .drain(..)
            .filter_map(|packet| clock.align_sound(packet.at).map(|at| (at, packet.data)))
            .collect()
    }
}
