//! Something set on a schedule, as Do Not Disturb and the dark style are:
//! turned on as its hours start and off as they end, and left to be turned
//! either way by hand in between.

#[cfg(test)]
use std::time::Duration;
use std::{cell::Cell, rc::Rc, time::SystemTime};

use jiff::{SignedDuration, Span, Timestamp, ZonedDateTime, tz::AmbiguousOffset};

const DAY_MINUTES: u32 = 24 * 60;

/// A schedule's hours, each in minutes after midnight, as its settings
/// say; none while it is not on.
pub type Hours = Box<dyn Fn() -> Option<(u32, u32)>>;

pub struct Schedule {
    hours: Hours,
    turn: Box<dyn Fn(bool)>,
    inside: Cell<Option<bool>>,
    timer: Cell<Option<meridian_loop::Source>>,
}

impl Schedule {
    /// Calls `turn` as the `hours` start and end. They are read as the
    /// time is looked at, and when [`Schedule::look`] is called as they
    /// change.
    pub fn watch(hours: Hours, turn: impl Fn(bool) + 'static) -> Rc<Self> {
        let schedule = Rc::new(Self {
            hours,
            turn: Box::new(turn),
            inside: Cell::new(None),
            timer: Cell::new(None),
        });
        schedule.look();
        schedule
    }

    /// Turns it on or off as the hours start or end, and on at once when
    /// they are on already; outside them to start with, it is left as it
    /// was.
    pub fn look(self: &Rc<Self>) {
        let now = meridian_time::now();
        let hours = (self.hours)();
        let next = hours.and_then(|(from, until)| next_transition(&now, from, until));
        self.sync_timer(now.timestamp(), next);
        let inside = hours.is_some_and(|(from, until)| within(minute_of(&now), from, until));
        let was = self.inside.replace(Some(inside));
        if was == Some(inside) || (was.is_none() && !inside) {
            return;
        }
        (self.turn)(inside);
    }

    fn sync_timer(self: &Rc<Self>, now: Timestamp, target: Option<Timestamp>) {
        let _ = self.timer.take();
        let Some(target) = target else {
            return;
        };
        let (Ok(now_time), Ok(target_time)) =
            (SystemTime::try_from(now), SystemTime::try_from(target))
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let source = meridian_loop::at_realtime(now_time, target_time, move || {
            if let Some(schedule) = weak.upgrade() {
                schedule.look();
            }
        });
        self.timer.set(Some(source));
    }
}

fn minute_of(at: &ZonedDateTime) -> u32 {
    u32::try_from(i32::from(at.hour()) * 60 + i32::from(at.minute())).unwrap_or_default()
}

fn within(minute: u32, from: u32, until: u32) -> bool {
    if from <= until {
        (from..until).contains(&minute)
    } else {
        minute >= from || minute < until
    }
}

fn boundary_minutes(from: u32, until: u32) -> Option<[u32; 2]> {
    if from == until {
        return None;
    }
    match (from < DAY_MINUTES, until < DAY_MINUTES) {
        (true, true) => Some([from, until]),
        (true, false) if from > 0 => Some([0, from]),
        (false, true) if until > 0 => Some([0, until]),
        _ => None,
    }
}

fn consider_wall_minute(
    tz: &jiff::tz::TimeZone,
    date: jiff::civil::Date,
    minute: u32,
    now_ts: Timestamp,
    consider: &mut impl FnMut(Timestamp),
) {
    let dt = date.at((minute / 60) as i8, (minute % 60) as i8, 0, 0);
    let amb = tz.to_ambiguous_timestamp(dt);
    match amb.offset() {
        AmbiguousOffset::Unambiguous { .. } => {
            if let Ok(ts) = amb.compatible() {
                consider(ts);
            }
        }
        AmbiguousOffset::Fold { .. } => {
            if let Ok(ts) = amb.earlier() {
                consider(ts);
            }
            if let Ok(ts) = amb.later() {
                consider(ts);
            }
        }
        AmbiguousOffset::Gap { .. } => {
            // A nonexistent local minute is crossed at the DST jump itself.
            if let Some(tr) = tz.following(now_ts).next() {
                consider(tr.timestamp());
            }
        }
    }
}

pub(crate) fn next_transition(now: &ZonedDateTime, from: u32, until: u32) -> Option<Timestamp> {
    let boundaries = boundary_minutes(from, until)?;
    let now_ts = now.timestamp();
    let tz = now.time_zone();
    let mut earliest: Option<Timestamp> = None;
    let mut consider = |ts: Timestamp| {
        if ts > now_ts && earliest.is_none_or(|best| ts < best) {
            earliest = Some(ts);
        }
    };

    for day_offset in [0i64, 1, 2] {
        let Ok(date) = now.date().checked_add(Span::new().days(day_offset)) else {
            continue;
        };
        for minute in boundaries {
            consider_wall_minute(tz, date, minute, now_ts, &mut consider);
        }
    }

    if let Some(tr) = tz.following(now_ts).next() {
        let ts = tr.timestamp();
        let after = ts.to_zoned_datetime(tz.clone());
        let before = (ts - SignedDuration::from_secs(1)).to_zoned_datetime(tz.clone());
        if within(minute_of(&before), from, until) != within(minute_of(&after), from, until) {
            consider(ts);
        }
    }

    earliest
}

#[cfg(test)]
mod tests;
