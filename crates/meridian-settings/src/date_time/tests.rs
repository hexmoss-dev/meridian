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
fn empty_timedated_update_after_available_preserves_controls() {
    let driver = Driver::new(|_| Empty);
    let mut page = DateTime {
        sender: driver.sender(),
        service: ServiceState::Checking,
        timedated: Properties::new(),
        zones: None,
        open: None,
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
        },
        ui: Ui::default(),
    });
    assert!(app.shows("Set Automatically"));
}

#[test]
fn month_stepping_clamps_year_within_valid_bounds() {
    let driver = Driver::new(|_| Empty);
    let mut page = DateTime {
        sender: driver.sender(),
        service: ServiceState::Available,
        timedated: Properties::new(),
        zones: None,
        open: Some(Open::Time(Chosen {
            year: 2100,
            month: 12,
            day: 31,
            hour: 12.0,
            minute: 0.0,
        })),
    };
    let ui = Ui::default();
    page.update(&ui, &Shown::DateTime(Message::Month(1)));
    let Some(Open::Time(chosen)) = &page.open else {
        panic!("time dialog remained open");
    };
    assert_eq!((chosen.year, chosen.month), (2100, 12));

    page.open = Some(Open::Time(Chosen {
        year: 1970,
        month: 1,
        day: 1,
        hour: 0.0,
        minute: 0.0,
    }));
    page.update(&ui, &Shown::DateTime(Message::Month(-1)));
    let Some(Open::Time(chosen)) = &page.open else {
        panic!("time dialog remained open");
    };
    assert_eq!((chosen.year, chosen.month), (1970, 1));
}

#[test]
fn invalid_manual_time_emits_toast_instead_of_dropping_silently() {
    use std::{cell::RefCell, rc::Rc};

    struct Capture {
        toasts: Rc<RefCell<Vec<String>>>,
    }
    impl Component for Capture {
        type Message = Shown;
        fn update(&mut self, message: Shown) {
            if let Shown::Toast(text) = message {
                self.toasts.borrow_mut().push(text);
            }
        }
        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
            Vec::new()
        }
    }

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&toasts);
    let mut driver = Driver::new(move |_| Capture { toasts: captured });
    let mut page = DateTime {
        sender: driver.sender(),
        service: ServiceState::Available,
        timedated: Properties::new(),
        zones: None,
        open: Some(Open::Time(Chosen {
            year: 2025,
            month: 2,
            day: 31,
            hour: 12.0,
            minute: 0.0,
        })),
    };
    let ui = Ui::default();
    page.update(&ui, &Shown::DateTime(Message::Set));
    driver.settle();
    assert!(
        !toasts.borrow().is_empty(),
        "invalid local_time must emit a toast instead of failing silently"
    );
}

#[test]
fn calendar_weekday_headers_and_lead_follow_first_weekday() {
    let jan_2024 = jiff::civil::date(2024, 1, 1); // Monday
    assert_eq!(month_lead(jan_2024, jiff::civil::Weekday::Monday), 0);
    assert_eq!(month_lead(jan_2024, jiff::civil::Weekday::Sunday), 1);

    let mon = weekday_headers(jiff::civil::Weekday::Monday);
    let sun = weekday_headers(jiff::civil::Weekday::Sunday);
    assert_eq!(sun[0], mon[6]);
    assert_eq!(sun[1], mon[0]);
}
