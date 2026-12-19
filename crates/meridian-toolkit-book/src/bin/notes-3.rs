use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use meridian_toolkit::{
    prelude::*,
    settings::{Group, Keys, Settings},
};
use serde::{Deserialize, Serialize};

const ID: &str = "com.example.Notes";
const UNDO_FOR: Duration = Duration::from_secs(5);

// ANCHOR: prefs
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
struct Preferences {
    /// Order notes alphabetically by title instead of creation order.
    sort_alphabetically: bool,
}

impl Group for Preferences {
    const NAME: &'static str = "preferences";
}
// ANCHOR_END: prefs

#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    id: u64,
    title: String,
    body: String,
}

// ANCHOR: storage
fn notes_file(folder: &Path) -> PathBuf {
    folder.join("notes.tsv")
}

fn encode(notes: &[Note]) -> String {
    let mut out = String::new();
    for note in notes {
        let title = note.title.replace(['\t', '\n', '\r'], " ");
        let body = note
            .body
            .replace('\t', " ")
            .replace('\n', "\\n")
            .replace('\r', "");
        out.push_str(&note.id.to_string());
        out.push('\t');
        out.push_str(&title);
        out.push('\t');
        out.push_str(&body);
        out.push('\n');
    }
    out
}

fn read_notes(path: &Path) -> io::Result<Vec<Note>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut notes = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(id), Some(title), Some(body)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if let Ok(id) = id.parse::<u64>() {
            notes.push(Note {
                id,
                title: title.to_owned(),
                body: body.replace("\\n", "\n"),
            });
        }
    }
    Ok(notes)
}

fn write_notes(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tsv.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}
// ANCHOR_END: storage

#[derive(Debug, Clone)]
enum Message {
    Loaded(Result<Vec<Note>, String>),
    Saved(Result<(), String>),
    Select(u64),
    NewNote,
    SearchChanged(String),
    TitleChanged(String),
    BodyChanged(String),
    DeleteCurrent,
    UndoDelete,
    ForgetDeleted,
    OpenPrefs(bool),
    ToggleSort,
    PrefsChanged(Preferences),
    DismissError,
}

struct NotesApp {
    sender: Sender<Message>,
    file: PathBuf,
    settings: Settings,
    prefs: Preferences,
    prefs_open: bool,
    notes: Vec<Note>,
    next_id: u64,
    selected: Option<u64>,
    query: String,
    removed: Option<(usize, Note)>,
    error: Option<String>,
    loaded: bool,
    saving: Option<Task>,
    _loading: Option<Task>,
}

impl NotesApp {
    fn new(sender: &Sender<Message>, folder: &Path, settings: Settings) -> Self {
        let file = notes_file(folder);
        let path = file.clone();
        let loading = sender.spawn(async move {
            let result = read_notes(&path).map_err(|err| err.to_string());
            Message::Loaded(result)
        });
        let prefs = settings.get();
        Self {
            sender: sender.clone(),
            file,
            settings,
            prefs,
            prefs_open: false,
            notes: Vec::new(),
            next_id: 1,
            selected: None,
            query: String::new(),
            removed: None,
            error: None,
            loaded: false,
            saving: None,
            _loading: Some(loading),
        }
    }

    fn save(&mut self) {
        let path = self.file.clone();
        let text = encode(&self.notes);
        self.saving = Some(self.sender.spawn(async move {
            let result = write_notes(&path, &text).map_err(|err| err.to_string());
            Message::Saved(result)
        }));
    }

    fn current(&self) -> Option<&Note> {
        let id = self.selected?;
        self.notes.iter().find(|note| note.id == id)
    }

    fn current_mut(&mut self) -> Option<&mut Note> {
        let id = self.selected?;
        self.notes.iter_mut().find(|note| note.id == id)
    }

    fn visible_notes(&self) -> Vec<&Note> {
        let needle = self.query.trim().to_lowercase();
        let mut list: Vec<&Note> = self
            .notes
            .iter()
            .filter(|note| {
                needle.is_empty()
                    || note.title.to_lowercase().contains(&needle)
                    || note.body.to_lowercase().contains(&needle)
            })
            .collect();
        if self.prefs.sort_alphabetically {
            list.sort_by_key(|note| note.title.to_lowercase());
        }
        list
    }

