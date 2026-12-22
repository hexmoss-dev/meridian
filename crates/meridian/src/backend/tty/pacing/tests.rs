mod cadence;
mod lead;
mod vrr;

use super::*;

const MS: Duration = Duration::from_millis(1);

/// 144 Hz.
const PERIOD: Duration = Duration::from_nanos(6_944_444);

fn draws(longest: u32, mostly: u32) -> Draws {
    Draws {
        longest: Some(longest * MS),
        recent: Some(longest * MS),
        mostly: Some(mostly * MS),
        run: None,
        before: None,
        drawing: None,
    }
}

fn waking(rest: Duration, wait: Duration) -> (Wake, Instant) {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    for _ in 0..4 {
        shown_after(&mut wake, &mut at, rest, wait + MS);
        shown_after(&mut wake, &mut at, Duration::ZERO, MS);
    }
    (wake, at)
}

/// A frame handed over `rest` after the last, done `handed` later, of
/// which the GPU itself took 1 ms.
fn shown_after(wake: &mut Wake, at: &mut Instant, rest: Duration, handed: Duration) {
    static TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let ticket = TICKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *at += rest;
    wake.shown(ticket, *at, *at + handed, false);
    wake.gpu_took(ticket, MS);
    *at += handed;
}
