use meridian_toolkit::testing::AppDriver;

use super::{Demo, DemoPage, PARTS, PATTERNS};

#[test]
fn every_page_opens_from_the_sidebar() {
    let mut demo = AppDriver::new(Demo::new);
    for page in PARTS.into_iter().chain(PATTERNS) {
        demo.press(page.title());
        assert_eq!(demo.with(|demo| demo.open), page);
    }
}

#[test]
fn a_narrow_window_picks_a_page_from_its_sidebar_and_shows_details_when_asked() {
    let mut demo = AppDriver::new(Demo::new);
    demo.press("Tables");
    demo.resize(500.0, 640.0);
    demo.press("Show Sidebar");
    demo.press("Lists");
    assert_eq!(demo.with(|demo| demo.open), DemoPage::Lists);
    demo.press("Window Menu");
    demo.press("Show Details");
    assert!(demo.shows("A part every app is made of"));
}

#[test]
fn sidebar_search_filters_pages_and_clears_back_to_all_sections() {
    let mut demo = AppDriver::new(Demo::new);
    demo.send(super::Message::SidebarSearch("tab".to_owned()));
    assert!(demo.shows("Tables"));
    assert!(!demo.shows("Lists"));
    assert!(!demo.shows("Parts"));
    demo.send(super::Message::SidebarSearch("zzzz".to_owned()));
    assert!(demo.shows("No matching pages"));
    assert!(!demo.shows("Tables"));
    demo.send(super::Message::SidebarSearch(String::new()));
    assert!(demo.shows("Parts"));
    assert!(demo.shows("Lists"));
    assert!(demo.shows("Tables"));
}
