//! Real `meridian-toolkit` desktop application spawned in its own child process
//! by the E2E journeys.

use std::io::Write;

use meridian_toolkit::{
    App, Axis, Body, Context, Page, Program, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    button, column, entry, lazy_grid, list_row, scroll, section, sections, sidebar, sidebar_item,
    sidebar_title, slider,
};

#[derive(Clone)]
enum Message {
    SelectSection(usize),
    NotesChanged(String),
    ActionPressed,
}

struct E2eToolkitApp {
    title: String,
    section: usize,
    notes: String,
    presses: usize,
}

impl App for E2eToolkitApp {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::SelectSection(index) => self.section = index,
            Message::NotesChanged(text) => {
                self.notes = text;
                println!("E2E_NOTES={}", self.notes);
                let _ = std::io::stdout().flush();
            }
            Message::ActionPressed => {
                self.presses += 1;
                println!("E2E_PRESSES={}", self.presses);
                let _ = std::io::stdout().flush();
            }
        }
    }

    fn body(&self, _cx: &Context) -> Body<Message> {
        let nav = sidebar([(
            sidebar_title(&self.title),
            vec![
                sidebar_item(
                    "view-grid-symbolic",
                    "Overview",
                    self.section == 0,
                    Message::SelectSection(0),
                ),
                sidebar_item(
                    "folder-symbolic",
                    "Workspace",
                    self.section == 1,
                    Message::SelectSection(1),
                ),
            ],
        )]);

        let form = sections([section("Adaptive Form").rows([list_row("Reflow Setting")
            .subtitle("Controls adaptive trailing to stacked row layout on resize")
            .in_form()
            .suffix(slider(0.5, |_, _| Message::ActionPressed).accessible_name("Form Slider"))])]);

        let notes_field = entry(&self.notes)
            .placeholder("E2E Notes")
            .on_input(Message::NotesChanged)
            .accessible_name("E2E Notes")
            .min_size(160.0, 36.0);

        let tiles = scroll(
            Axis::Down,
            lazy_grid(1, 8, (140.0, 64.0), |index| {
                button(format!("Tile {index}"))
                    .min_size(140.0, 64.0)
                    .on_press(Message::ActionPressed)
                    .key(index)
            })
            .fit_columns(1, 6)
            .spacing(12.0),
        )
        .min_size(160.0, 220.0)
        .expand();

        let page = Page::scrolled(
            column([View::from(form), View::from(notes_field), View::from(tiles)])
                .spacing(12.0)
                .margin(meridian_toolkit::Insets::all(12.0)),
        )
        .title(&self.title)
        .action(button("Toolbar Action").on_press(Message::ActionPressed));

        Body::sidebar(nav, page)
    }
}

#[test]
#[ignore = "real meridian-toolkit child app spawned by E2E journeys"]
pub fn toolkit_app_process() {
    let app_id =
        std::env::var("E2E_APP_ID").unwrap_or_else(|_| "org.hexmoss.meridian.E2eClient".to_owned());
    let title = std::env::var("E2E_APP_TITLE").unwrap_or_else(|_| "E2E Client".to_owned());
    let width = std::env::var("E2E_APP_WIDTH")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(720);
    let height = std::env::var("E2E_APP_HEIGHT")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(520);

    let exit = Program::new(app_id)
        .name(title.clone())
        .size(width, height)
        .min_size(360, 360)
        .multi_instance()
        .run(move |_| E2eToolkitApp {
            title,
            section: 0,
            notes: String::new(),
            presses: 0,
        });
    assert_eq!(exit, std::process::ExitCode::SUCCESS);
}
