//! How many bits a second the link takes, worked out from how each picture
//! arrived: cut to what got through once pictures start to queue, raised
//! while they go through with time to spare.
//!
//! A picture's first shard waited behind what was sent before it for as long
//! as its delay is over the shortest seen lately (the two clocks differ by an
//! amount that stays the same, so only that difference means anything), and
//! the link took from its first shard to its last to deliver it. Pictures
//! that keep the link busy for longer than a picture's period queue up on
//! the way, and what got through over those is what the link takes.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use super::{
    shards::{self, Recovery},
    wire::{Arrival, Report},
};

const OVERRUNS_TO_CUT: u32 = 3;
/// Floor on queue buildup before a high-rate link is called full, above
/// normal wireless jitter.
const QUEUE_CUT_FLOOR_US: i64 = 8_000;
const QUEUED_LITTLE_US: i64 = 4_000;
/// What got through counts for this long at most when the link is full.
const GOT_THROUGH_OVER: Duration = Duration::from_millis(250);
/// Of what got through, what is asked of the link after a cut, the rest
/// left for the queue to drain.
const BELOW_WHAT_GOT_THROUGH: f64 = 0.85;
/// How long the queue is given to drain after a cut, before pictures that
/// still queue count again.
const DRAINING: Duration = Duration::from_millis(200);
/// How long after a cut the rate is not raised.
const STILL_AFTER_CUT: Duration = Duration::from_millis(500);
const RISE_EVERY: Duration = Duration::from_millis(100);
const RISE_FAR: f64 = 1.06;
const RISE_NEAR: f64 = 0.01;
const NEAR_UNDER: f64 = 0.9;
const NEAR_OVER: f64 = 1.1;
const CUT_REMEMBERED_FOR: Duration = Duration::from_secs(5);
const SHORTEST_FOR: Duration = Duration::from_secs(10);
const MIN_BITS: u64 = 250_000;
/// Bounds per-peer rate-history queues against repeated timestamps.
const MAX_RATE_SAMPLES: usize = 512;

const TELL_UNDER: f64 = 0.92;
const TELL_OVER: f64 = 1.15;
const TELL_RISES_EVERY: Duration = Duration::from_secs(1);

const SHARDS_GIVEN_UP_TOO_MANY: f32 = 0.02;
const SHARDS_LOST_MANY: f32 = 0.01;
const LOSS_COUNTS_FOR: Duration = Duration::from_secs(2);
const CALM_AFTER_LOSS_CUT: Duration = Duration::from_millis(400);
const LOSS_CUT: f64 = 0.85;

const CALM: Recovery = Recovery {
    share: 0.12,
    least: 1,
};
const LOSSY: Recovery = Recovery {
    share: 0.30,
    least: 2,
};

pub struct RateControl {
    bits: u64,
    most: u64,
    period_us: i64,
    shard: usize,
    delays: VecDeque<(Instant, i64)>,
    through: VecDeque<(u32, u64, u64, u32)>,
    last_number: Option<u32>,
    last_came_us: Option<u64>,
    last_queued_us: i64,
    overruns: u32,
    cut: Option<(Instant, u64)>,
    draining_until: Instant,
    last_rise: Instant,
    told: u64,
    told_at: Instant,
    losses: VecDeque<(Instant, u64, u64)>,
    last_got: u64,
    last_lost: u64,
    last_given_up: u64,
    calm_until: Instant,
    lossy: bool,
    queueing: bool,
}

impl RateControl {
    /// From `start` bits a second, never more than `most`, for pictures every
    /// `period` in shards of at most `shard` bytes.
    pub fn new(start: u64, most: u64, period: Duration, shard: usize, now: Instant) -> Self {
        let bits = start.min(most);
        Self {
            bits,
            most,
            period_us: i64::try_from(period.as_micros()).unwrap_or(i64::MAX).max(1),
            shard,
            delays: VecDeque::new(),
            through: VecDeque::new(),
            last_number: None,
            last_came_us: None,
            last_queued_us: 0,
            overruns: 0,
            cut: None,
            draining_until: now,
            last_rise: now,
            told: bits,
            told_at: now,
            losses: VecDeque::new(),
            last_got: 0,
            last_lost: 0,
            last_given_up: 0,
            calm_until: now,
            lossy: false,
            queueing: false,
        }
    }

    pub fn bits(&self) -> u64 {
        self.bits
    }

    /// The recovery shards to send with a picture to get it through what is
    /// lost.
    pub fn overhead(&self) -> Recovery {
        if self.lossy { LOSSY } else { CALM }
    }

    /// A picture was given up on.
    pub fn lost_a_picture(&mut self, now: Instant) {
        self.loss_cut(now);
    }

