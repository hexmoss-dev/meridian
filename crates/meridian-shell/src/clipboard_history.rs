//! The clipboard history: the text copied since the shell started, newest
//! first, kept in memory only and without what password managers copy. It
//! is shown in a card at the pointer, where Enter or a click puts an entry
//! back on the clipboard, Delete forgets it, and Escape or a click anywhere
//! else closes it. An entry that is a color has a dot of it. With the
//! history turned off nothing copied is read, and what was kept goes.
//!
//! The on-screen keyboard reads it over D-Bus, `Entries` newest first and
//! `Changed` as they change, for a page of its own; none while the session
//! is locked, as the keyboard shows over the lock screen too.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

use meridian_loop::{
    Task,
    bus::{self, Refusal, Return},
};
use meridian_toolkit::{
    Align, Axis, Context, Font, Insets, Keysym, Sender, View, WidgetInput, WidgetLayout,
    WidgetLook, column, label, overlay, row, scroll,
    style::Choices,
    surface::{Component, Running, Surface, WidgetMaterial},
    swatch,
};
use zbus::{fdo::DBusProxy, message::Message as Call, names::BusName};

use meridian_config::groups::Privacy;

use crate::{
    Shell, color, config,
    picker::{self, At},
    wayland::Change,
};

const ACTION: &str = "clipboard-history";
const KEPT: usize = 25;
const WIDTH: f32 = 480.0;
const LIST_HEIGHT: f32 = 420.0;
/// Of an entry, as much as its row shows, in as many lines at most.
const SHOWN_CHARS: usize = 300;
const SHOWN_LINES: usize = 2;
const TITLE_SIDES: f32 = 12.0;
const HEADER_GAP: f32 = 8.0;
const CLEAR_HEIGHT: f32 = 28.0;
const CLEAR_SIDES: f32 = 12.0;
const EMPTY_OPACITY: f32 = 0.7;
const EMPTY_ENDS: f32 = 24.0;
const DOT: f32 = 16.0;
const DOT_GAP: f32 = 12.0;
const PATH: &str = "/io/github/meridian_de/Shell/ClipboardHistory";
const READER: &str = "io.github.meridian_de.Keyboard";
const KEYBOARD_NAME: &str = "meridian-keyboard";
const LIBEXECDIR: &str = match option_env!("LIBEXECDIR") {
    Some(directory) => directory,
    None => "/usr/libexec",
};
/// Names the keyboard executable for integration tests; whoever can set the
/// shell's environment can already replace the shell.
const KEYBOARD_EXE_ENV: &str = "MERIDIAN_KEYBOARD_EXE";
const INTERFACE: &str = "io.github.meridian_de.ClipboardHistory";
const INTROSPECTION: &str = r#"<node>
  <interface name="io.github.meridian_de.ClipboardHistory">
    <method name="Entries"><arg type="as" direction="out"/></method>
    <method name="Clear"/>
    <signal name="Changed"/>
  </interface>
</node>"#;

pub struct ClipboardHistory {
    shell: Rc<Shell>,
    kept: Rc<Kept>,
    app: Running<Card>,
    heard_lock: RefCell<Option<meridian_control::Follower>>,
    reading: RefCell<Option<Task>>,
    following: RefCell<Option<config::Following>>,
}

struct Kept {
    entries: RefCell<VecDeque<String>>,
    locked: Cell<bool>,
    served: RefCell<Option<crate::actions::Actions>>,
    card: Sender<Message>,
}

impl Kept {
    fn changed(&self) {
        self.card.send(Message::Changed);
        if let Some(actions) = &*self.served.borrow() {
            actions.signal(PATH, INTERFACE, "Changed");
        }
    }

    fn keep(&self, text: String) {
        let mut entries = self.entries.borrow_mut();
        entries.retain(|kept| *kept != text);
        entries.push_front(text);
        entries.truncate(KEPT);
        drop(entries);
        self.changed();
    }

    fn forget(&self, index: usize) {
        if self.entries.borrow_mut().remove(index).is_some() {
            self.changed();
        }
    }

    fn clear(&self) {
        self.entries.borrow_mut().clear();
        self.changed();
    }
}

