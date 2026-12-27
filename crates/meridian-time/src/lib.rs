//! Dates and times as the session's locale writes them: the names of its
//! days and months, the order it puts them in, and its first day of the
//! week, from one file of locale data that all of Meridian shares. Without
//! that file, dates are written in English.
//!
//! The time is jiff's, in the system's time zone.

mod data;

use std::{cell::RefCell, collections::HashMap};

use icu_datetime::{
    DateTimeFormatter, DateTimeFormatterPreferences,
    fieldsets::{
        self,
        enums::{
            CalendarPeriodFieldSet, CompositeDateTimeFieldSet, DateAndTimeFieldSet, DateFieldSet,
            TimeFieldSet,
        },
    },
    options::TimePrecision,
};
use icu_locale::{Locale, preferences::extensions::unicode::keywords::HourCycle};
pub use jiff::{ZonedDateTime, civil, tz::TimeZone};

/// The time now, in the system's time zone.
pub fn now() -> ZonedDateTime {
    ZonedDateTime::now()
}

/// The time zone the time zone database names `name`, as in
/// `Europe/Paris`.
pub fn zone(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok()
}

/// How the hours are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Clock {
    TwelveHour,
    TwentyFourHour,
}

/// What of a date is written, and how long, as English has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Written {
    /// Monday.
    Weekday,
    /// Mon.
    ShortWeekday,
    /// May 4.
    DayMonth,
    /// Sep 4.
    ShortDayMonth,
    /// Monday, May 4.
    WeekdayDayMonth,
    /// Mon, Sep 4.
    ShortWeekdayDayMonth,
    /// May 4, 2026.
    DayMonthYear,
    /// Monday, May 4, 2026.
    WeekdayDayMonthYear,
    /// May 2026.
    MonthYear,
}

/// `date` as the locale writes it.
pub fn date(date: civil::Date, written: Written) -> String {
    formatted(Shape::Date(written), date.at(0, 0, 0, 0))
}

/// `time` by `clock`, with its seconds or not.
pub fn time(time: civil::Time, clock: Clock, seconds: bool) -> String {
    let at = civil::date(2000, 1, 1).to_datetime(time);
    formatted(Shape::Time(clock, seconds), at)
}

/// `at`, the date as `written` has it and then its time by `clock`.
pub fn date_time(at: civil::DateTime, written: Written, clock: Clock) -> String {
    formatted(Shape::DateTime(written, clock), at)
}