    fn sidebar(&self) -> View<Message> {
        let search = search_entry(&self.query, "Search notes", Message::SearchChanged)
            .margin(Insets::xy(8.0, 8.0));

        let matches = self.visible_notes();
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

    fn editor(&self) -> Page<Message> {
        let banner_view = self.error.as_deref().map(|err| {
            banner(format!("Could not access notes file: {err}"))
                .warning()
                .on_dismiss(Message::DismissError)
                .margin(Insets::xy(20.0, 8.0))
        });

        let Some(note) = self.current() else {
            let empty = empty_state("document-edit-symbolic", "No Notes")
                .description("Create a note to start writing.")
                .action("New Note", Message::NewNote);
            return Page::new(col![..banner_view, empty]);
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

        let content = col![..banner_view, fields, body]
            .spacing(16.0)
            .margin(Insets::all(20.0).top(8.0))
            .clamp(640.0, 360.0);

        let delete = icon_button("user-trash-symbolic", "Delete Note")
            .destructive()
            .on_press(Message::DeleteCurrent);

        Page::scrolled(content).title(title).action(delete)
    }

    // ANCHOR: prefs_dialog
    fn preferences_dialog(&self) -> Option<View<Message>> {
        self.prefs_open.then(|| {
            let content = col![
                section("Sidebar").contents([card_list([switch_row(
                    "Sort Alphabetically",
                    self.prefs.sort_alphabetically,
                    Message::ToggleSort,
                )
                .subtitle("Order the note list from A to Z")])])
            ]
            .margin(Insets::all(20.0));
            dialog("Preferences", Message::OpenPrefs(false), content)
                .width(460.0)
                .into()
        })
    }
    // ANCHOR_END: prefs_dialog
    fn create_note(&mut self) {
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
        self.save();
    }

    fn delete_current(&mut self) {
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
            self.save();
        }
    }

    fn undo_delete(&mut self) {
        if let Some((pos, note)) = self.removed.take() {
            let at = pos.min(self.notes.len());
            self.selected = Some(note.id);
            self.notes.insert(at, note);
            self.save();
        }
    }
}

impl App for NotesApp {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Loaded(Ok(notes)) => {
                self.loaded = true;
                self.next_id = notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
                self.selected = notes.first().map(|n| n.id);
                self.notes = notes;
            }
            Message::Loaded(Err(err)) => {
                self.loaded = true;
                self.error = Some(err);
            }
            Message::Saved(Ok(())) => self.saving = None,
            Message::Saved(Err(err)) => {
                self.saving = None;
                self.error = Some(err);
            }
            Message::Select(id) => self.selected = Some(id),
            Message::NewNote => self.create_note(),
            Message::SearchChanged(query) => self.query = query,
            Message::TitleChanged(title) => {
                if let Some(note) = self.current_mut() {
                    note.title = title;
                    self.save();
                }
            }
            Message::BodyChanged(body) => {
                if let Some(note) = self.current_mut() {
                    note.body = body;
                    self.save();
                }
            }
            Message::DeleteCurrent => self.delete_current(),
            Message::UndoDelete => self.undo_delete(),
            Message::ForgetDeleted => self.removed = None,
            Message::OpenPrefs(open) => self.prefs_open = open,
            Message::ToggleSort => {
                self.prefs.sort_alphabetically = !self.prefs.sort_alphabetically;
                let sorted = self.prefs.sort_alphabetically;
                self.settings.change::<Preferences>(move |kept| {
                    kept.sort_alphabetically = sorted;
                });
            }
            Message::PrefsChanged(prefs) => self.prefs = prefs,
            Message::DismissError => self.error = None,
        }
    }

    fn body(&self, _: &Context) -> Body<Message> {
        let add = icon_button("list-add-symbolic", "New Note").on_press(Message::NewNote);
        let undo_toast = self.removed.as_ref().map(|(_, note)| {
            let text = if note.title.trim().is_empty() {
                "Note removed".to_owned()
            } else {
                format!("{} removed", note.title)
            };
            toast(text, Message::ForgetDeleted)
                .action("Undo", Message::UndoDelete)
                .timeout(UNDO_FOR)
        });
        let overlays: Vec<View<Message>> = undo_toast
            .map(View::from)
            .into_iter()
            .chain(self.preferences_dialog())
            .collect();

        let prefs_item =
            MenuItem::new("Preferences…", Message::OpenPrefs(true)).shortcut("<Control>comma");

        Body::sidebar(self.sidebar(), self.editor())
            .window_title("Notes")
            .action(add)
            .shortcut("<Control>n", Message::NewNote)
            .shortcut("<Control>comma", Message::OpenPrefs(true))
            .menu(vec![vec![prefs_item]])
            .over(overlays)
    }

    fn subscriptions(&self, _: &Context) -> Vec<Subscription<Message>> {
        vec![self.settings.followed().map(Message::PrefsChanged)]
    }
}

fn main() -> ExitCode {
    Program::new(ID)
        .name("Notes")
        .size(860, 560)
        .min_size(520, 400)
        .run(|sender| {
            let folder = meridian_toolkit::files::data_folder(ID);
            NotesApp::new(&sender, &folder, Settings::of(ID))
        })
}

// ANCHOR: tests
#[cfg(test)]
mod tests {
    use meridian_toolkit::testing::AppDriver;

    use super::*;

    fn open_notes(folder: &Path) -> AppDriver<NotesApp> {
        let settings = Settings::in_folder(&folder.join("settings"));
        let mut app = AppDriver::new(|sender| NotesApp::new(&sender, folder, settings));
        app.run_until("notes loaded", |app| app.with(|a| a.loaded));
        app
    }

    #[test]
    fn creating_and_editing_a_note_persists_to_disk() {
        let folder = tempfile::tempdir().unwrap();
        let mut app = open_notes(folder.path());
        assert!(app.shows("No Notes"));

        app.press_nth("New Note", 0);
        app.type_into("Title", "Grocery List");
        app.run_until("saved to disk", |app| app.with(|a| a.saving.is_none()));

        let saved = fs::read_to_string(notes_file(folder.path())).unwrap();
        assert!(saved.contains("Grocery List"));
    }

    #[test]
    fn deleting_a_note_can_be_undone() {
        let folder = tempfile::tempdir().unwrap();
        write_notes(&notes_file(folder.path()), "1\tMeeting\tAgenda\n").unwrap();
        let mut app = open_notes(folder.path());
        assert!(app.shows("Meeting"));

        app.press("Delete Note");
        assert!(app.shows("Meeting removed"));

        app.press("Undo");
        assert!(app.shows("Meeting"));
    }
}
// ANCHOR_END: tests
