use super::*;

const START: u64 = 20_000_000;
const PERIOD: Duration = Duration::from_micros(11_111);
const SHARD: usize = shards::SHARD_BYTES;
const QUEUE_US: f64 = 50_000.0;

struct Link {
    start: Instant,
    sent: u32,
    free_us: f64,
    base_us: f64,
    got: u64,
    lost: u64,
}

impl Link {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            sent: 0,
            free_us: 0.0,
            base_us: 1500.0,
            got: 0,
            lost: 0,
        }
    }

    /// Sends the next picture, of the rate's share up to what the content
    /// needs, `jitter_us` added to when it arrives; what the client says.
    fn send(
        &mut self,
        rate: &RateControl,
        capacity: f64,
        needs: u64,
        jitter_us: f64,
    ) -> (Report, Instant) {
        let at_us = f64::from(self.sent) * PERIOD.as_micros() as f64;
        let bytes = (rate.bits() / 90).min(needs) / 8;
        let (originals, recovery) = shards::counts(bytes as usize, rate.overhead(), SHARD);
        let each = shards::sent_bytes(bytes as usize, rate.overhead(), SHARD) as f64
            / (originals + recovery) as f64;
        let starts = self.free_us.max(at_us);
        let room = (QUEUE_US - (starts - at_us)) * capacity / 8e6;
        let came = ((room / each).floor().max(0.0) as usize).min(originals + recovery);
        let number = self.sent;
        self.sent += 1;
        let sent = came as f64 * each;
        let pace = rate.bits() as f64 * 4.0;
        let sending_us = sent * 8.0 / pace * 1e6;
        let on_link_us = sent * 8.0 / capacity * 1e6;
        let done = (starts + on_link_us).max(at_us + sending_us);
        self.free_us = done;
        let first_came = starts + self.base_us + jitter_us + each * 8.0 / capacity * 1e6;
        let last_came = done + self.base_us + jitter_us;
        self.got += came as u64;
        self.lost += (originals + recovery - came) as u64;
        let whole = came >= originals;
        let report = Report {
            good: whole.then_some(number),
            lost: (!whole).then_some(number),
            shards_got: self.got,
            shards_lost: self.lost,
            arrival: (came > 0).then(|| Arrival {
                number,
                first_sent_us: at_us as u64 + 1_000_000,
                first_came_us: first_came as u64 + 5_000_000,
                last_came_us: last_came as u64 + 5_000_000,
                bytes: u32::try_from(bytes).unwrap(),
                shards: u16::try_from(came).unwrap(),
            }),
            ..Report::default()
        };
        let heard = self.start + Duration::from_micros((last_came + self.base_us) as u64);
        (report, heard)
    }
}

fn run(
    rate: &mut RateControl,
    link: &mut Link,
    pictures: u32,
    capacity: f64,
    jitter: impl Fn(u32) -> f64,
) -> Vec<u64> {
    (0..pictures)
        .map(|at| {
            let (report, heard) = link.send(rate, capacity, u64::MAX, jitter(at));
            rate.report(&report, heard);
            rate.bits()
        })
        .collect()
}

#[test]
fn a_link_with_room_raises_the_rate_to_the_most_in_seconds() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, link.start);
    let bits = run(&mut rate, &mut link, 180, 200e6, |_| 0.0);
    assert_eq!(bits.last(), Some(&(START * 2)));
}

#[test]
fn a_link_cut_to_a_third_is_followed_within_a_few_pictures() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, link.start);
    run(&mut rate, &mut link, 270, 120e6, |_| 0.0);
    assert_eq!(rate.bits(), START * 2);
    let capacity = START as f64 * 2.0 / 3.0;
    let bits = run(&mut rate, &mut link, 30, capacity, |_| 0.0);
    let under = bits.iter().position(|&bits| (bits as f64) < capacity);
    // Three pictures overrun before the cut, and those queued before it
    // was heard of take a few more to arrive.
    assert!(under.is_some_and(|at| at <= 6), "{bits:?}");
    // And it stays under while the queue drains.
    let bits = run(&mut rate, &mut link, 90, capacity, |_| 0.0);
    assert!(
        bits.iter().all(|&bits| (bits as f64) < capacity * 1.05),
        "{bits:?}"
    );
}

#[test]
fn a_link_thinner_than_a_few_megabits_is_followed_down_too() {
    let start = 4_500_000;
    let mut link = Link::new();
    let mut rate = RateControl::new(start, start * 2, PERIOD, SHARD, link.start);
    let capacity = 1.5e6;
    run(&mut rate, &mut link, 90, capacity, |_| 0.0);
    let bits = run(&mut rate, &mut link, 90, capacity, |_| 0.0);
    assert!(
        bits.iter().all(|&bits| (bits as f64) < capacity),
        "{bits:?}"
    );
}

