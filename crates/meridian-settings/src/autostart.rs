//! What starts at login, as the session reads the autostart directories:
//! the user's own entries, which can be added from the installed apps and
//! removed, and the system's, turned off for the user alone by a copy of
//! the entry in the user's directory that is hidden.

use meridian_locale::tr;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
};

use meridian_desktop::{
    DesktopEntry, KeyFile, StartupWindowMode,
    defaults::config_folders,
    entry::{current_desktops, set_launch_args, set_startup_window_mode},
};
use meridian_toolkit::{
    Align, Axis, Font, Insets, Keysym, Paint, Sender, Spring, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, card_list, column, combo_row,
    desktop_icon, dialog, entry, form_dialog, icon, label, list_row, overlay, paint, row, scroll,
    search_entry, section, sections, style::DIM, switch,
};

use crate::{
    rows::row_button,
    window::{Message as Shown, Page, Ui},
};

const GROUP: &str = "Desktop Entry";
const ADD_WIDTH: f32 = 420.0;
const ADD_HEIGHT: f32 = 480.0;
const EDIT_WIDTH: f32 = 460.0;
const APP: f32 = 44.0;
const MODES: [StartupWindowMode; 3] = [
    StartupWindowMode::Normal,
    StartupWindowMode::Minimized,
    StartupWindowMode::Hidden,
];

/// An entry the session starts here, as the first directory holding it
/// has it.
#[derive(Clone)]
pub struct Entry {
    name: OsString,
    info: DesktopEntry,
    system: bool,
}

#[derive(Clone)]
pub enum EditMessage {
    Open(OsString),
    Mode(StartupWindowMode),
    Args(String),
    Save,
}

#[derive(Clone)]
pub enum Message {
    Entries(u64, Rc<[Entry]>),
    Apps(Rc<[DesktopEntry]>),
    Hide(OsString, Option<PathBuf>, bool),
    Remove(OsString),
    Edit(EditMessage),
    Adding,
    Search(String),
    Add(DesktopEntry),
    Close,
}

struct EditForm {
    name: OsString,
    source: PathBuf,
    title: String,
    mode: StartupWindowMode,
    launch_args: String,
}

struct Autostart {
    sender: Sender<Shown>,
    generation: u64,
    entries: Vec<Entry>,
    adding: Option<(Vec<DesktopEntry>, String)>,
    editing: Option<EditForm>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let generation = 1;
    let reply = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok(listed) = meridian_loop::off_thread(entries).await {
            reply.send(Shown::Autostart(Message::Entries(
                generation,
                listed.into(),
            )));
        }
    });
    Box::new(Autostart {
        sender: sender.clone(),
        generation,
        entries: Vec::new(),
        adding: None,
        editing: None,
    })
}

fn user_directory() -> PathBuf {
    config_folders()
        .into_iter()
        .next()
        .unwrap_or_default()
        .join("autostart")
}

fn system_directories() -> Vec<PathBuf> {
    config_folders()
        .into_iter()
        .skip(1)
        .map(|directory| directory.join("autostart"))
        .collect()
}

