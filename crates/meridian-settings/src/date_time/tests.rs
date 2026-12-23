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
