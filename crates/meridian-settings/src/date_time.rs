//! The system's clock, as timedated keeps it: set from the network or by
//! hand, and the time zone, chosen from those it lists.

use meridian_locale::tr;
use std::{rc::Rc, time::Duration};

use meridian_config::groups;
use meridian_toolkit::{
    Align, Axis, Insets, Keysym, Paint, Sender, Timer, View, Widget, WidgetInput, WidgetLayout,
    WidgetLook, button, column, dialog, grid, label, list_row, overlay, paint, row, scroll,
    search_entry, section, sections, switch, switch_row,
};

use crate::{
    bus::{self, Properties, get},
    config,
    rows::{clock_format, clock_with_step, group, nav_row, row_button},
    window::{Message as Shown, Page, Ui},
};

const TIMEDATED: &str = "org.freedesktop.timedate1";
const TIMEDATED_PATH: &str = "/org/freedesktop/timedate1";
const ZONES_WIDTH: f32 = 420.0;
const ZONES_HEIGHT: f32 = 400.0;
/// A day in the calendar of the dialog setting the time.
const DAY: f32 = 36.0;

/// What a zone chosen is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    TimeZone,
    Clock,
}

#[derive(Clone)]
pub enum Message {
    /// What timedated tells, none while it is not running.
    Timedated(Properties),
    Tick,
    Automatic(bool),
    Zones(For),
    Listed(Rc<[String]>),
    Search(String),
    Zone(String),
    SetTime,
    Month(i32),
    Day(i32),
    Time(u32),
    Set,
    Close,
}

enum Open {
    Zones { purpose: For, search: String },
    Time(Chosen),
}

struct Chosen {
    year: i32,
    month: i32,
    day: i32,
    hour: f64,
    minute: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceState {
    Checking,
    Available,
    Unavailable,
}

struct DateTime {
    sender: Sender<Shown>,
    service: ServiceState,
    timedated: Properties,
    zones: Option<Rc<[String]>>,
    open: Option<Open>,
    clock: Option<Timer>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let told = sender.clone();
    bus::watch_activatable((TIMEDATED, TIMEDATED_PATH, TIMEDATED), move |properties| {
        told.send(Shown::DateTime(Message::Timedated(properties.clone())));
    });
    Box::new(DateTime {
        sender: sender.clone(),
        service: ServiceState::Checking,
        timedated: Properties::new(),
        zones: None,
        open: None,
        clock: None,
    })
}

impl DateTime {
    fn flag(&self, name: &str) -> bool {
        get::<bool>(&self.timedated, name).unwrap_or(false)
    }

