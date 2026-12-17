use super::*;

fn on_panel() -> Settings {
    let settings = Settings::standard().tall(860);
    settings.open(Page::Panel);
    settings
}

fn on_date_time() -> Settings {
    let settings = Settings::standard().tall(860);
    settings.open(Page::DateTime);
    settings
}

#[test]
fn am_pm() {
    let settings = on_date_time();
    settings.choose("Time Format", &["End"]);
    wait_until("a 12-hour clock", || {
        panel(&settings).clock_format == groups::HourFormat::TwelveHour
    });
}

#[test]
fn no_date() {
    let settings = on_panel();
    settings.click_on(Role::ToggleButton, "Show Date");
    wait_until("no date", || !panel(&settings).clock_date);
}

#[test]
fn the_weekday_and_seconds() {
    let settings = on_panel();
    settings.click_on(Role::ToggleButton, "Show Weekday");
    wait_until("the weekday", || panel(&settings).clock_weekday);
    settings.click_on(Role::ToggleButton, "Show Seconds");
    wait_until("the seconds", || panel(&settings).clock_seconds);
}

#[test]
fn week_numbers_in_the_calendar() {
    let settings = on_date_time();
    settings.click_on(Role::ToggleButton, "Week Numbers in the Calendar");
    wait_until("week numbers on", || panel(&settings).week_numbers);
}

#[test]
fn date_time_link_opens_date_time_from_panel() {
    let settings = on_panel();
    settings.click_on(Role::Button, "Date & Time");
    wait_until("Time Format on Date & Time", || {
        settings
            .access()
            .views(APPLICATION)
            .iter()
            .any(|view| view.role == Role::ComboBox as u32 && view.name == "Time Format")
    });
}
