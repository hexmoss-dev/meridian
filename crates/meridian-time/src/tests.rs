use super::{Clock, Shape, Written, civil, data, english, formatter, icu_input, posix_locale};

fn written_in(locale: &str, shape: Shape, at: civil::DateTime) -> String {
    let locale = locale.parse().expect("a locale");
    let formatter = formatter(shape, &locale).expect("the locale data read");
    formatter.format(&icu_input(at)).to_string()
}

#[test]
fn dates_are_written_as_their_locale_writes_them() {
    let at = civil::date(2026, 5, 4).at(21, 7, 9, 0);
    assert_eq!(
        written_in("en", Shape::Date(Written::WeekdayDayMonth), at),
        "Monday, May 4"
    );
    assert_eq!(
        written_in("de", Shape::Date(Written::WeekdayDayMonth), at),
        "Montag, 4. Mai"
    );
    assert_eq!(
        written_in("fr", Shape::Date(Written::MonthYear), at),
        "mai 2026"
    );
    assert_eq!(
        written_in("de", Shape::Time(Clock::TwelveHour, false), at),
        "9:07\u{202f}PM"
    );
    assert_eq!(
        written_in("en", Shape::Time(Clock::TwentyFourHour, false), at),
        "21:07"
    );
}

#[test]
fn a_locale_tells_the_day_its_weeks_start_on() {
    let first = |locale: &str| data::first_weekday(&locale.parse().expect("a locale"));
    assert_eq!(first("en-US"), civil::Weekday::Sunday);
    assert_eq!(first("de"), civil::Weekday::Monday);
    assert_eq!(first("ar-EG"), civil::Weekday::Saturday);
}

#[test]
fn a_posix_locale_is_read_as_bcp_47() {
    assert_eq!(
        posix_locale("pt_BR.UTF-8@euro").map(|locale| locale.to_string()),
        Some("pt-BR".to_owned())
    );
    assert_eq!(
        posix_locale("sr_RS.UTF-8@latin").map(|locale| locale.to_string()),
        Some("sr-Latn-RS".to_owned())
    );
    assert_eq!(
        posix_locale("sr@cyrillic").map(|locale| locale.to_string()),
        Some("sr-Cyrl".to_owned())
    );
    assert_eq!(posix_locale("C.UTF-8"), None);
    assert_eq!(posix_locale("POSIX"), None);
}

#[test]
fn short_date_time_variants_are_abbreviated_under_icu() {
    let at = civil::date(2026, 9, 23).at(14, 30, 0, 0);
    let full = written_in(
        "en",
        Shape::DateTime(Written::WeekdayDayMonth, Clock::TwentyFourHour),
        at,
    );
    let short = written_in(
        "en",
        Shape::DateTime(Written::ShortWeekdayDayMonth, Clock::TwentyFourHour),
        at,
    );
    assert_ne!(
        short, full,
        "ShortWeekdayDayMonth must differ from full WeekdayDayMonth"
    );
    assert!(
        short.len() < full.len(),
        "expected shorter date-time ({short:?} vs {full:?})"
    );

    let full_day = written_in(
        "en",
        Shape::DateTime(Written::DayMonth, Clock::TwentyFourHour),
        at,
    );
    let short_day = written_in(
        "en",
        Shape::DateTime(Written::ShortDayMonth, Clock::TwentyFourHour),
        at,
    );
    assert!(
        short_day.len() < full_day.len(),
        "expected shorter DayMonth ({short_day:?} vs {full_day:?})"
    );

    let full_wd = written_in(
        "en",
        Shape::DateTime(Written::Weekday, Clock::TwentyFourHour),
        at,
    );
    let short_wd = written_in(
        "en",
        Shape::DateTime(Written::ShortWeekday, Clock::TwentyFourHour),
        at,
    );
    assert!(
        short_wd.len() < full_wd.len(),
        "expected shorter Weekday ({short_wd:?} vs {full_wd:?})"
    );
}

#[test]
fn without_locale_data_dates_are_written_in_english() {
    let at = civil::date(2026, 5, 4).at(21, 7, 9, 0);
    assert_eq!(
        english(Shape::Date(Written::WeekdayDayMonth), at),
        "Monday, May 4"
    );
    assert_eq!(
        english(Shape::Time(Clock::TwelveHour, false), at),
        "9:07 PM"
    );
    assert_eq!(
        english(Shape::Time(Clock::TwentyFourHour, true), at),
        "21:07:09"
    );
}