    fn refresh_timedated(&self) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let Ok(connection) = meridian_loop::bus::system().await else {
                return;
            };
            let properties =
                bus::properties(&connection, TIMEDATED, TIMEDATED_PATH, TIMEDATED).await;
            if !properties.is_empty() {
                sender.send(Shown::DateTime(Message::Timedated(properties)));
            }
        });
    }

    fn list_zones(&self) {
        if self.zones.is_some() {
            return;
        }
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let zones = time_zones().await;
            sender.send(Shown::DateTime(Message::Listed(zones)));
        });
    }

    fn chosen(&mut self, zone: &str) {
        let Some(Open::Zones { purpose, .. }) = self.open.take() else {
            return;
        };
        match purpose {
            For::TimeZone => {
                call(
                    &self.sender,
                    "SetTimezone",
                    (zone.to_owned(), true),
                    tr!("could-not-update-date-time"),
                );
            }
            For::Clock => {
                let zone = zone.to_owned();
                config::change::<groups::Panel>(move |panel| {
                    if !panel.world_clocks.contains(&zone) {
                        panel.world_clocks.push(zone);
                    }
                });
            }
        }
    }

    fn system_time_group(&self) -> View<Shown> {
        if self.service == ServiceState::Checking {
            // Reserve the Set Automatically row slot while timedated initializes
            // without exposing a ToggleButton role before timedated answers.
            let rows: [View<Shown>; 3] = [
                list_row(tr!("set-automatically"))
                    .in_form()
                    .subtitle(tr!("from-time-servers-on-the-network"))
                    .suffix(
                        switch(false)
                            .enabled(false)
                            .align(Align::Center, Align::Center),
                    )
                    .enabled(false)
                    .key("automatic")
                    .into(),
                list_row(tr!("date-time"))
                    .subtitle(now())
                    .enabled(false)
                    .key("now")
                    .into(),
                list_row(tr!("time-zone"))
                    .subtitle(system_zone_label())
                    .enabled(false)
                    .key("zone")
                    .into(),
            ];
            return group("", "", rows).key("time");
        }
        if self.service == ServiceState::Unavailable {
            let rows: [View<Shown>; 2] = [
                list_row(tr!("date-time")).subtitle(now()).key("now").into(),
                list_row(tr!("time-zone"))
                    .subtitle(system_zone_label())
                    .key("zone")
                    .into(),
            ];
            return group("", tr!("time-service-unavailable"), rows).key("time");
        }
        let ntp = self.flag("NTP");
        let mut rows: Vec<View<Shown>> = Vec::new();
        if self.flag("CanNTP") {
            rows.push(
                switch_row(
                    tr!("set-automatically"),
                    ntp,
                    Shown::DateTime(Message::Automatic(!ntp)),
                )
                .subtitle(tr!("from-time-servers-on-the-network"))
                .key("automatic")
                .into(),
            );
        }
        rows.push(
            list_row(tr!("date-time"))
                .subtitle(now())
                .on_press_maybe((!ntp).then_some(Shown::DateTime(Message::SetTime)))
                .enabled(!ntp)
                .key("now")
                .into(),
        );
        let zone: Option<String> = get(&self.timedated, "Timezone");
        let zone_label = zone
            .as_deref()
            .map_or_else(system_zone_label, describe_zone);
        rows.push(
            list_row(tr!("time-zone"))
                .subtitle(zone_label)
                .on_press(Shown::DateTime(Message::Zones(For::TimeZone)))
                .key("zone")
                .into(),
        );
        group("", "", rows).key("time")
    }
}

impl Page for DateTime {
    fn showing(&mut self, shown: bool) {
        self.clock = shown.then(|| {
            self.sender
                .every(Duration::from_secs(1), Shown::DateTime(Message::Tick))
        });
        if shown && self.service != ServiceState::Checking {
            self.refresh_timedated();
        }
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::DateTime(message) => message,
            Shown::Escape => &Message::Close,
            _ => return,
        };
        match message {
            Message::Timedated(properties) => {
                if properties.is_empty() {
                    if self.service == ServiceState::Checking {
                        self.service = ServiceState::Unavailable;
                    }
                } else {
                    self.timedated.clone_from(properties);
                    self.service = ServiceState::Available;
                }
            }
            Message::Tick => {}
            &Message::Automatic(on) => call(
                &self.sender,
                "SetNTP",
                (on, true),
                tr!("could-not-update-date-time"),
            ),
            &Message::Zones(purpose) => {
                self.open = Some(Open::Zones {
                    purpose,
                    search: String::new(),
                });
                self.list_zones();
            }
            Message::Listed(zones) => self.zones = Some(Rc::clone(zones)),
            Message::Search(text) => {
                if let Some(Open::Zones { search, .. }) = &mut self.open {
                    search.clone_from(text);
                }
            }
            Message::Zone(zone) => self.chosen(zone),
            Message::SetTime => {
                let now = meridian_time::now();
                self.open = Some(Open::Time(Chosen {
                    year: now.year().into(),
                    month: now.month().into(),
                    day: now.day().into(),
                    hour: f64::from(now.hour()),
                    minute: f64::from(now.minute()),
                }));
            }
            &Message::Month(by) => {
                if let Some(Open::Time(chosen)) = &mut self.open {
                    let months = chosen.year * 12 + chosen.month - 1 + by;
                    chosen.year = months.div_euclid(12);
                    chosen.month = months.rem_euclid(12) + 1;
                    chosen.day = chosen.day.min(days_in(chosen.year, chosen.month));
                }
            }
            &Message::Day(day) => {
                if let Some(Open::Time(chosen)) = &mut self.open {
                    chosen.day = day;
                }
            }
            &Message::Time(minutes) => {
                if let Some(Open::Time(chosen)) = &mut self.open {
                    chosen.hour = f64::from(minutes / 60);
                    chosen.minute = f64::from(minutes % 60);
                }
            }
            Message::Set => {
                if let Some(Open::Time(chosen)) = self.open.take() {
                    if let Some(set) = local_time(&chosen) {
                        call(
                            &self.sender,
                            "SetTime",
                            (set.as_microsecond(), false, true),
                            tr!("could-not-update-date-time"),
                        );
                    } else {
                        tracing::warn!(
                            "no such time: {}-{}-{} {}:{}",
                            chosen.year,
                            chosen.month,
                            chosen.day,
                            chosen.hour,
                            chosen.minute
                        );
                    }
                }
            }
            Message::Close => self.open = None,
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let mut groups = vec![self.system_time_group(), clock_group()];
        {
            let clocks: Vec<View<Shown>> = config::get::<groups::Panel>()
                .world_clocks
                .into_iter()
                .map(|zone| {
                    let removed = zone.clone();
                    list_row(describe_zone(&zone))
                        .suffix(row_button(
                            "list-remove-symbolic",
                            &tr!("remove"),
                            config::changing::<groups::Panel>(move |panel| {
                                panel.world_clocks.retain(|kept| *kept != removed);
                            }),
                        ))
                        .key(zone)
                })
                .map(Into::into)
                .collect();
            let add = row_button(
                "list-add-symbolic",
                &tr!("add-city"),
                Shown::DateTime(Message::Zones(For::Clock)),
            );
            let content = (!clocks.is_empty()).then(|| meridian_toolkit::card_list(clocks));
            groups.push(
                section(tr!("world-clocks"))
                    .description(tr!("cities-whose-time-the-calendar-shows"))
                    .suffix(add)
                    .contents(content)
                    .key("clocks")
                    .into(),
            );
        }
        sections(groups).into()
    }