    fn loss_cut(&mut self, now: Instant) {
        if now >= self.calm_until {
            self.cut_to((self.bits as f64 * LOSS_CUT) as u64, self.bits, now);
            self.calm_until = now + CALM_AFTER_LOSS_CUT;
        }
    }

    fn cut_to(&mut self, bits: u64, took: u64, now: Instant) {
        if bits < self.bits {
            self.bits = bits.clamp(MIN_BITS.min(self.most), self.most);
            self.cut = Some((now, took));
            self.last_rise = now;
        }
    }

    /// The rate the encoder is to be told now, if any: each time it is told,
    /// it starts over.
    pub fn tell_encoder(&mut self, now: Instant) -> Option<u64> {
        let bits = self.bits;
        let fell = (bits as f64) < self.told as f64 * TELL_UNDER;
        let rose = (bits as f64 >= self.told as f64 * TELL_OVER
            || (bits == self.most && bits > self.told))
            && now.duration_since(self.told_at) >= TELL_RISES_EVERY;
        (fell || rose).then(|| {
            self.told = bits;
            self.told_at = now;
            bits
        })
    }

    /// Takes in a report.
    pub fn report(&mut self, report: &Report, now: Instant) {
        if let Some(arrival) = report.arrival
            && self.last_number.is_none_or(|last| arrival.number > last)
        {
            self.last_number = Some(arrival.number);
            self.arrived(&arrival, now);
        }
        self.count_losses(report, now);
    }

    fn arrived(&mut self, arrival: &Arrival, now: Instant) {
        let delay = signed_delta(arrival.first_came_us, arrival.first_sent_us);
        while self
            .delays
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > SHORTEST_FOR)
        {
            self.delays.pop_front();
        }
        while self.delays.back().is_some_and(|(_, late)| *late >= delay) {
            self.delays.pop_back();
        }
        self.delays.push_back((now, delay));
        while self.delays.len() > MAX_RATE_SAMPLES {
            self.delays.pop_front();
        }
        let queued =
            delay.saturating_sub(self.delays.front().map_or(delay, |(_, shortest)| *shortest));
        let busy = i64::try_from(arrival.last_came_us.saturating_sub(arrival.first_came_us))
            .unwrap_or(i64::MAX);