fn listed(directory: &Path) -> Vec<OsString> {
    std::fs::read_dir(directory)
        .map(|listing| {
            listing
                .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
                .filter(|name| {
                    Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext == "desktop")
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Every entry the session would start here, or starts no more because
/// the user hid it; not those that show on no menu, the system's helpers.
fn entries() -> Vec<Entry> {
    let user = user_directory();
    let systems = system_directories();
    let mut names: Vec<OsString> = std::iter::once(&user)
        .chain(&systems)
        .flat_map(|directory| listed(directory))
        .collect();
    names.sort();
    names.dedup();
    let desktops = current_desktops();
    let mut entries: Vec<Entry> =
        names
            .into_iter()
            .filter_map(|name| {
                let system = systems
                    .iter()
                    .any(|directory| directory.join(&name).exists());
                let path = std::iter::once(&user)
                    .chain(&systems)
                    .map(|directory| directory.join(&name))
                    .find(|path| path.exists())?;
                let info = DesktopEntry::load(name.to_string_lossy(), &path)?;
                (info.startable() && !info.no_display() && info.shown_in(&desktops))
                    .then_some(Entry { name, info, system })
            })
            .collect();
    entries.sort_by_cached_key(|entry| entry.info.name().to_lowercase());
    entries
}

impl Autostart {
    fn update_entries(&mut self, write: impl FnOnce() + Send + 'static) {
        self.generation += 1;
        let generation = self.generation;
        let reply = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok(listed) = meridian_loop::off_thread(move || {
                write();
                entries()
            })
            .await
            {
                reply.send(Shown::Autostart(Message::Entries(
                    generation,
                    listed.into(),
                )));
            }
        });
    }

    fn start_editing(&mut self, name: &OsString) {
        let Some(entry) = self.entries.iter().find(|entry| entry.name == *name) else {
            return;
        };
        self.adding = None;
        self.editing = Some(EditForm {
            name: entry.name.clone(),
            source: entry.info.path().to_owned(),
            title: entry.info.name(),
            mode: entry.info.startup_window_mode(),
            launch_args: entry.info.launch_args().unwrap_or_default(),
        });
    }

    fn save_editing(&mut self) {
        if !self.editing.as_ref().is_some_and(can_save_edit) {
            return;
        }
        let Some(form) = self.editing.take() else {
            return;
        };
        self.update_entries(move || {
            save_entry_options(&form.name, &form.source, form.mode, &form.launch_args);
        });
    }

    fn update_edit(&mut self, message: &EditMessage) {
        match message {
            EditMessage::Open(name) => self.start_editing(name),
            EditMessage::Mode(mode) => {
                if let Some(form) = &mut self.editing {
                    form.mode = *mode;
                }
            }
            EditMessage::Args(args) => {
                if let Some(form) = &mut self.editing {
                    form.launch_args.clone_from(args);
                }
            }
            EditMessage::Save => self.save_editing(),
        }
    }

    fn start_adding(&mut self) {
        self.editing = None;
        self.adding = Some((Vec::new(), String::new()));
        let reply = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok(apps) = meridian_loop::off_thread(|| {
                let mut apps: Vec<DesktopEntry> = meridian_desktop::apps::all()
                    .into_iter()
                    .filter(DesktopEntry::shows)
                    .collect();
                apps.sort_by_cached_key(|app| app.name().to_lowercase());
                apps
            })
            .await
            {
                reply.send(Shown::Autostart(Message::Apps(apps.into())));
            }
        });
    }
}

impl Page for Autostart {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Autostart(message) => message,
            Shown::Escape => &Message::Close,
            _ => return,
        };
        match message {
            Message::Entries(generation, listed) if *generation == self.generation => {
                self.entries = listed.to_vec();
            }
            Message::Entries(..) => {}
            Message::Apps(apps) => {
                if let Some((listed, _)) = &mut self.adding {
                    *listed = apps.to_vec();
                }
            }
            Message::Hide(name, source, hidden) => {
                let (name, source, hidden) = (name.clone(), source.clone(), *hidden);
                self.update_entries(move || set_hidden(&name, source.as_deref(), hidden));
            }
            Message::Remove(name) => {
                let name = name.clone();
                self.update_entries(move || remove_user_entry(&name));
            }
            Message::Edit(edit) => self.update_edit(edit),
            Message::Adding => self.start_adding(),
            Message::Search(text) => {
                if let Some((_, search)) = &mut self.adding {
                    search.clone_from(text);
                }
            }
            Message::Add(app) => {
                let app = app.clone();
                self.adding = None;
                self.update_entries(move || start_at_login(&app));
            }
            Message::Close => {
                self.adding = None;
                self.editing = None;
            }
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let (added, system): (Vec<&Entry>, Vec<&Entry>) =
            self.entries.iter().partition(|entry| !entry.system);
        let add = overlay![
            row![
                icon("list-add-symbolic", 16.0).align(Align::Center, Align::Center),
                label(tr!("add")).align(Align::Center, Align::Center),
            ]
            .spacing(6.0)
            .margin(Insets {
                left: 10.0,
                right: 10.0,
                ..Insets::default()
            })
        ]
        .min_size(0.0, 34.0)
        .radius(8.0)
        .hover_background(Paint::Foreground(0.07))
        .pressed_background(Paint::Foreground(0.16))
        .tooltip(tr!("add-an-app"))
        .on_press(Shown::Autostart(Message::Adding))
        .align(Align::Center, Align::Center)
        .key("add");
        let description = if added.is_empty() {
            tr!("nothing-of-yours-starts-at-login")
        } else {
            tr!("apps-started-each-time-you-log")
        };
        let rows = |entries: Vec<&Entry>| {
            (!entries.is_empty()).then(|| card_list(entries.into_iter().map(autostart_row)))
        };
        let mut groups = vec![
            section(tr!("added-by-you"))
                .description(description)
                .suffix(add)
                .contents(rows(added))
                .key("added"),
        ];
        if !system.is_empty() {
            groups.push(
                section(tr!("from-installed-apps"))
                    .description(tr!("what-apps-and-the-system-start"))
                    .contents(rows(system))
                    .key("system"),
            );
        }
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        if let Some(form) = &self.editing {
            return Some(edit_dialog(ui, form));
        }
        let (apps, search) = self.adding.as_ref()?;
        Some(add_dialog(apps, search))
    }
}