    fn dialog(&self, _: &Ui) -> Option<View<Shown>> {
        match self.open.as_ref()? {
            Open::Zones { purpose, search } => {
                let title = match purpose {
                    For::TimeZone => tr!("time-zone"),
                    For::Clock => tr!("add-city"),
                };
                Some(zones_dialog(
                    title,
                    self.zones.as_deref(),
                    search,
                    |text| Shown::DateTime(Message::Search(text)),
                    |zone| Shown::DateTime(Message::Zone(zone)),
                    Shown::DateTime(Message::Close),
                ))
            }
            Open::Time(chosen) => Some(time_dialog(chosen)),
        }
    }
}

fn clock_group() -> View<Shown> {
    group(
        tr!("clock"),
        "",
        [
            config::choices::<groups::Panel, _>(
                |panel| &mut panel.clock_format,
                "clock-format",
                tr!("time-format"),
                "",
                vec![
                    (groups::HourFormat::TwentyFourHour, tr!("n-24-hour")),
                    (groups::HourFormat::TwelveHour, tr!("am-pm")),
                ],
            ),
            config::switch::<groups::Panel>(
                |panel| &mut panel.week_numbers,
                "show-weekdate",
                tr!("week-numbers-in-the-calendar"),
                "",
            ),
            nav_row(
                tr!("panel-clock"),
                tr!("panel-clock-subtitle"),
                Shown::Found("panel", "clock"),
                "panel-clock",
            ),
        ],
    )
    .key("clock")
}

/// The time zones timedated lists, falling back to the local IANA database.
pub async fn time_zones() -> Rc<[String]> {
    if let Some(zones) = timedated_time_zones().await
        && !zones.is_empty()
    {
        return zones;
    }
    local_time_zones().into()
}

async fn timedated_time_zones() -> Option<Rc<[String]>> {
    let connection = meridian_loop::bus::system().await.ok()?;
    let listed = connection
        .call_method(
            Some(TIMEDATED),
            TIMEDATED_PATH,
            Some(TIMEDATED),
            "ListTimezones",
            &(),
        )
        .await
        .and_then(|zones| zones.body().deserialize::<(Vec<String>,)>());
    match listed {
        Ok((zones,)) => Some(zones.into()),
        Err(error) => {
            tracing::warn!("timedated did not list the time zones: {error}");
            None
        }
    }
}