impl ClipboardHistory {
    pub fn new(shell: &Rc<Shell>, application: &crate::actions::Actions) -> Rc<Self> {
        let mut kept = None;
        let app = Running::new(&shell.display, |sender| {
            let shared = Rc::new(Kept {
                entries: RefCell::default(),
                locked: Cell::new(false),
                served: RefCell::default(),
                card: sender.clone(),
            });
            kept = Some(Rc::clone(&shared));
            Card {
                shell: Rc::clone(shell),
                kept: shared,
                sender,
                open: None,
                opened: 0,
            }
        });
        let history = Rc::new(Self {
            shell: Rc::clone(shell),
            kept: kept.expect("made with the card"),
            app,
            heard_lock: RefCell::default(),
            reading: RefCell::default(),
            following: RefCell::default(),
        });
        history.read_copies();
        let weak = Rc::downgrade(&history);
        application.add(ACTION, None, move |_| {
            if let Some(history) = weak.upgrade() {
                history.toggle();
            }
        });
        history.follow_setting(application);
        history.serve(application);
        history
    }

    fn on() -> bool {
        config::get::<Privacy>().clipboard_history
    }

    fn follow_setting(self: &Rc<Self>, actions: &crate::actions::Actions) {
        actions.set_enabled(ACTION, Self::on());
        let (weak, actions) = (Rc::downgrade(self), actions.clone());
        let following = config::follow::<Privacy>(move |privacy| {
            let Some(history) = weak.upgrade() else {
                return;
            };
            actions.set_enabled(ACTION, privacy.clipboard_history);
            if !privacy.clipboard_history {
                history.app.sender().send(Message::Close);
                history.kept.clear();
            }
        });
        self.following.replace(Some(following));
    }

    fn serve(self: &Rc<Self>, application: &crate::actions::Actions) {
        let weak = Rc::downgrade(&self.kept);
        let heard = meridian_control::follow(&["lock"], move |event| {
            if event["event"] == "lock"
                && let Some(kept) = weak.upgrade()
            {
                let locked = event["locked"] == true;
                if kept.locked.replace(locked) != locked {
                    kept.changed();
                }
            }
        });
        self.heard_lock.replace(heard);
        let weak = Rc::downgrade(&self.kept);
        let dbus_cache: Rc<RefCell<Option<DBusProxy<'static>>>> = Rc::default();
        application.serve(PATH, INTROSPECTION, move |actions, call| {
            let (weak, actions, dbus_cache) =
                (weak.clone(), actions.clone(), Rc::clone(&dbus_cache));
            meridian_loop::spawn(async move {
                let answered = if is_reader(&dbus_cache, actions.connection(), &call).await {
                    answer(&weak, &call)
                } else {
                    Err((
                        bus::error::ACCESS_DENIED,
                        "only the on-screen keyboard reads the clipboard history".to_owned(),
                    ))
                };
                actions.reply(&call, answered);
            });
        });
        self.kept.served.replace(Some(application.clone()));
    }

    fn read_copies(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.shell.wayland.connect_changed(move |change| {
            if change == Change::Copied
                && let Some(history) = weak.upgrade()
            {
                history.read_copied();
            }
        });
    }

    fn read_copied(self: &Rc<Self>) {
        if !Self::on() {
            return;
        }
        let Some(reading) = self.shell.wayland.take_copied() else {
            return;
        };
        let weak: Weak<Self> = Rc::downgrade(self);
        let read = Task::start(async move {
            let Some(text) = reading.await.filter(|text| !text.trim().is_empty()) else {
                return;
            };
            if let Some(history) = weak.upgrade()
                && Self::on()
            {
                history.kept.keep(text);
            }
        });
        // An app that never ends what it writes would otherwise hold a read
        // open for every copy; one copied over is given up.
        self.reading.replace(Some(read));
    }

    fn toggle(self: &Rc<Self>) {
        picker::toggle(
            &self.app,
            |card| card.open.is_some(),
            Message::Close,
            Message::Open,
        );
    }
}

#[derive(Clone)]
enum Message {
    Open(At),
    Changed,
    Focused(usize, bool),
    Copy(usize),
    Forget,
    Clear,
    Close,
}

struct Open {
    at: At,
    chosen: usize,
}