#[test]
fn small_pictures_filling_a_thin_link_are_cut_to_what_their_shards_take_of_it() {
    let start = 4_500_000;
    let mut link = Link::new();
    let mut rate = RateControl::new(start, start * 2, PERIOD, SHARD, link.start);
    let capacity = 1.2e6;
    // A window moving, its pictures under a shard each, which go with a
    // recovery shard: twice their bytes. Over the last second, as the
    // rate rises to the link and is cut again.
    let mut sent = 0.0;
    for at in 0..360 {
        let (report, heard) = link.send(&rate, capacity, 900 * 8, 0.0);
        rate.report(&report, heard);
        if at >= 270 {
            let picture = (rate.bits() / 90 / 8) as usize;
            sent += shards::sent_bytes(picture, rate.overhead(), SHARD) as f64 * 8.0;
        }
    }
    assert!(
        (capacity * 0.6..capacity).contains(&sent),
        "{} bits a second of pictures, {sent} sent",
        rate.bits()
    );
}

#[test]
fn a_link_too_thin_for_any_picture_to_come_whole_is_followed_down() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START, PERIOD, SHARD, link.start);
    run(&mut rate, &mut link, 90, 200e6, |_| 0.0);
    // Under a third of the rate: pictures of many shards lose most of
    // them once the queue is full, and none comes whole.
    let capacity = START as f64 / 3.5;
    let bits = run(&mut rate, &mut link, 45, capacity, |_| 0.0);
    assert!(
        bits.iter().skip(20).all(|&bits| (bits as f64) < capacity),
        "{bits:?}"
    );
}

#[test]
fn arrivals_spread_by_a_few_milliseconds_never_cut_the_rate() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, link.start);
    // Up to four milliseconds late, in no order.
    let bits = run(&mut rate, &mut link, 900, 200e6, |at| {
        f64::from(at * 37 % 41) * 100.0
    });
    assert!(bits.windows(2).all(|pair| pair[1] >= pair[0]), "{bits:?}");
    assert_eq!(rate.bits(), START * 2);
}

#[test]
fn after_a_cut_the_rate_comes_back_near_it_slowly() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 4, PERIOD, SHARD, link.start);
    let capacity = START as f64 * 1.5;
    run(&mut rate, &mut link, 900, capacity, |_| 0.0);
    // Over ten seconds it stays near what the link takes, never far over.
    let bits = run(&mut rate, &mut link, 900, capacity, |_| 0.0);
    let mean = bits.iter().sum::<u64>() as f64 / bits.len() as f64;
    assert!(mean > capacity * 0.6 && mean < capacity, "{mean}");
    assert!(
        bits.iter().all(|&bits| (bits as f64) < capacity * 1.2),
        "{bits:?}"
    );
}

#[test]
fn a_link_back_whole_after_a_step_down_is_taken_up_again_in_seconds() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, link.start);
    run(&mut rate, &mut link, 270, 120e6, |_| 0.0);
    let thin = START as f64 / 6.0;
    run(&mut rate, &mut link, 270, thin, |_| 0.0);
    assert!((rate.bits() as f64) < thin, "{}", rate.bits());
    let bits = run(&mut rate, &mut link, 720, 120e6, |_| 0.0);
    assert_eq!(bits.last(), Some(&(START * 2)), "{bits:?}");
}

#[test]
fn shards_a_full_link_drops_send_no_more_recovery_shards() {
    let start = 4_500_000;
    let mut link = Link::new();
    let mut rate = RateControl::new(start, start * 2, PERIOD, SHARD, link.start);
    run(&mut rate, &mut link, 270, 120e6, |_| 0.0);
    let thin = 1e6;
    let mut sent = 0.0;
    for at in 0..270 {
        let (report, heard) = link.send(&rate, thin, 5_000 * 8, 0.0);
        rate.report(&report, heard);
        assert_eq!(rate.overhead(), CALM, "picture {at}");
        if at >= 90 {
            let picture = (rate.bits() / 90).min(5_000 * 8) as usize / 8;
            sent += shards::sent_bytes(picture, rate.overhead(), SHARD) as f64 * 8.0 / 2.0;
        }
    }
    assert!(sent < thin, "{sent} bits a second sent");
}

#[test]
fn the_encoder_hears_of_falls_at_once_and_of_rises_gathered() {
    let now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    assert_eq!(rate.tell_encoder(now), None);
    rate.bits = START * 105 / 100;
    assert_eq!(rate.tell_encoder(now + TELL_RISES_EVERY), None);
    rate.bits = START * 12 / 10;
    assert_eq!(rate.tell_encoder(now), None, "not so soon after the last");
    assert_eq!(
        rate.tell_encoder(now + TELL_RISES_EVERY),
        Some(START * 12 / 10)
    );
    rate.bits = START;
    assert_eq!(rate.tell_encoder(now + TELL_RISES_EVERY), Some(START));
}