fn can_save_edit(form: &EditForm) -> bool {
    let trimmed = form.launch_args.trim();
    trimmed.is_empty() || meridian_desktop::exec::split(trimmed).is_some()
}

fn add_dialog(apps: &[DesktopEntry], search: &str) -> View<Shown> {
    let searched = search.trim().to_lowercase();
    let found: Vec<&DesktopEntry> = apps
        .iter()
        .filter(|app| searched.is_empty() || app.name().to_lowercase().contains(&searched))
        .collect();
    let first = found.first().map(|&app| app.clone());
    let list = column(found.into_iter().map(|app| {
        overlay![
            row![
                app_icon(app).align(Align::Center, Align::Center),
                label(app.name())
                    .ellipsize()
                    .align(Align::Start, Align::Center)
                    .expand_width(),
            ]
            .spacing(12.0)
            .margin(Insets {
                left: 12.0,
                right: 12.0,
                ..Insets::default()
            })
        ]
        .min_size(0.0, APP)
        .radius(8.0)
        .hover_background(Paint::Foreground(0.05))
        .pressed_background(Paint::Foreground(0.1))
        .on_press(Shown::Autostart(Message::Add(app.clone())))
        .key(app.id().to_owned())
    }))
    .arrow_navigation();
    let content = column![
        search_entry(search, tr!("search-apps"), |text| {
            Shown::Autostart(Message::Search(text))
        })
        .autofocus()
        .key("search"),
        scroll(Axis::Down, list).expand().key("list"),
    ]
    .spacing(6.0)
    .margin(Insets::all(6.0))
    .min_size(0.0, ADD_HEIGHT)
    .on_key(move |keystroke| {
        let entered =
            keystroke.pressed && matches!(keystroke.keysym, Keysym::Return | Keysym::KP_Enter);
        entered
            .then(|| first.clone())
            .flatten()
            .map(|app| Shown::Autostart(Message::Add(app)))
    });
    dialog(tr!("add-an-app"), Shown::Autostart(Message::Close), content)
        .width(ADD_WIDTH)
        .into()
}