impl Open {
    fn set_focused(&mut self, index: usize, focused: bool) -> bool {
        if !focused || self.chosen == index {
            return false;
        }
        self.chosen = index;
        true
    }
}

struct Card {
    shell: Rc<Shell>,
    kept: Rc<Kept>,
    sender: Sender<Message>,
    open: Option<Open>,
    opened: u64,
}

impl Card {
    fn close(&mut self) {
        if self.open.take().is_some() {
            self.shell.overlays.closed(ACTION);
        }
    }

    fn header(has_entries: bool) -> View<Message> {
        let title = label(tr!("clipboard"))
            .font(Font::HEADING)
            .expand_width()
            .align(Align::Start, Align::Center)
            .margin(Insets {
                right: TITLE_SIDES,
                bottom: HEADER_GAP,
                left: TITLE_SIDES,
                ..Insets::default()
            });
        let clear = overlay![
            label(tr!("clear-all"))
                .font(Font::HEADING)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    right: CLEAR_SIDES,
                    left: CLEAR_SIDES,
                    ..Insets::default()
                })
        ]
        .min_size(0.0, CLEAR_HEIGHT)
        .radius(meridian_toolkit::style::control_radius(CLEAR_HEIGHT))
        .control(true)
        .enabled(has_entries)
        .on_press(Message::Clear)
        .margin(Insets {
            bottom: HEADER_GAP,
            ..Insets::default()
        });
        row![title, clear].into()
    }

    fn entry(index: usize, text: &str, chosen: bool) -> View<Message> {
        let shown: String = text.trim().chars().take(SHOWN_CHARS).collect();
        let mut content: Vec<View<_>> = vec![
            label(shown)
                .max_lines(SHOWN_LINES)
                .ellipsize()
                .expand_width()
                .align(Align::Start, Align::Center)
                .into(),
        ];
        if let Some(shade) = color::parse(text) {
            content.push(
                swatch(shade)
                    .min_size(DOT, DOT)
                    .radius(meridian_toolkit::style::control_radius(DOT))
                    .align(Align::Center, Align::Center)
                    .margin(Insets {
                        left: DOT_GAP,
                        ..Insets::default()
                    }),
            );
        }
        let entry = picker::row(row(content).into(), chosen)
            .on_press(Message::Copy(index))
            .on_focus(move |focused| Message::Focused(index, focused));
        if chosen { entry.autofocus() } else { entry }
    }
}

impl Component for Card {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update_changed(&mut self, message: Message) -> bool {
        match message {
            Message::Focused(index, focused) => self
                .open
                .as_mut()
                .is_some_and(|open| open.set_focused(index, focused)),
            Message::Changed => self.open.is_some(),
            Message::Close => {
                let was_open = self.open.is_some();
                self.close();
                was_open
            }
            Message::Forget | Message::Clear if self.open.is_none() => false,
            other => {
                self.update(other);
                true
            }
        }
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Open(at) => {
                let sender = self.sender.clone();
                self.shell
                    .overlays
                    .opening(ACTION, move || sender.send(Message::Close));
                self.open = Some(Open { at, chosen: 0 });
                self.opened += 1;
            }
            Message::Focused(index, true) => {
                if let Some(open) = &mut self.open {
                    open.chosen = index;
                }
            }
            // Drawn anew, as after any message.
            Message::Changed | Message::Focused(_, false) => {}
            Message::Copy(index) => {
                let text = self.kept.entries.borrow().get(index).cloned();
                if let Some(text) = text {
                    self.shell.wayland.copy(&text);
                }
                self.close();
            }
            Message::Forget => {
                if let Some(open) = &mut self.open {
                    self.kept.forget(open.chosen);
                    // The one after takes its place, or the one before when
                    // it was the last.
                    let left = self.kept.entries.borrow().len();
                    open.chosen = open.chosen.min(left.saturating_sub(1));
                }
            }
            Message::Clear => self.kept.clear(),
            Message::Close => self.close(),
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let entries = self.kept.entries.borrow();
        let list: View<Message> = if entries.is_empty() {
            label(tr!("nothing-copied-yet"))
                .opacity(EMPTY_OPACITY)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    top: EMPTY_ENDS,
                    bottom: EMPTY_ENDS,
                    ..Insets::default()
                })
                .into()
        } else {
            let rows = entries
                .iter()
                .enumerate()
                .map(|(index, text)| Card::entry(index, text, index == open.chosen));
            scroll(Axis::Down, column(rows).arrow_navigation())
                .max_content_size(LIST_HEIGHT)
                .into()
        };
        let content = column![Card::header(!entries.is_empty()), list].on_key(|keystroke| {
            (keystroke.pressed && matches!(keystroke.keysym, Keysym::Delete | Keysym::KP_Delete))
                .then_some(Message::Forget)
        });
        let card = picker::card(WIDTH, content.into());
        vec![picker::surface(
            "clipboard-history",
            self.opened,
            &open.at,
            card,
            Message::Close,
        )]
    }
}

