use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;

struct ThemesHarness {
    page: Themes,
    ui: Ui,
}

impl App for ThemesHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

#[test]
fn themes_reserves_cursor_section_height_before_found_arrives() {
    let mut app = AppDriver::with_size(800.0, 900.0, |_| ThemesHarness {
        page: Themes {
            found: None,
            tiles: Rc::from([]),
            dark: DarkChoice::default(),
        },
        ui: Ui::default(),
    });
    assert!(app.shows("Cursor"));
    assert!(app.shows("Cursor Size"));

    app.send(Shown::Themes(Message::Found(Rc::new(Found {
        icons: Vec::new(),
        gtk: Vec::new(),
        cursors: vec![(
            Theme {
                id: "default".to_owned(),
                name: "Default Cursor".to_owned(),
            },
            Vec::new(),
        )],
    }))));
    assert!(app.shows("Default Cursor"));
}
