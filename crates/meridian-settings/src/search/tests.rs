use meridian_config::groups;
use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::{Message, Page, Search, Ui};

struct SearchHarness;

impl App for SearchHarness {
    type Message = Message;

    fn update(&mut self, _message: Message) {}

    fn body(&self, _: &Context) -> Body<Message> {
        Body::page(ToolkitPage::new(Search.view(&Ui::default())))
    }
}

#[test]
fn search_page_shows_sort_by_most_used_off_by_default() {
    assert!(!groups::Search::default().sort_by_most_used);
    let app = AppDriver::new(|_| SearchHarness);
    assert!(app.shows("Calculator"));
    assert!(app.shows("Open Windows"));
    assert!(app.shows("Settings"));
    assert!(app.shows("Apps"));
    assert!(app.shows("Sort Apps by Most Used"));
    assert!(app.shows(
        "Order apps by how often they are started; turning this off clears recorded counts"
    ));
}