/// Whether `caller` is the unsandboxed on-screen keyboard process owning its
/// well-known bus name.
async fn is_reader(
    proxy_cache: &Rc<RefCell<Option<DBusProxy<'static>>>>,
    connection: &zbus::Connection,
    call: &Call,
) -> bool {
    let header = call.header();
    let Some(caller) = header.sender() else {
        return false;
    };
    let cached = proxy_cache.borrow().clone();
    let names = if let Some(proxy) = cached {
        proxy
    } else {
        let Ok(proxy) = DBusProxy::new(connection).await else {
            return false;
        };
        proxy_cache.replace(Some(proxy.clone()));
        proxy
    };
    let reader = BusName::try_from(READER).expect("the keyboard's name");
    let owns_name = names
        .get_name_owner(reader)
        .await
        .is_ok_and(|owner| owner.as_str() == caller.as_str());
    if !owns_name {
        return false;
    }
    let Ok(pid) = names
        .get_connection_unix_process_id(caller.as_ref().into())
        .await
    else {
        return false;
    };
    meridian_loop::off_thread(move || is_keyboard_process(pid))
        .await
        .unwrap_or(false)
}

fn is_keyboard_process(pid: u32) -> bool {
    if meridian_desktop::access::sandboxed(pid) {
        return false;
    }
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let expected = expected_keyboard_exes(
        std::env::var_os(KEYBOARD_EXE_ENV).as_deref(),
        Path::new(LIBEXECDIR),
        std::env::current_exe().ok().as_deref(),
        rustix::process::geteuid().as_raw(),
    );
    exe_matches_keyboard(&exe, &expected)
}

const fn is_trusted_dir_metadata(is_dir: bool, uid: u32, mode: u32, euid: u32) -> bool {
    if !is_dir {
        return false;
    }
    if uid == 0 {
        (mode & 0o022) == 0
    } else {
        uid == euid && (mode & 0o002) == 0
    }
}

fn is_trusted_dir(dir: &Path, euid: u32) -> bool {
    std::fs::metadata(dir)
        .is_ok_and(|meta| is_trusted_dir_metadata(meta.is_dir(), meta.uid(), meta.mode(), euid))
}

fn expected_keyboard_exes(
    env_override: Option<&std::ffi::OsStr>,
    libexec_dir: &Path,
    current_exe: Option<&Path>,
    euid: u32,
) -> Vec<PathBuf> {
    if let Some(override_path) = env_override.filter(|value| !value.is_empty()) {
        return std::fs::canonicalize(override_path).into_iter().collect();
    }
    let mut expected = Vec::new();
    if let Ok(path) = std::fs::canonicalize(libexec_dir.join(KEYBOARD_NAME)) {
        expected.push(path);
    }
    if let Some(dir) = current_exe.and_then(Path::parent)
        && is_trusted_dir(dir, euid)
        && let Ok(path) = std::fs::canonicalize(dir.join(KEYBOARD_NAME))
    {
        expected.push(path);
    }
    expected
}

fn exe_matches_keyboard(exe: &Path, expected: &[PathBuf]) -> bool {
    expected.iter().any(|candidate| exe == candidate)
}