fn losses(got: u64, lost: u64, given_up: u64) -> Report {
    Report {
        shards_got: got,
        shards_lost: lost,
        shards_given_up: given_up,
        ..Report::default()
    }
}

#[test]
fn pictures_given_up_on_cut_the_rate_and_send_more_to_recover_from() {
    let now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    assert_eq!(rate.overhead(), CALM);
    rate.report(&losses(90, 10, 10), now);
    assert!(rate.bits() < START);
    assert_eq!(rate.overhead(), LOSSY);
}

#[test]
fn recovery_shards_go_back_to_calm_once_nothing_is_lost_for_a_while() {
    let mut now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    rate.report(&losses(90, 10, 10), now);
    assert_eq!(rate.overhead(), LOSSY);
    for at in 1..=300 {
        now += PERIOD;
        rate.report(&losses(90 + at * 30, 10, 10), now);
    }
    assert_eq!(rate.overhead(), CALM);
}

#[test]
fn shards_lost_and_made_up_for_send_more_to_recover_from_without_cutting() {
    let now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    rate.report(
        &Report {
            shards_repaired: 5,
            ..losses(95, 5, 0)
        },
        now,
    );
    assert_eq!(rate.bits(), START);
    assert_eq!(rate.overhead(), LOSSY);
}

#[test]
fn a_small_picture_goes_with_one_recovery_shard_until_shards_are_lost() {
    let now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    assert_eq!(shards::counts(300, rate.overhead(), SHARD), (1, 1));
    rate.report(&losses(100, 5, 0), now);
    assert_eq!(shards::counts(300, rate.overhead(), SHARD), (1, 2));
}

#[test]
fn it_never_goes_below_what_shows_a_picture_at_all() {
    let mut now = Instant::now();
    let mut rate = RateControl::new(START, START, PERIOD, SHARD, now);
    for _ in 0..200 {
        now += CALM_AFTER_LOSS_CUT;
        rate.lost_a_picture(now);
    }
    assert_eq!(rate.bits(), MIN_BITS);
}

#[test]
fn sparse_jittery_pictures_do_not_collapse_the_rate() {
    let start = Instant::now();
    let period = Duration::from_micros(8_333);
    let mut rate = RateControl::new(START, START * 2, period, SHARD, start);
    let mut now = start;
    for at in 0..30_u32 {
        // 10 Hz sparse updates (100 ms apart) with 10 ms jitter spikes.
        let sent_us = u64::from(at) * 100_000 + 1_000_000;
        let jitter_us = if at == 0 { 0 } else { 10_000 };
        let came_us = sent_us + 2_000 + jitter_us;
        let report = Report {
            good: Some(at),
            shards_got: u64::from(at + 1) * 5,
            arrival: Some(Arrival {
                number: at,
                first_sent_us: sent_us,
                first_came_us: came_us,
                last_came_us: came_us + 500,
                bytes: 4_000,
                shards: 5,
            }),
            ..Report::default()
        };
        now += Duration::from_millis(100);
        rate.report(&report, now);
    }
    assert!(rate.bits() >= START, "{}", rate.bits());
}

#[test]
fn low_motion_recovers_after_a_cut_without_waiting_ten_seconds() {
    let mut link = Link::new();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, link.start);
    run(&mut rate, &mut link, 90, 120e6, |_| 0.0);
    let thin = START as f64 / 6.0;
    run(&mut rate, &mut link, 180, thin, |_| 0.0);
    let after_cut = rate.bits();
    assert!((after_cut as f64) < thin);
    // Link recovers, content only needs 5 Mbit/s: rate still climbs past
    // the old cut quickly instead of stalling near it for ten seconds.
    for _ in 0..580 {
        let (report, heard) = link.send(&rate, 120e6, 5_000_000 / 90, 0.0);
        rate.report(&report, heard);
    }
    assert!(rate.bits() > START, "{}", rate.bits());
}