fn edit_dialog(ui: &Ui, form: &EditForm) -> View<Shown> {
    let selected = MODES
        .iter()
        .position(|&mode| mode == form.mode)
        .unwrap_or(0);
    let mode_row: View<Shown> = combo_row(
        tr!("startup-window"),
        &[
            tr!("startup-window-normal"),
            tr!("startup-window-minimized"),
            tr!("startup-window-hidden"),
        ],
        selected,
        |index| Shown::Autostart(Message::Edit(EditMessage::Mode(MODES[index]))),
    )
    .subtitle(tr!("how-this-app-opens-at-login"))
    .key("startup-window")
    .into();
    let mut rows = vec![mode_row];
    if form.mode == StartupWindowMode::Hidden {
        let warning = icon("dialog-warning-symbolic", 16.0).foreground(paint::WARNING_TEXT);
        rows.push(
            list_row(tr!("hidden-requires-tray-title"))
                .subtitle(tr!("hidden-requires-tray-note"))
                .prefix(warning)
                .key("hidden-caution")
                .into(),
        );
    }
    rows.push(launch_arguments_row(&form.launch_args));
    let content = sections([section("").rows(rows).key("options")])
        .scrolled()
        .max_content_size(ui.dialog_room());
    form_dialog(form.title.clone(), content)
        .width(EDIT_WIDTH)
        .cancel(tr!("cancel"), Shown::Autostart(Message::Close))
        .confirm(
            tr!("save"),
            can_save_edit(form).then_some(Shown::Autostart(Message::Edit(EditMessage::Save))),
        )
        .into()
}

fn launch_arguments_row(value: &str) -> View<Shown> {
    let title = tr!("launch-arguments");
    let field = entry(value)
        .on_input(|text| Shown::Autostart(Message::Edit(EditMessage::Args(text))))
        .on_submit(Shown::Autostart(Message::Edit(EditMessage::Save)))
        .accessible_name(title.clone())
        .align(Align::Fill, Align::Center)
        .expand_width()
        .key("entry");
    let pill = overlay![
        field
            .margin(Insets {
                left: 12.0,
                right: 12.0,
                ..Insets::default()
            })
            .key("field")
    ]
    .min_size(0.0, 34.0)
    .radius(8.0)
    .clip()
    .background(Paint::Foreground(0.1))
    .color_transition(Spring::QUICK)
    .focus_within()
    .expand_width()
    .key("pill");
    let heading = column![
        label(title).wrap_words().align(Align::Start, Align::Center),
        label(tr!("extra-arguments-passed-at-login"))
            .font(Font::SMALL)
            .wrap()
            .color(Paint::Foreground(DIM))
            .align(Align::Start, Align::Start),
    ]
    .align(Align::Fill, Align::Start)
    .expand_width();
    column![heading, pill]
        .spacing(8.0)
        .align(Align::Fill, Align::Start)
        .expand_width()
        .margin(Insets {
            top: 10.0,
            right: 14.0,
            bottom: 10.0,
            left: 14.0,
        })
        .key("launch-arguments")
        .into()
}

fn entry_subtitle(info: &DesktopEntry) -> String {
    let mut parts = Vec::new();
    match info.startup_window_mode() {
        StartupWindowMode::Normal => {}
        StartupWindowMode::Minimized => parts.push(tr!("starts-minimized")),
        StartupWindowMode::Hidden => parts.push(tr!("starts-hidden")),
    }
    if info.launch_args().is_some() {
        parts.push(tr!("custom-launch-arguments"));
    }
    if let Some(comment) = info.comment().filter(|comment| !comment.is_empty()) {
        parts.push(comment);
    }
    parts.join(" · ")
}

fn autostart_row(entry: &Entry) -> View<Shown> {
    let info = &entry.info;
    let mut suffixes = vec![row_button(
        "document-edit-symbolic",
        &tr!("edit"),
        Shown::Autostart(Message::Edit(EditMessage::Open(entry.name.clone()))),
    )];
    if !entry.system {
        suffixes.push(row_button(
            "user-trash-symbolic",
            &tr!("remove"),
            Shown::Autostart(Message::Remove(entry.name.clone())),
        ));
    }
    let shown = !info.hidden();
    let hide = Shown::Autostart(Message::Hide(
        entry.name.clone(),
        Some(info.path().to_owned()),
        shown,
    ));
    suffixes.push(switch(shown).align(Align::Center, Align::Center));
    list_row(info.name())
        .subtitle(entry_subtitle(info))
        .prefix(app_icon(info))
        .suffixes(suffixes)
        .on_press(hide)
        .key(entry.name.to_string_lossy().into_owned())
        .into()
}