        let queue_limit = (self.period_us / 2).max(QUEUE_CUT_FLOOR_US);
        let span_limit = self.period_us.max(QUEUE_CUT_FLOOR_US * 3 / 2);
        let period_u64 = self.period_us.unsigned_abs();
        // A transient radio pause leaves queued frames that flush out together
        // once the link resumes: frames arrive back-to-back faster than half a
        // period while queue delay falls.
        let draining_burst = self
            .last_came_us
            .is_some_and(|prev| arrival.last_came_us.saturating_sub(prev) < period_u64 / 2)
            && queued < self.last_queued_us.saturating_sub(1_000)
            && busy < self.period_us;
        self.last_came_us = Some(arrival.last_came_us);
        self.last_queued_us = queued;
        let queued_up = queued > queue_limit || queued.saturating_add(busy) > span_limit;
        let overran = queued_up && !draining_burst;
        self.queueing = queued_up;
        if overran {
            self.record_overrun(arrival, period_u64);
        } else {
            self.through.clear();
        }
        if now < self.draining_until {
            return;
        }
        if overran {
            self.overruns = self.overruns.saturating_add(1);
            if self.overruns >= OVERRUNS_TO_CUT {
                self.overruns = 0;
                if let Some(through) = self.got_through() {
                    let bits = self
                        .pictures_going_in((through as f64 * BELOW_WHAT_GOT_THROUGH) as u64)
                        .max(self.bits / 4);
                    self.cut_to(bits, self.pictures_going_in(through).max(bits), now);
                } else {
                    self.cut_to((self.bits as f64 * LOSS_CUT) as u64, self.bits, now);
                }
                self.draining_until = now + DRAINING;
            }
            return;
        }
        self.overruns = 0;
        if queued < QUEUED_LITTLE_US {
            self.rise(arrival.bytes, now);
        }
    }

    fn record_overrun(&mut self, arrival: &Arrival, period_u64: u64) {
        let gap_limit = period_u64.saturating_mul(3);
        if let Some(&(prev_num, prev_sent, prev_came, _)) = self.through.back() {
            if arrival.number == prev_num.saturating_add(1)
                && arrival.first_sent_us.saturating_sub(prev_sent) > gap_limit
            {
                self.through.clear();
                self.overruns = 0;
            } else if arrival.number > prev_num.saturating_add(1)
                && arrival.first_came_us.saturating_sub(prev_came) > gap_limit
            {
                self.through.clear();
            }
        }
        let sent = shards::bytes_through(
            arrival.bytes as usize,
            arrival.shards,
            self.overhead(),
            self.shard,
        );
        self.through.push_back((
            arrival.number,
            arrival.first_sent_us,
            arrival.last_came_us,
            u32::try_from(sent).unwrap_or(u32::MAX),
        ));
        let over = u64::try_from(GOT_THROUGH_OVER.as_micros()).unwrap_or(u64::MAX);
        while self
            .through
            .front()
            .is_some_and(|&(_, _, came, _)| arrival.last_came_us.saturating_sub(came) > over)
        {
            self.through.pop_front();
        }
        while self.through.len() > MAX_RATE_SAMPLES {
            self.through.pop_front();
        }
    }

    fn pictures_going_in(&self, sent: u64) -> u64 {
        let period_us = u128::from(self.period_us.unsigned_abs());
        let max_picture = u128::from(self.most).saturating_mul(period_us) / 8 / 1_000_000;
        let max_budget = usize::try_from(max_picture)
            .ok()
            .map_or(usize::MAX, |bytes| {
                shards::sent_bytes(bytes.saturating_add(1), self.overhead(), self.shard)
                    .saturating_mul(2)
            });
        let budget = (u128::from(sent).saturating_mul(period_us) / 8 / 1_000_000)
            .min(max_budget as u128) as usize;
        let picture = shards::fitting(budget, self.overhead(), self.shard);
        u64::try_from((picture as u128) * 8 * 1_000_000 / period_us).unwrap_or(u64::MAX)
    }

    fn got_through(&self) -> Option<u64> {
        let &(_, _, from, _) = self.through.front()?;
        let &(_, _, to, _) = self.through.back()?;
        let took = u128::from(to.checked_sub(from).filter(|took| *took > 0)?);
        let bytes: u128 = self
            .through
            .iter()
            .skip(1)
            .map(|&(_, _, _, bytes)| u128::from(bytes))
            .sum();
        Some(u64::try_from(bytes * 8 * 1_000_000 / took).unwrap_or(u64::MAX))
    }

    fn rise(&mut self, bytes: u32, now: Instant) {
        let cut = self
            .cut
            .filter(|(at, _)| now.duration_since(*at) < CUT_REMEMBERED_FOR);
        if cut.is_some_and(|(at, _)| now.duration_since(at) < STILL_AFTER_CUT)
            || now.duration_since(self.last_rise) < RISE_EVERY
        {
            return;
        }
        self.last_rise = now;
        let carried = f64::from(bytes) * 8.0 * 1e6 / self.period_us as f64;
        let near = cut.filter(|(_, took)| {
            let took = *took as f64;
            let bits = self.bits as f64;
            bits >= took * NEAR_UNDER && bits <= took * NEAR_OVER && carried <= took * NEAR_OVER
        });
        let raised = match near {
            Some((_, took)) => self.bits.saturating_add((took as f64 * RISE_NEAR) as u64),
            None => (self.bits as f64 * RISE_FAR) as u64,
        };
        self.bits = raised.saturating_add(1).min(self.most);
    }

    fn count_losses(&mut self, report: &Report, now: Instant) {
        let got = report.shards_got.saturating_sub(self.last_got);
        let lost = report.shards_lost.saturating_sub(self.last_lost);
        let given_up = report.shards_given_up.saturating_sub(self.last_given_up);
        (self.last_got, self.last_lost, self.last_given_up) = (
            report.shards_got,
            report.shards_lost,
            report.shards_given_up,
        );
        self.losses
            .push_back((now, got, if self.queueing { 0 } else { lost }));
        while self
            .losses
            .front()
            .is_some_and(|(at, _, _)| now.duration_since(*at) > LOSS_COUNTS_FOR)
        {
            self.losses.pop_front();
        }
        while self.losses.len() > MAX_RATE_SAMPLES {
            self.losses.pop_front();
        }
        let (got_lately, lost_lately) = self
            .losses
            .iter()
            .fold((0_u64, 0_u64), |(got, lost), (_, more, less)| {
                (got.saturating_add(*more), lost.saturating_add(*less))
            });
        self.lossy = share(lost_lately, got_lately) > SHARDS_LOST_MANY;
        if share(given_up, got) > SHARDS_GIVEN_UP_TOO_MANY {
            self.loss_cut(now);
        }
    }
}

fn signed_delta(after: u64, before: u64) -> i64 {
    let fallback = if after >= before { i64::MAX } else { i64::MIN };
    i64::try_from(i128::from(after) - i128::from(before)).unwrap_or(fallback)
}

fn share(part: u64, rest: u64) -> f32 {
    let total = part.saturating_add(rest);
    if total == 0 {
        0.0
    } else {
        part as f32 / total as f32
    }
}

#[cfg(test)]
mod tests;
