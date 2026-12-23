use std::{
    collections::HashMap,
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

use super::ConnectError;
use crate::{net::wire::WantedDisplay, panel::Panel, window::Presented};

const SIGNAL_EVERY: Duration = Duration::from_secs(1);
const SIGNAL_BARS: [(u64, f64); 3] = [(20_000, 0.01), (60_000, 0.05), (150_000, 0.2)];

/// How well the stream arrives: worked out from the last round trip to the
/// PC and the share of shards lost since it was last.
pub(super) struct Signal {
    since: Instant,
    got: u64,
    lost: u64,
    pub(super) round_trip_us: Option<u64>,
    bars: Option<u32>,
}

impl Signal {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            since: now,
            got: 0,
            lost: 0,
            round_trip_us: None,
            bars: None,
        }
    }

    pub(super) fn changed(&mut self, now: Instant, got: u64, lost: u64) -> Option<u32> {
        if now.duration_since(self.since) < SIGNAL_EVERY {
            return None;
        }
        self.since = now;
        let (got_now, lost_now) = (got - self.got, lost - self.lost);
        (self.got, self.lost) = (got, lost);
        let round_trip = self.round_trip_us?;
        let lost = if got_now + lost_now == 0 {
            0.0
        } else {
            lost_now as f64 / (got_now + lost_now) as f64
        };
        let below = SIGNAL_BARS
            .iter()
            .position(|&(most_us, most_lost)| round_trip <= most_us && lost <= most_lost);
        let bars = below.map_or(0, |below| (SIGNAL_BARS.len() - below) as u32);
        (self.bars != Some(bars)).then(|| {
            self.bars = Some(bars);
            bars
        })
    }
}

#[derive(Default)]
pub(super) struct Counts {
    pub(super) arrived: u64,
    pub(super) presented: u64,
    pub(super) zero_copy: u64,
    pub(super) replaced: u64,
    pub(super) lines: HashMap<u64, Line>,
}

#[derive(Clone, Copy)]
pub(super) struct Line {
    pub(super) refines: bool,
    pub(super) warming: bool,
    pub(super) told_us: u64,
    pub(super) after_input: u32,
    pub(super) committed_us: u64,
    pub(super) first_us: u64,
    pub(super) last_us: u64,
    pub(super) bytes: usize,
    pub(super) fed_us: u64,
    pub(super) decoded_us: u64,
}

fn ms(from: u64, to: u64) -> f64 {
    (to.cast_signed() - from.cast_signed()) as f64 / 1000.0
}

pub(super) fn write_line(
    log: &mut Option<io::BufWriter<std::fs::File>>,
    number: u64,
    line: Line,
    presented: &Presented,
) -> Result<(), io::Error> {
    let Some(log) = log else {
        return Ok(());
    };
    writeln!(
        log,
        "picture n={number} refines={} at={:.3} told_at={:.3} bytes={} after_input={} first={:.3} last={:.3} fed={:.3} decoded={:.3} committed={:.3} shown={:.3} zero_copy={} discarded={}",
        u8::from(line.refines),
        presented.shown_us as f64 / 1000.0,
        line.told_us as f64 / 1000.0,
        line.bytes,
        line.after_input,
        ms(line.told_us, line.first_us),
        ms(line.told_us, line.last_us),
        ms(line.told_us, line.fed_us),
        ms(line.told_us, line.decoded_us),
        ms(line.told_us, line.committed_us),
        ms(line.told_us, presented.shown_us),
        u8::from(presented.zero_copy),
        u8::from(presented.discarded),
    )?;
    log.flush()
}

pub(super) fn open_log(
    path: Option<&Path>,
) -> Result<Option<io::BufWriter<std::fs::File>>, ConnectError> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(path
        .map(|path| {
            std::fs::File::options()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(path)
                .map(io::BufWriter::new)
        })
        .transpose()?)
}

pub(super) struct Trial {
    pub(super) panel: Panel,
    pub(super) parts: &'static [(u32, u32)],
    pub(super) at: usize,
    pub(super) millihertz: u32,
    pub(super) choosing_quality: bool,
    pub(super) awaiting_accept: bool,
    pub(super) encode_us: Vec<u32>,
    pub(super) decode_us: Vec<u32>,
    pub(super) since: Option<Instant>,
}

const TRIAL_PICTURES: usize = 4;
/// How long to wait for them, for what is slow at telling.
const TRIAL_FOR: Duration = Duration::from_secs(2);

impl Trial {
    pub(super) fn record_encode(&mut self, took_us: u32) {
        if !self.awaiting_accept {
            self.encode_us.push(took_us);
        }
    }

    pub(super) fn record_decode(&mut self, took_us: u32, warming: bool) {
        if !self.awaiting_accept && !warming {
            self.decode_us.push(took_us);
        }
    }

    pub(super) fn accepted(&mut self) -> bool {
        if !self.awaiting_accept {
            return false;
        }
        self.awaiting_accept = false;
        self.encode_us.clear();
        self.decode_us.clear();
        self.since = None;
        true
    }