#[test]
fn a_transient_wifi_pause_flushing_in_a_burst_does_not_cut_the_rate() {
    let start = Instant::now();
    let period = Duration::from_micros(8_333);
    let mut rate = RateControl::new(START, START * 2, period, SHARD, start);
    let mut now = start;
    // Baseline frame establishing shortest delay.
    rate.report(
        &Report {
            good: Some(0),
            shards_got: 8,
            arrival: Some(Arrival {
                number: 0,
                first_sent_us: 1_000_000,
                first_came_us: 5_002_000,
                last_came_us: 5_002_500,
                bytes: 8_000,
                shards: 8,
            }),
            ..Report::default()
        },
        now,
    );
    // 45 ms radio pause: 6 frames arrive together in one burst with
    // strictly decreasing queue delay (45 -> 37 -> 28 -> 20 -> 12 -> 4 ms).
    let burst_came = 5_055_000_u64;
    for i in 1..=6_u32 {
        let sent = 1_000_000 + u64::from(i) * 8_333;
        now += Duration::from_millis(8);
        rate.report(
            &Report {
                good: Some(i),
                shards_got: u64::from(i + 1) * 8,
                arrival: Some(Arrival {
                    number: i,
                    first_sent_us: sent,
                    first_came_us: burst_came + u64::from(i) * 50,
                    last_came_us: burst_came + u64::from(i) * 50 + 200,
                    bytes: 8_000,
                    shards: 8,
                }),
                ..Report::default()
            },
            now,
        );
    }
    assert!(rate.bits() >= START, "{}", rate.bits());
}

#[test]
fn skipped_pictures_across_a_stall_do_not_collapse_the_rate() {
    let start = Instant::now();
    let period = Duration::from_micros(8_333);
    let mut rate = RateControl::new(START, START * 2, period, SHARD, start);
    let mut now = start;
    let report_at = |number, sent_us, first_came_us, last_came_us, bytes| Report {
        good: Some(number),
        shards_got: u64::from(number + 1) * 4,
        arrival: Some(Arrival {
            number,
            first_sent_us: sent_us,
            first_came_us,
            last_came_us,
            bytes,
            shards: 4,
        }),
        ..Report::default()
    };
    rate.report(&report_at(0, 1_000_000, 5_002_000, 5_002_500, 8_000), now);
    // Three overrunning reports with unreported gaps between them: rate
    // steps down gently instead of dividing one small frame by the gap.
    for (idx, (num, sent, came, bytes)) in [
        (1, 1_008_333, 5_045_000, 10_000),
        (10, 1_083_333, 5_140_000, 1_200),
        (20, 1_166_666, 5_235_000, 1_200),
    ]
    .into_iter()
    .enumerate()
    {
        now += Duration::from_millis(80 * (idx as u64 + 1));
        rate.report(&report_at(num, sent, came, came + 300, bytes), now);
    }
    assert!(rate.bits() >= START / 2, "{}", rate.bits());
}

#[test]
fn extreme_reports_do_not_panic_or_freeze_rate_control() {
    let start = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, start);
    let mut now = start;
    // Extreme timestamps and byte counts that trigger overruns and huge
    // throughput ratios must stay overflow-free and bounded in runtime.
    let started = Instant::now();
    for i in 0..4_u32 {
        let report = Report {
            good: Some(i),
            shards_got: u64::from(i + 1) * u64::from(u16::MAX),
            shards_lost: 0,
            shards_given_up: 0,
            arrival: Some(Arrival {
                number: i,
                first_sent_us: if i == 0 { 10 } else { 0 },
                first_came_us: if i == 0 { 0 } else { i64::MAX as u64 },
                last_came_us: (i64::MAX as u64) + u64::from(i),
                bytes: u32::MAX,
                shards: u16::MAX,
            }),
            ..Report::default()
        };
        now += Duration::from_micros(1);
        rate.report(&report, now);
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "rate control took {:?}",
        started.elapsed()
    );
    assert!(rate.bits() <= START * 2);
}

#[test]
fn repeated_timestamp_reports_bound_history_deques() {
    let now = Instant::now();
    let mut rate = RateControl::new(START, START * 2, PERIOD, SHARD, now);
    for i in 0..1_000_u32 {
        let report = Report {
            good: Some(i),
            shards_got: u64::from(i) + 1,
            arrival: Some(Arrival {
                number: i,
                first_sent_us: 1_000_000,
                first_came_us: 5_000_000 + u64::from(i) * 10_000,
                last_came_us: 5_000_500 + u64::from(i) * 10_000,
                bytes: 8_000,
                shards: 8,
            }),
            ..Report::default()
        };
        // Keep `last_came_us` monotonic within the 250 ms window or constant
        // on `losses`/`delays` by not advancing `now`.
        let mut pinned = report;
        if let Some(arrival) = &mut pinned.arrival {
            arrival.last_came_us = 6_000_000;
        }
        rate.report(&pinned, now);
    }
    assert!(rate.delays.len() <= 512, "delays: {}", rate.delays.len());
    assert!(rate.through.len() <= 512, "through: {}", rate.through.len());
    assert!(rate.losses.len() <= 512, "losses: {}", rate.losses.len());
}