/// The day weeks start on where the session's locale is.
pub fn first_weekday() -> civil::Weekday {
    data::first_weekday(&locale())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shape {
    Date(Written),
    Time(Clock, bool),
    DateTime(Written, Clock),
}

thread_local! {
    static FORMATTERS: RefCell<HashMap<Shape, Option<DateTimeFormatter<CompositeDateTimeFieldSet>>>> =
        RefCell::default();
}

fn formatted(shape: Shape, at: civil::DateTime) -> String {
    let input = icu_input(at);
    let written = FORMATTERS.with_borrow_mut(|formatters| {
        formatters
            .entry(shape)
            .or_insert_with(|| formatter(shape, &locale()))
            .as_ref()
            .map(|formatter| formatter.format(&input).to_string())
    });
    written.unwrap_or_else(|| english(shape, at))
}

fn icu_input(at: civil::DateTime) -> icu_time::DateTime<icu_calendar::Iso> {
    icu_time::DateTime {
        date: icu_calendar::Date::try_new_iso(
            at.year().into(),
            at.month().unsigned_abs(),
            at.day().unsigned_abs(),
        )
        .unwrap_or_else(|_| icu_calendar::Date::try_new_iso(2000, 1, 1).expect("a date")),
        time: icu_time::Time::try_new(
            at.hour().unsigned_abs(),
            at.minute().unsigned_abs(),
            at.second().unsigned_abs(),
            0,
        )
        .unwrap_or(icu_time::Time::start_of_day()),
    }
}

fn formatter(
    shape: Shape,
    locale: &Locale,
) -> Option<DateTimeFormatter<CompositeDateTimeFieldSet>> {
    let mut preferences = DateTimeFormatterPreferences::from(locale);
    let clock = match shape {
        Shape::Date(_) => None,
        Shape::Time(clock, _) | Shape::DateTime(_, clock) => Some(clock),
    };
    preferences.hour_cycle = clock.map(|clock| match clock {
        Clock::TwelveHour => HourCycle::Clock12,
        Clock::TwentyFourHour => HourCycle::Clock24,
    });
    let field_set = field_set(shape);
    data::formatter(preferences, field_set)
        .inspect_err(|error| tracing::warn!("dates are written in English: {error}"))
        .ok()
}

fn field_set(shape: Shape) -> CompositeDateTimeFieldSet {
    use CompositeDateTimeFieldSet as Set;
    let precision = |seconds| {
        if seconds {
            TimePrecision::Second
        } else {
            TimePrecision::Minute
        }
    };
    match shape {
        Shape::Time(_, seconds) => Set::Time(TimeFieldSet::T(
            fieldsets::T::medium().with_time_precision(precision(seconds)),
        )),
        Shape::Date(Written::MonthYear) => {
            Set::CalendarPeriod(CalendarPeriodFieldSet::YM(fieldsets::YM::long()))
        }
        Shape::Date(written) => Set::Date(match written {
            Written::Weekday => DateFieldSet::E(fieldsets::E::long()),
            Written::ShortWeekday => DateFieldSet::E(fieldsets::E::short()),
            Written::DayMonth => DateFieldSet::MD(fieldsets::MD::long()),
            Written::ShortDayMonth => DateFieldSet::MD(fieldsets::MD::medium()),
            Written::WeekdayDayMonth => DateFieldSet::MDE(fieldsets::MDE::long()),
            Written::ShortWeekdayDayMonth => DateFieldSet::MDE(fieldsets::MDE::medium()),
            Written::DayMonthYear => DateFieldSet::YMD(fieldsets::YMD::long()),
            Written::WeekdayDayMonthYear | Written::MonthYear => {
                DateFieldSet::YMDE(fieldsets::YMDE::long())
            }
        }),
        Shape::DateTime(written, _) => {
            let minute = TimePrecision::Minute;
            Set::DateTime(match written {
                Written::DayMonth => {
                    DateAndTimeFieldSet::MDT(fieldsets::MDT::long().with_time_precision(minute))
                }
                Written::ShortDayMonth => {
                    DateAndTimeFieldSet::MDT(fieldsets::MDT::medium().with_time_precision(minute))
                }
                Written::DayMonthYear => {
                    DateAndTimeFieldSet::YMDT(fieldsets::YMDT::long().with_time_precision(minute))
                }
                Written::Weekday => {
                    DateAndTimeFieldSet::ET(fieldsets::ET::long().with_time_precision(minute))
                }
                Written::ShortWeekday => {
                    DateAndTimeFieldSet::ET(fieldsets::ET::short().with_time_precision(minute))
                }
                Written::WeekdayDayMonth => {
                    DateAndTimeFieldSet::MDET(fieldsets::MDET::long().with_time_precision(minute))
                }
                Written::ShortWeekdayDayMonth => {
                    DateAndTimeFieldSet::MDET(fieldsets::MDET::medium().with_time_precision(minute))
                }
                Written::WeekdayDayMonthYear | Written::MonthYear => {
                    DateAndTimeFieldSet::YMDET(fieldsets::YMDET::long().with_time_precision(minute))
                }
            })
        }
    }
}

/// The session's locale for dates: `LC_ALL`, else `LC_TIME`, else `LANG`,
/// as POSIX takes them; English for the C locale or none.
fn locale() -> Locale {
    let named = ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
    named
        .as_deref()
        .and_then(posix_locale)
        .unwrap_or_else(|| "en".parse().expect("English"))
}

/// The BCP 47 locale of a POSIX one, as in `pt_BR.UTF-8@euro` or
/// `sr_RS.UTF-8@latin`; none for the C locale.
fn posix_locale(posix: &str) -> Option<Locale> {
    let (before_mod, modifier) = posix
        .split_once('@')
        .map_or((posix, None), |(head, tail)| (head, Some(tail)));
    let base = before_mod.split('.').next().unwrap_or_default();
    if matches!(base, "C" | "POSIX" | "") {
        return None;
    }
    let script = modifier.and_then(posix_script);
    let tag = match (base.split_once('_'), script) {
        (Some((lang, region)), Some(script)) => format!("{lang}-{script}-{region}"),
        (None, Some(script)) => format!("{base}-{script}"),
        _ => base.replace('_', "-"),
    };
    tag.parse().ok()
}

fn posix_script(modifier: &str) -> Option<&'static str> {
    match modifier.to_ascii_lowercase().as_str() {
        "latin" | "latn" => Some("Latn"),
        "cyrillic" | "cyrl" => Some("Cyrl"),
        "arabic" | "arab" => Some("Arab"),
        "devanagari" | "deva" => Some("Deva"),
        _ => None,
    }
}

fn english(shape: Shape, at: civil::DateTime) -> String {
    let pattern = |written| match written {
        Written::Weekday => "%A",
        Written::ShortWeekday => "%a",
        Written::DayMonth => "%B %-d",
        Written::ShortDayMonth => "%b %-d",
        Written::WeekdayDayMonth => "%A, %B %-d",
        Written::ShortWeekdayDayMonth => "%a, %b %-d",
        Written::DayMonthYear => "%B %-d, %Y",
        Written::WeekdayDayMonthYear => "%A, %B %-d, %Y",
        Written::MonthYear => "%B %Y",
    };
    let clock = |clock, seconds| match (clock, seconds) {
        (Clock::TwelveHour, false) => "%-I:%M %p",
        (Clock::TwelveHour, true) => "%-I:%M:%S %p",
        (Clock::TwentyFourHour, false) => "%H:%M",
        (Clock::TwentyFourHour, true) => "%H:%M:%S",
    };
    let format = match shape {
        Shape::Date(written) => pattern(written).to_owned(),
        Shape::Time(hours, seconds) => clock(hours, seconds).to_owned(),
        Shape::DateTime(written, hours) => format!("{}, {}", pattern(written), clock(hours, false)),
    };
    at.strftime(&format).to_string()
}

#[cfg(test)]
mod tests;