    pub(super) fn judge(&mut self, now: Instant) -> Option<Verdict> {
        if self.awaiting_accept {
            return None;
        }
        let since = *self.since.get_or_insert(now);
        let enough =
            self.encode_us.len() >= TRIAL_PICTURES && self.decode_us.len() >= TRIAL_PICTURES;
        if !enough && now.duration_since(since) < TRIAL_FOR {
            return None;
        }
        let period_us = 1_000_000_000 / u64::from(self.millihertz.max(1));
        // Each is on a thread of its own and need not fit in with the other, so
        // each has a whole refresh; a little over is made up by the pictures that
        // are not on their own being cheaper.
        let most = u32::try_from(period_us * 5 / 4).unwrap_or(u32::MAX);
        let keeps_up = |times: &mut Vec<u32>| {
            times.sort_unstable();
            times
                .get(times.len() / 2)
                .is_none_or(|&middle| middle <= most)
        };
        let (encoding, decoding) = (keeps_up(&mut self.encode_us), keeps_up(&mut self.decode_us));
        tracing::info!(
            encode = ?self.encode_us,
            decode = ?self.decode_us,
            "{:?} of the panel, in {most} us",
            self.parts[self.at],
        );
        let last = self.at + 1 == self.parts.len();
        if (encoding && decoding) || last {
            // Sharper pictures are worth it while encoding leaves half a refresh
            // for everything else a picture goes through on its way.
            let sharper_fits = self
                .encode_us
                .get(self.encode_us.len() / 2)
                .is_none_or(|&middle| u64::from(middle) <= period_us / 2);
            return Some(if self.choosing_quality && !sharper_fits {
                Verdict::Faster
            } else {
                Verdict::Stay
            });
        }
        self.at += 1;
        let Some(&part) = self.parts.get(self.at) else {
            return Some(Verdict::Stay);
        };
        self.awaiting_accept = true;
        self.encode_us.clear();
        self.decode_us.clear();
        self.since = None;
        Some(Verdict::Fit(self.panel.wanted(part, self.millihertz)))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Stay,
    Faster,
    Fit(WantedDisplay),
}

#[cfg(test)]
mod tests {
    use wayland_client::protocol::wl_output::Transform;

    use super::*;

    fn bars_after(signal: &mut Signal, round_trip_us: u64, got: u64, lost: u64) -> Option<u32> {
        signal.round_trip_us = Some(round_trip_us);
        let now = signal.since + SIGNAL_EVERY;
        signal.changed(now, signal.got + got, signal.lost + lost)
    }

    #[test]
    fn bars_fall_with_the_round_trip_and_the_shards_lost() {
        let mut signal = Signal::new(Instant::now());
        assert_eq!(bars_after(&mut signal, 5_000, 1000, 0), Some(3));
        assert_eq!(bars_after(&mut signal, 6_000, 1000, 2), None);
        assert_eq!(bars_after(&mut signal, 40_000, 1000, 0), Some(2));
        assert_eq!(bars_after(&mut signal, 5_000, 900, 100), Some(1));
        assert_eq!(bars_after(&mut signal, 400_000, 0, 0), Some(0));
    }

    #[test]
    fn no_bars_are_told_before_a_round_trip_or_a_second() {
        let started = Instant::now();
        let mut signal = Signal::new(started);
        assert_eq!(signal.changed(started + SIGNAL_EVERY, 10, 0), None);
        signal.round_trip_us = Some(5_000);
        assert_eq!(signal.changed(started + SIGNAL_EVERY, 20, 0), None);
        assert_eq!(signal.changed(started + 2 * SIGNAL_EVERY, 30, 0), Some(3));
    }

    fn tablet_trial(parts: &'static [(u32, u32)]) -> Trial {
        Trial {
            panel: Panel {
                name: "DSI-1".to_owned(),
                width: 2880,
                height: 1800,
                scale: 240,
                millihertz: 120_000,
                turn: Transform::_270,
            },
            parts,
            at: 0,
            millihertz: 120_000,
            choosing_quality: true,
            awaiting_accept: false,
            encode_us: Vec::new(),
            decode_us: Vec::new(),
            since: None,
        }
    }

    #[test]
    fn trial_ignores_warmup_decode_and_samples_before_accept() {
        let now = Instant::now();
        let mut trial = tablet_trial(&[(1, 1), (3, 4), (1, 2)]);
        // Initial size fails encode -> steps down to 3/4 and awaits Accepted.
        for _ in 0..TRIAL_PICTURES {
            trial.record_encode(15_000);
            trial.record_decode(30_000, true);
            trial.record_decode(3_000, false);
        }
        assert!(matches!(trial.judge(now), Some(Verdict::Fit(_))));
        assert!(trial.awaiting_accept);
        // Stale samples from the old size must be ignored until Accepted.
        for _ in 0..TRIAL_PICTURES {
            trial.record_encode(15_000);
            trial.record_decode(15_000, false);
        }
        assert_eq!(trial.judge(now + TRIAL_FOR * 2), None);
        assert!(trial.accepted());
        assert!(!trial.accepted());
        // Warmup V4L2 buffer-allocation frames (30 ms) must not trigger downgrade.
        for _ in 0..TRIAL_PICTURES {
            trial.record_decode(30_000, true);
        }
        for _ in 0..TRIAL_PICTURES {
            trial.record_encode(3_500);
            trial.record_decode(2_900, false);
        }
        assert_eq!(trial.judge(now + TRIAL_FOR * 3), Some(Verdict::Stay));
    }
}