fn answer(kept: &Weak<Kept>, call: &Call) -> Result<Return, Refusal> {
    let Some(kept) = kept.upgrade() else {
        return Err((bus::error::FAILED, "the shell is going".to_owned()));
    };
    let header = call.header();
    let method = header
        .member()
        .map(zbus::names::MemberName::as_str)
        .unwrap_or_default();
    match method {
        "Entries" => {
            let entries: Vec<String> = if kept.locked.get() {
                Vec::new()
            } else {
                kept.entries.borrow().iter().cloned().collect()
            };
            Ok(Return::with(entries))
        }
        "Clear" => {
            if !kept.locked.get() {
                kept.clear();
            }
            Ok(Return::empty())
        }
        _ => Err((bus::error::UNKNOWN_METHOD, method.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_dir_rejects_world_writable_and_other_users() {
        assert!(is_trusted_dir_metadata(true, 0, 0o755, 1000));
        assert!(!is_trusted_dir_metadata(true, 0, 0o775, 1000));
        assert!(is_trusted_dir_metadata(true, 1000, 0o775, 1000));
        assert!(!is_trusted_dir_metadata(true, 1000, 0o777, 1000));
        assert!(!is_trusted_dir_metadata(true, 1001, 0o755, 1000));
        assert!(!is_trusted_dir_metadata(false, 1000, 0o755, 1000));
    }

    #[test]
    fn expected_keyboard_exes_matches_libexec_and_trusted_sibling_only() {
        let dir = tempfile::tempdir().unwrap();
        let libexec = dir.path().join("libexec");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&libexec).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let installed = libexec.join(KEYBOARD_NAME);
        let sibling = bin.join(KEYBOARD_NAME);
        let shell = bin.join("meridian-shell");
        let imposter = bin.join("other-app");
        for file in [&installed, &sibling, &shell, &imposter] {
            std::fs::write(file, "").unwrap();
        }
        let euid = rustix::process::geteuid().as_raw();
        let expected = expected_keyboard_exes(None, &libexec, Some(&shell), euid);
        assert!(exe_matches_keyboard(
            &std::fs::canonicalize(&installed).unwrap(),
            &expected
        ));
        assert!(exe_matches_keyboard(
            &std::fs::canonicalize(&sibling).unwrap(),
            &expected
        ));
        assert!(!exe_matches_keyboard(
            &std::fs::canonicalize(&imposter).unwrap(),
            &expected
        ));
    }

    #[test]
    fn focus_changes_only_report_dirty_when_selection_moves() {
        let mut open = Open {
            at: At::default(),
            chosen: 0,
        };
        assert!(!open.set_focused(0, false));
        assert!(!open.set_focused(2, false));
        assert!(!open.set_focused(0, true));
        assert_eq!(open.chosen, 0);

        assert!(open.set_focused(2, true));
        assert_eq!(open.chosen, 2);
        assert!(!open.set_focused(2, true));
    }

    #[test]
    fn clear_all_button_is_disabled_when_empty_and_keyboard_activatable_when_non_empty() {
        use meridian_toolkit::{
            surface::{WindowOptions, window},
            testing::Driver,
        };

        struct HeaderHarness {
            has_entries: bool,
            cleared: usize,
        }

        impl Component for HeaderHarness {
            type Message = Message;

            fn update(&mut self, message: Message) {
                if matches!(message, Message::Clear) {
                    self.cleared += 1;
                    self.has_entries = false;
                }
            }

            fn view(&self, _: &Context) -> Vec<Surface<Message>> {
                vec![window(
                    "clipboard",
                    WindowOptions::default(),
                    Card::header(self.has_entries),
                )]
            }
        }

        let mut empty_driver = Driver::with_size(320.0, 80.0, |_| HeaderHarness {
            has_entries: false,
            cleared: 0,
        });
        empty_driver.shortcut("Tab");
        assert_eq!(empty_driver.focused(), None);
        empty_driver.shortcut("Return");
        assert_eq!(empty_driver.with(|harness| harness.cleared), 0);

        let mut filled_driver = Driver::with_size(320.0, 80.0, |_| HeaderHarness {
            has_entries: true,
            cleared: 0,
        });
        filled_driver.shortcut("Tab");
        assert_eq!(filled_driver.focused().as_deref(), Some("Clear All"));
        filled_driver.shortcut("Return");
        assert_eq!(filled_driver.with(|harness| harness.cleared), 1);
        filled_driver.shortcut("Tab");
        assert_eq!(filled_driver.focused(), None);
    }
}