fn local_time_zones() -> Vec<String> {
    let mut zones: Vec<String> = jiff::tz::db()
        .available()
        .filter_map(|name| {
            let zone = name.as_str();
            if zone.starts_with("posix/") || zone.starts_with("right/") {
                return None;
            }
            Some(canonical_zone(zone).to_owned())
        })
        .collect();
    zones.sort_unstable();
    zones.dedup();
    zones
}

fn system_zone_label() -> String {
    jiff::tz::TimeZone::system()
        .iana_name()
        .map(describe_zone)
        .unwrap_or_default()
}

/// A dialog titled `title` listing `zones` with what is `search`ed for in
/// them, spaces as their underscores, a spinner while they are not read;
/// a zone pressed, or the first found as Enter is pressed, tells `picked`.
pub fn zones_dialog(
    title: String,
    zones: Option<&[String]>,
    search: &str,
    searched: impl Fn(String) -> Shown + 'static,
    picked: impl Fn(String) -> Shown + 'static,
    close: Shown,
) -> View<Shown> {
    let wanted = search.trim().replace(' ', "_").to_lowercase();
    let found: Vec<String> = zones
        .into_iter()
        .flatten()
        .filter(|zone| zone.to_lowercase().contains(&wanted))
        .cloned()
        .collect();
    let first = found.first().cloned();
    let list: View<_> = match zones {
        None => overlay![meridian_toolkit::spinner().align(Align::Center, Align::Center)].into(),
        Some([]) => overlay![
            label(tr!("no-time-zones-available"))
                .opacity(meridian_toolkit::style::DIM)
                .align(Align::Center, Align::Center)
        ]
        .into(),
        Some(_) if found.is_empty() => overlay![
            label(tr!("no-results"))
                .opacity(meridian_toolkit::style::DIM)
                .align(Align::Center, Align::Center)
        ]
        .into(),
        Some(_) => {
            let row_height = meridian_toolkit::density_metrics().sidebar_row;
            let row_radius = meridian_toolkit::style::control_radius(row_height);
            scroll(
                Axis::Down,
                column(found.into_iter().map(|zone| {
                    overlay![
                        label(zone.replace('_', " "))
                            .ellipsize()
                            .align(Align::Start, Align::Center)
                            .margin(Insets {
                                left: 12.0,
                                right: 12.0,
                                ..Insets::default()
                            })
                    ]
                    .min_size(0.0, row_height)
                    .radius(row_radius)
                    .hover_background(Paint::Foreground(0.05))
                    .pressed_background(Paint::Foreground(0.1))
                    .on_press(picked(zone.clone()))
                    .key(zone)
                }))
                .arrow_navigation(),
            )
            .into()
        }
    };
    let content = column![
        search_entry(search, tr!("search-for-a-city-or-region"), searched)
            .autofocus()
            .key("search"),
        list.expand().key("list"),
    ]
    .spacing(6.0)
    .margin(Insets::all(6.0))
    .min_size(0.0, ZONES_HEIGHT)
    .on_key(move |keystroke| {
        let entered =
            keystroke.pressed && matches!(keystroke.keysym, Keysym::Return | Keysym::KP_Enter);
        entered.then(|| first.clone()).flatten().map(&picked)
    });
    dialog(title, close, content).width(ZONES_WIDTH).into()
}