fn app_icon(app: &DesktopEntry) -> View<Shown> {
    app.icon().map_or_else(
        || icon("application-x-executable", 32.0).into(),
        |named| desktop_icon(&named, 32.0),
    )
}

fn remove_user_entry(name: &OsString) {
    let path = user_directory().join(name);
    if let Err(error) = std::fs::remove_file(&path) {
        tracing::warn!("cannot remove {}: {error}", path.display());
    }
}

fn load_or_copy(path: &Path, source: Option<&Path>) -> Option<KeyFile> {
    let loaded = KeyFile::load(path).or_else(|error| match source {
        Some(source) => KeyFile::load(source),
        None => Err(error),
    });
    match loaded {
        Ok(keyfile) => Some(keyfile),
        Err(error) => {
            tracing::warn!("cannot read {}: {error}", path.display());
            None
        }
    }
}

fn set_hidden(name: &OsString, source: Option<&Path>, hidden: bool) {
    let path = user_directory().join(name);
    let Some(mut keyfile) = load_or_copy(&path, source) else {
        return;
    };
    keyfile.set_boolean(GROUP, "Hidden", hidden);
    save(&keyfile, &path);
}

fn save_entry_options(name: &OsString, source: &Path, mode: StartupWindowMode, launch_args: &str) {
    save_entry_options_in(&user_directory(), name, source, mode, launch_args);
}

fn save_entry_options_in(
    user_dir: &Path,
    name: &OsString,
    source: &Path,
    mode: StartupWindowMode,
    launch_args: &str,
) {
    let path = user_dir.join(name);
    let Some(mut keyfile) = load_or_copy(&path, Some(source)) else {
        return;
    };
    set_startup_window_mode(&mut keyfile, mode);
    set_launch_args(&mut keyfile, launch_args);
    save(&keyfile, &path);
}

fn start_at_login(app: &DesktopEntry) {
    let mut keyfile = match KeyFile::load(app.path()) {
        Ok(keyfile) => keyfile,
        Err(error) => {
            tracing::warn!("cannot read {}: {error}", app.path().display());
            return;
        }
    };
    keyfile.remove(GROUP, "Hidden");
    save(&keyfile, &user_directory().join(app.id()));
}

pub(crate) fn is_enabled(name: &str) -> bool {
    let user = user_directory();
    let systems = system_directories();
    let Some(path) = std::iter::once(&user)
        .chain(&systems)
        .map(|directory| directory.join(name))
        .find(|path| path.exists())
    else {
        return false;
    };
    DesktopEntry::load(name, &path).is_some_and(|info| info.startable() && !info.hidden())
}

pub(crate) fn set_entry_enabled(name: &str, enabled: bool, fallback: &str) {
    let user = user_directory();
    let systems = system_directories();
    let user_path = user.join(name);
    let source = std::iter::once(&user)
        .chain(&systems)
        .map(|directory| directory.join(name))
        .find(|path| path.exists());
    let os_name = OsString::from(name);
    if let Some(source) = source {
        set_hidden(&os_name, Some(&source), !enabled);
        return;
    }
    if !enabled {
        return;
    }
    let mut keyfile = meridian_desktop::apps::application_folders()
        .into_iter()
        .map(|folder| folder.join(name))
        .find(|path| path.exists())
        .and_then(|path| KeyFile::load(&path).ok())
        .unwrap_or_else(|| KeyFile::parse(fallback));
    keyfile.remove(GROUP, "Hidden");
    keyfile.remove(GROUP, "NoDisplay");
    save(&keyfile, &user_path);
}

