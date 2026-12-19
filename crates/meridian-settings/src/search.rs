//! What Search finds besides the apps, which meridian-shell reads.

use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{Sender, View, sections};

use crate::{
    config,
    rows::group,
    window::{Message, Page, Ui},
};

struct Search;

pub fn page(_: &Sender<Message>) -> Box<dyn Page> {
    Box::new(Search)
}

impl Page for Search {
    fn view(&self, _: &Ui) -> View<Message> {
        sections([
            group(
                tr!("search"),
                tr!("what-it-finds-besides-the-apps"),
                [
                    config::switch::<groups::Search>(
                        |search| &mut search.sums,
                        "sums",
                        tr!("sums"),
                        tr!("worked-out-as-they-are-typed"),
                    ),
                    config::switch::<groups::Search>(
                        |search| &mut search.open_windows,
                        "open-windows",
                        tr!("open-windows"),
                        tr!("found-by-their-titles-and-brought"),
                    ),
                    config::switch::<groups::Search>(
                        |search| &mut search.settings_pages,
                        "settings-pages",
                        tr!("settings-2"),
                        tr!("its-pages-opened-where-they-are"),
                    ),
                ],
            ),
            group(
                tr!("apps"),
                "",
                [config::switch::<groups::Search>(
                    |search| &mut search.sort_by_most_used,
                    "sort-by-most-used",
                    tr!("sort-apps-by-most-used"),
                    tr!("order-apps-by-how-often-started"),
                )],
            ),
        ])
        .into()
    }
}

#[cfg(test)]
mod tests {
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
}
