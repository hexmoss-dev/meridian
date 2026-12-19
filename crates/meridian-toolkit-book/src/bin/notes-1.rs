use std::process::ExitCode;

use meridian_toolkit::prelude::*;

const ID: &str = "com.example.Notes";

// ANCHOR: data
#[derive(Debug, Clone)]
struct Note {
    id: u64,
    title: String,
    body: String,
}

#[derive(Debug, Clone)]
enum Message {
    Select(u64),
    TitleChanged(String),
    BodyChanged(String),
}
// ANCHOR_END: data

struct NotesApp {
    notes: Vec<Note>,
    selected: u64,
}

impl NotesApp {
    fn new(_: Sender<Message>) -> Self {
        Self {
            notes: vec![
                Note {
                    id: 1,
                    title: "Weekend Plan".to_owned(),
                    body: "Pick up fresh coffee beans, finish the desk shelf, and head out to the lake before noon.".to_owned(),
                },
                Note {
                    id: 2,
                    title: "Reading List".to_owned(),
                    body: "The Elements of Typographic Style\nDesigning Data-Intensive Applications\nA Pattern Language".to_owned(),
                },
                Note {
                    id: 3,
                    title: "Packing Checklist".to_owned(),
                    body: "Charger, notebook, lightweight jacket, and camera batteries.".to_owned(),
                },
            ],
            selected: 1,
        }
    }

    fn current(&self) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == self.selected)
    }

    fn current_mut(&mut self) -> Option<&mut Note> {
        self.notes.iter_mut().find(|note| note.id == self.selected)
    }

    // ANCHOR: sidebar
    fn sidebar(&self) -> View<Message> {
        let rows: Vec<View<Message>> = self
            .notes
            .iter()
            .map(|note| {
                let label = if note.title.trim().is_empty() {
                    "Untitled Note"
                } else {
                    note.title.as_str()
                };
                sidebar_item(
                    "document-edit-symbolic",
                    label,
                    note.id == self.selected,
                    Message::Select(note.id),
                )
                .key(note.id)
            })
            .collect();

        sidebar([(sidebar_title("Notes").key("notes"), rows)]).into()
    }
    // ANCHOR_END: sidebar

    // ANCHOR: editor
    fn editor(&self) -> Page<Message> {
        let Some(note) = self.current() else {
            return Page::new(
                empty_state("document-edit-symbolic", "No Note Selected")
                    .description("Choose a note from the sidebar."),
            );
        };

        let title = if note.title.trim().is_empty() {
            "Untitled Note"
        } else {
            note.title.as_str()
        };

        let fields = card_list([entry_row(
            "Title",
            entry(&note.title).on_input(Message::TitleChanged),
        )]);
        let body = text_area(&note.body)
            .placeholder("Write your note…")
            .min_height(260.0)
            .on_input(Message::BodyChanged);

        let content = col![fields, body]
            .spacing(16.0)
            .margin(Insets::all(20.0).top(8.0))
            .clamp(640.0, 360.0);

        Page::scrolled(content).title(title)
    }
    // ANCHOR_END: editor
}

impl App for NotesApp {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Select(id) => self.selected = id,
            Message::TitleChanged(title) => {
                if let Some(note) = self.current_mut() {
                    note.title = title;
                }
            }
            Message::BodyChanged(body) => {
                if let Some(note) = self.current_mut() {
                    note.body = body;
                }
            }
        }
    }

    // ANCHOR: body
    fn body(&self, _: &Context) -> Body<Message> {
        Body::sidebar(self.sidebar(), self.editor()).window_title("Notes")
    }
    // ANCHOR_END: body
}

fn main() -> ExitCode {
    Program::new(ID)
        .name("Notes")
        .size(860, 560)
        .min_size(520, 400)
        .run(NotesApp::new)
}