fn save(keyfile: &KeyFile, path: &Path) {
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| keyfile.save(path));
    if let Err(error) = saved {
        tracing::warn!("cannot write {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;

    struct AutostartHarness {
        page: Autostart,
        ui: Ui,
    }

    impl App for AutostartHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui))).over(self.page.dialog(&self.ui))
        }
    }

    fn sample_entry(dir: &Path, name: &str, extra: &str) -> Entry {
        let path = dir.join(name);
        std::fs::write(
            &path,
            format!(
                "[Desktop Entry]\nType=Application\nName=Notes\nComment=Notes to self\nExec=notes %U\n{extra}"
            ),
        )
        .expect("entry written");
        let info = DesktopEntry::load(name, &path).expect("entry loaded");
        Entry {
            name: OsString::from(name),
            info,
            system: false,
        }
    }

    #[test]
    fn edit_dialog_shows_caution_only_for_hidden_and_validates_launch_args() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entry = sample_entry(dir.path(), "notes.desktop", "");
        let mut driver = AppDriver::new(|sender| AutostartHarness {
            page: Autostart {
                sender,
                generation: 1,
                entries: vec![entry],
                adding: None,
                editing: None,
            },
            ui: Ui::default(),
        });

        driver.send(Shown::Autostart(Message::Edit(EditMessage::Open(
            OsString::from("notes.desktop"),
        ))));
        assert!(driver.shows("Startup Window"));
        assert!(driver.shows("Launch Arguments"));
        assert!(driver.shows("Extra arguments passed when started at login"));
        assert!(!driver.shows("Requires a tray icon"));

        driver.type_into("Launch Arguments", "--tray");
        assert_eq!(
            driver.with(|h| h.page.editing.as_ref().expect("form").launch_args.clone()),
            "--tray"
        );

        driver.send(Shown::Autostart(Message::Edit(EditMessage::Mode(
            StartupWindowMode::Hidden,
        ))));
        assert!(driver.shows("Requires a tray icon"));
        assert!(driver.shows(
            "Intended for apps with a tray icon. If none appears at login, the window falls back to minimized."
        ));

        driver.send(Shown::Autostart(Message::Edit(EditMessage::Mode(
            StartupWindowMode::Minimized,
        ))));
        assert!(!driver.shows("Requires a tray icon"));

        driver.send(Shown::Autostart(Message::Edit(EditMessage::Args(
            "--unclosed \"quote".to_owned(),
        ))));
        assert!(driver.with(|h| !can_save_edit(h.page.editing.as_ref().expect("form"))));

        driver.send(Shown::Autostart(Message::Edit(EditMessage::Args(
            "--tray \"with space\"".to_owned(),
        ))));
        assert!(driver.with(|h| can_save_edit(h.page.editing.as_ref().expect("form"))));
    }

    #[test]
    fn save_entry_options_persists_mode_args_and_updates_subtitle() {
        let root = tempfile::tempdir().expect("tempdir");
        let system = root.path().join("system");
        let user = root.path().join("user");
        std::fs::create_dir_all(&system).expect("system dir");
        let source_entry = sample_entry(&system, "chat.desktop", "");
        let name = OsString::from("chat.desktop");

        save_entry_options_in(
            &user,
            &name,
            source_entry.info.path(),
            StartupWindowMode::Hidden,
            "--start-minimized",
        );
        let saved_path = user.join("chat.desktop");
        let saved = DesktopEntry::load("chat.desktop", &saved_path).expect("saved entry");
        assert_eq!(saved.startup_window_mode(), StartupWindowMode::Hidden);
        assert_eq!(saved.launch_args().as_deref(), Some("--start-minimized"));
        assert_eq!(saved.exec().as_deref(), Some("notes %U"));
        assert_eq!(
            entry_subtitle(&saved),
            "Starts hidden · Custom arguments · Notes to self"
        );

        save_entry_options_in(&user, &name, &saved_path, StartupWindowMode::Minimized, "");
        let updated = DesktopEntry::load("chat.desktop", &saved_path).expect("updated entry");
        assert_eq!(updated.startup_window_mode(), StartupWindowMode::Minimized);
        assert_eq!(updated.launch_args(), None);
        assert_eq!(entry_subtitle(&updated), "Starts minimized · Notes to self");

        save_entry_options_in(&user, &name, &saved_path, StartupWindowMode::Normal, "");
        let raw = std::fs::read_to_string(&saved_path).expect("raw desktop");
        assert!(!raw.contains("X-Meridian-Start-In-Background"));
        assert!(!raw.contains("X-Meridian-Launch-Args"));
    }
}
