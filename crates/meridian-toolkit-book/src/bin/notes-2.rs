use std::{process::ExitCode, time::Duration};

use meridian_toolkit::prelude::*;

const ID: &str = "com.example.Notes";
const UNDO_FOR: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
struct Note {
    id: u64,
    title: String,
    body: String,
}

// ANCHOR: message
#[derive(Debug, Clone)]
enum Message {
    Select(u64),
    NewNote,
    SearchChanged(String),
    TitleChanged(String),
    BodyChanged(String),
    DeleteCurrent,
    UndoDelete,
    ForgetDeleted,
}
// ANCHOR_END: message

struct NotesApp {
    notes: Vec<Note>,
    next_id: u64,
    selected: Option<u64>,
    query: String,
    removed: Option<(usize, Note)>,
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
            next_id: 4,
            selected: Some(1),
            query: String::new(),
            removed: None,
        }
    }

    fn current(&self) -> Option<&Note> {
        let id = self.selected?;
        self.notes.iter().find(|note| note.id == id)
    }

    fn current_mut(&mut self) -> Option<&mut Note> {
        let id = self.selected?;
        self.notes.iter_mut().find(|note| note.id == id)
    }

    // ANCHOR: filter
    fn matching(&self) -> Vec<&Note> {
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return self.notes.iter().collect();
        }
        self.notes
            .iter()
            .filter(|note| {
                note.title.to_lowercase().contains(&needle)
                    || note.body.to_lowercase().contains(&needle)
            })
            .collect()
    }
    // ANCHOR_END: filter

    // ANCHOR: sidebar
    fn sidebar(&self) -> View<Message> {
        let search = search_entry(&self.query, "Search notes", Message::SearchChanged)
            .margin(Insets::xy(8.0, 8.0));

        let matches = self.matching();
        let list: View<Message> = if matches.is_empty() {
            label(if self.notes.is_empty() {
                "No notes yet"
            } else {
                "No matching notes"
            })
            .font(Font::SMALL)
            .margin(Insets::xy(14.0, 12.0))
            .into()
        } else {
            let rows: Vec<View<Message>> = matches
                .into_iter()
                .map(|note| {
                    let name = if note.title.trim().is_empty() {
                        "Untitled Note"
                    } else {
                        note.title.as_str()
                    };
                    sidebar_item(
                        "document-edit-symbolic",
                        name,
                        self.selected == Some(note.id),
                        Message::Select(note.id),
                    )
                    .key(note.id)
                })
                .collect();
            sidebar([(sidebar_title("Notes").key("notes"), rows)])
                .expand_height()
                .into()
        };

        col![search, list].into()
    }
    // ANCHOR_END: sidebar

    fn editor(&self) -> Page<Message> {
        let Some(note) = self.current() else {
            return Page::new(
                empty_state("document-edit-symbolic", "No Note Selected")
                    .description("Create a new note or choose one from the sidebar.")
                    .action("New Note", Message::NewNote),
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

        let delete = icon_button("user-trash-symbolic", "Delete Note")
            .destructive()
            .on_press(Message::DeleteCurrent);

        Page::scrolled(content).title(title).action(delete)
    }
}

impl App for NotesApp {
    type Message = Message;

    // ANCHOR: update
    fn update(&mut self, message: Message) {
        match message {
            Message::Select(id) => self.selected = Some(id),
            Message::NewNote => {
                let id = self.next_id;
                self.next_id += 1;
                self.notes.insert(
                    0,
                    Note {
                        id,
                        title: String::new(),
                        body: String::new(),
                    },
                );
                self.query.clear();
                self.selected = Some(id);
            }
            Message::SearchChanged(query) => self.query = query,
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
            Message::DeleteCurrent => {
                let Some(id) = self.selected else {
                    return;
                };
                if let Some(pos) = self.notes.iter().position(|note| note.id == id) {
                    let removed = self.notes.remove(pos);
                    self.selected = self
                        .notes
                        .get(pos)
                        .or_else(|| self.notes.last())
                        .map(|note| note.id);
                    self.removed = Some((pos, removed));
                }
            }
            Message::UndoDelete => {
                if let Some((pos, note)) = self.removed.take() {
                    let at = pos.min(self.notes.len());
                    self.selected = Some(note.id);
                    self.notes.insert(at, note);
                }
            }
            Message::ForgetDeleted => self.removed = None,
        }
    }
    // ANCHOR_END: update

    // ANCHOR: body
    fn body(&self, _: &Context) -> Body<Message> {
        let add = icon_button("list-add-symbolic", "New Note").on_press(Message::NewNote);
        let undo_toast = self.removed.as_ref().map(|(_, note)| {
            let label = if note.title.trim().is_empty() {
                "Note removed".to_owned()
            } else {
                format!("{} removed", note.title)
            };
            toast(label, Message::ForgetDeleted)
                .action("Undo", Message::UndoDelete)
                .timeout(UNDO_FOR)
        });

        Body::sidebar(self.sidebar(), self.editor())
            .window_title("Notes")
            .action(add)
            .shortcut("<Control>n", Message::NewNote)
            .over(undo_toast)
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