fn time_dialog(chosen: &Chosen) -> View<Shown> {
    let first = first_of(chosen.year, chosen.month);
    let title = first
        .map(|first| meridian_time::date(first, meridian_time::Written::MonthYear))
        .unwrap_or_default();
    let turn = |name: &str, called: String, by: i32| {
        row_button(name, &called, Shown::DateTime(Message::Month(by)))
    };
    let heading = row![
        turn("go-previous-symbolic", tr!("previous-month"), -1),
        label(title)
            .font(meridian_toolkit::Font::HEADING)
            .align(Align::Center, Align::Center)
            .expand_width(),
        turn("go-next-symbolic", tr!("next-month"), 1),
    ];
    // Weeks start on Monday.
    let lead = first.map_or(0, |first| {
        i32::from(first.weekday().to_monday_zero_offset())
    });
    let mut cells: Vec<View<_>> = Vec::new();
    for at in 0..7 {
        // 2024-01-01 is a Monday.
        let day = meridian_time::date(
            jiff::civil::date(2024, 1, 1 + i8::try_from(at).unwrap_or(0)),
            meridian_time::Written::ShortWeekday,
        );
        cells.push(
            label(day)
                .opacity(meridian_toolkit::style::DIM)
                .align(Align::Center, Align::Center)
                .cell(at, 0, 1, 1)
                .key(("weekday", at))
                .into(),
        );
    }
    for day in 1..=days_in(chosen.year, chosen.month) {
        let at = usize::try_from(lead + day - 1).unwrap_or_default();
        let picked = day == chosen.day;
        let cell = overlay![label(day.to_string()).align(Align::Center, Align::Center)]
            .min_size(DAY, DAY)
            .radius(meridian_toolkit::style::control_radius(DAY))
            .hover_background(Paint::Foreground(0.07))
            .pressed_background(Paint::Foreground(0.16))
            .on_press(Shown::DateTime(Message::Day(day)))
            .cell(at % 7, at / 7 + 1, 1, 1)
            .key(("day", day));
        cells.push(if picked {
            cell.background(paint::ACCENT)
                .foreground(paint::ON_ACCENT)
                .into()
        } else {
            cell.into()
        });
    }
    let time = clock_with_step(
        (chosen.hour.round() as u32) * 60 + (chosen.minute.round() as u32),
        1.0,
        6.0,
        |minutes| Shown::DateTime(Message::Time(minutes)),
    );
    let content = column![
        heading.key("heading"),
        grid(cells).key("days"),
        time.key("time"),
        button(tr!("set"))
            .large()
            .suggested()
            .on_press(Shown::DateTime(Message::Set))
            .key("set"),
    ]
    .spacing(18.0)
    .margin(Insets::all(18.0));
    dialog(tr!("date-time"), Shown::DateTime(Message::Close), content)
        .width(0.0)
        .into()
}

fn first_of(year: i32, month: i32) -> Option<jiff::civil::Date> {
    jiff::civil::Date::new(i16::try_from(year).ok()?, i8::try_from(month).ok()?, 1).ok()
}

fn days_in(year: i32, month: i32) -> i32 {
    first_of(year, month).map_or(31, |first| first.days_in_month().into())
}

fn local_time(chosen: &Chosen) -> Option<jiff::Timestamp> {
    let at = jiff::civil::DateTime::new(
        chosen.year.try_into().ok()?,
        chosen.month.try_into().ok()?,
        chosen.day.try_into().ok()?,
        chosen.hour as i8,
        chosen.minute as i8,
        0,
        0,
    )
    .ok()?;
    at.to_zoned_datetime(jiff::tz::TimeZone::system())
        .ok()
        .map(|at| at.timestamp())
}

fn call(
    sender: &Sender<Shown>,
    method: &'static str,
    body: impl serde::Serialize + zbus::zvariant::DynamicType + 'static,
    failed: String,
) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let asked = async {
            let connection = meridian_loop::bus::system().await?;
            let names = (TIMEDATED, TIMEDATED_PATH, TIMEDATED);
            meridian_loop::bus::ask_authorized::<()>(&connection, names, method, &body).await?;
            Ok::<_, zbus::Error>(connection)
        };
        match asked.await {
            Ok(connection) => {
                let properties =
                    bus::properties(&connection, TIMEDATED, TIMEDATED_PATH, TIMEDATED).await;
                if !properties.is_empty() {
                    sender.send(Shown::DateTime(Message::Timedated(properties)));
                }
            }
            Err(error) => {
                tracing::warn!("timedated did not {method}: {error}");
                if !bus::is_dismissed(&error) {
                    sender.send(Shown::Toast(failed));
                }
            }
        }
    });
}

fn now() -> String {
    meridian_time::date_time(
        meridian_time::now().datetime(),
        meridian_time::Written::WeekdayDayMonthYear,
        clock_format(),
    )
}

