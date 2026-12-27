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
fn unloaded_autostart_does_not_show_empty_copy() {
    let mut app = AppDriver::new(|sender| AutostartHarness {
        page: Autostart {
            sender,
            apps: AppCatalog::new(),
            generation: 1,
            loaded: false,
            refresh_on_show: false,
            entries: Vec::new(),
            adding: None,
            editing: None,
        },
        ui: Ui::default(),
    });
    assert!(!app.shows("Nothing of yours starts at login"));

    app.send(Shown::Autostart(Message::Entries(1, Rc::from([]))));
    assert!(app.shows("Nothing of yours starts at login"));
}

#[test]
fn edit_dialog_shows_caution_only_for_hidden_and_validates_launch_args() {
    let dir = tempfile::tempdir().expect("tempdir");
    let entry = sample_entry(dir.path(), "notes.desktop", "");
    let mut driver = AppDriver::new(|sender| AutostartHarness {
        page: Autostart {
            sender,
            apps: AppCatalog::new(),
            generation: 1,
            loaded: true,
            refresh_on_show: false,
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
    )
    .expect("saved hidden options");
    let saved_path = user.join("chat.desktop");
    let saved = DesktopEntry::load("chat.desktop", &saved_path).expect("saved entry");
    assert_eq!(saved.startup_window_mode(), StartupWindowMode::Hidden);
    assert_eq!(saved.launch_args().as_deref(), Some("--start-minimized"));
    assert_eq!(saved.exec().as_deref(), Some("notes %U"));
    assert_eq!(
        entry_subtitle(&saved),
        "Starts hidden · Custom arguments · Notes to self"
    );

    save_entry_options_in(&user, &name, &saved_path, StartupWindowMode::Minimized, "")
        .expect("saved minimized options");
    let updated = DesktopEntry::load("chat.desktop", &saved_path).expect("updated entry");
    assert_eq!(updated.startup_window_mode(), StartupWindowMode::Minimized);
    assert_eq!(updated.launch_args(), None);
    assert_eq!(entry_subtitle(&updated), "Starts minimized · Notes to self");

    save_entry_options_in(&user, &name, &saved_path, StartupWindowMode::Normal, "")
        .expect("saved normal options");
    let raw = std::fs::read_to_string(&saved_path).expect("raw desktop");
    assert!(!raw.contains("X-Meridian-Start-In-Background"));
    assert!(!raw.contains("X-Meridian-Launch-Args"));
}

#[test]
fn first_show_after_preload_refreshes_autostart_without_clearing_entries() {
    struct PageHarness {
        page: Box<dyn Page>,
        ui: Ui,
        refreshed_generation: Option<u64>,
    }

    impl App for PageHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if let Shown::Show(ref name) = message {
                self.page.showing(name == "autostart");
                return;
            }
            if let Shown::Autostart(Message::Entries(generation, _)) = message {
                self.refreshed_generation = Some(generation);
                return;
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let entry = sample_entry(dir.path(), "notes.desktop", "");
    let mut preload = Preload::for_test();
    preload.apply_test(&crate::window::PreloadMessage::Autostart(Rc::from([entry])));

    let mut app = AppDriver::new(|sender| PageHarness {
        page: page(&sender, &preload),
        ui: Ui::default(),
        refreshed_generation: None,
    });
    assert!(app.shows("Notes"));

    app.send(Shown::Show("autostart".to_owned()));
    assert!(app.shows("Notes"));
    app.run_until("silent autostart refresh delivered", |driver| {
        driver.with(|h| h.refreshed_generation == Some(2))
    });
    assert!(app.shows("Notes"));
}

#[test]
fn autostart_write_failure_emits_toast_and_reloads_entries() {
    use std::cell::{Cell, RefCell};

    struct ToastHarness {
        page: Autostart,
        ui: Ui,
        toasts: Rc<RefCell<Vec<String>>>,
        entries_seen: Rc<Cell<bool>>,
    }

    impl App for ToastHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            match &message {
                Shown::Toast(text) => self.toasts.borrow_mut().push(text.clone()),
                Shown::Autostart(Message::Entries(..)) => self.entries_seen.set(true),
                _ => {}
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let entries_seen = Rc::new(Cell::new(false));
    let t = Rc::clone(&toasts);
    let e = Rc::clone(&entries_seen);
    let mut app = AppDriver::new(move |sender| {
        let mut page = Autostart {
            sender,
            apps: AppCatalog::new(),
            generation: 0,
            loaded: true,
            refresh_on_show: false,
            entries: Vec::new(),
            adding: None,
            editing: None,
        };
        page.update_entries(|| Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied")));
        ToastHarness {
            page,
            ui: Ui::default(),
            toasts: t,
            entries_seen: e,
        }
    });
    app.run_until("entries reloaded after failed write", |_| {
        entries_seen.get()
    });
    assert_eq!(
        toasts.borrow().as_slice(),
        &[tr!("could-not-save-changes", error = "denied")]
    );
}