fn canonical_zone(zone: &str) -> &str {
    match zone {
        "Europe/Kiev" => "Europe/Kyiv",
        _ => zone,
    }
}

/// Europe/Kyiv as "Kyiv, Europe (EEST, UTC+03:00)".
pub fn describe_zone(zone: &str) -> String {
    let canonical = canonical_zone(zone);
    let (region, city) = canonical.rsplit_once('/').unwrap_or(("", canonical));
    let place = if region.is_empty() {
        city.replace('_', " ")
    } else {
        format!("{}, {}", city.replace('_', " "), region.replace('_', " "))
    };
    let offset = meridian_time::zone(canonical)
        .or_else(|| meridian_time::zone(zone))
        .map(|zone| {
            meridian_time::now()
                .with_time_zone(zone)
                .strftime("%Z, UTC%:z")
                .to_string()
        });
    match offset {
        Some(offset) => format!("{place} ({offset})"),
        None => place,
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::surface::{Component, Surface};
    use meridian_toolkit::testing::Driver;

    use super::*;

    struct Empty;
    impl Component for Empty {
        type Message = Shown;
        fn update(&mut self, _: Shown) {}
        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
            Vec::new()
        }
    }

    #[test]
    fn clock_timer_runs_only_while_date_time_page_is_showing() {
        let driver = Driver::new(|_| Empty);
        let mut page = DateTime {
            sender: driver.sender(),
            service: ServiceState::Checking,
            timedated: Properties::new(),
            zones: None,
            open: None,
            clock: None,
        };
        assert!(page.clock.is_none());
        page.showing(true);
        assert!(page.clock.is_some());
        page.showing(false);
        assert!(page.clock.is_none());
    }

    #[test]
    fn empty_timedated_update_after_available_preserves_controls() {
        let driver = Driver::new(|_| Empty);
        let mut page = DateTime {
            sender: driver.sender(),
            service: ServiceState::Checking,
            timedated: Properties::new(),
            zones: None,
            open: None,
            clock: None,
        };
        let ui = Ui::default();
        let mut props = Properties::new();
        props.insert("Timezone".to_owned(), bus::owned("Europe/Kyiv"));
        page.update(&ui, &Shown::DateTime(Message::Timedated(props)));
        assert_eq!(page.service, ServiceState::Available);

        page.update(&ui, &Shown::DateTime(Message::Timedated(Properties::new())));
        assert_eq!(page.service, ServiceState::Available);
        assert_eq!(
            get::<String>(&page.timedated, "Timezone").as_deref(),
            Some("Europe/Kyiv")
        );
    }

    #[test]
    fn local_time_zones_lists_canonical_iana_zones() {
        let zones = local_time_zones();
        assert!(zones.iter().any(|zone| zone == "UTC"));
        assert!(zones.iter().any(|zone| zone == "Europe/Kyiv"));
        assert!(!zones.iter().any(|zone| zone.starts_with("posix/")));
    }

    #[test]
    fn legacy_kiev_timezone_displays_as_kyiv() {
        assert!(describe_zone("Europe/Kiev").starts_with("Kyiv, Europe"));
        assert!(describe_zone("Europe/Kyiv").starts_with("Kyiv, Europe"));
    }

    #[test]
    fn checking_date_time_reserves_set_automatically_row_slot() {
        use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

        struct DateTimeHarness {
            page: DateTime,
            ui: Ui,
        }

        impl App for DateTimeHarness {
            type Message = Shown;
            fn update(&mut self, message: Self::Message) {
                self.page.update(&self.ui, &message);
            }
            fn body(&self, _cx: &Context) -> Body<Self::Message> {
                Body::page(ToolkitPage::new(self.page.view(&self.ui)))
            }
        }

        let app = AppDriver::new(|sender| DateTimeHarness {
            page: DateTime {
                sender,
                service: ServiceState::Checking,
                timedated: Properties::new(),
                zones: None,
                open: None,
                clock: None,
            },
            ui: Ui::default(),
        });
        assert!(app.shows("Set Automatically"));
    }
}
