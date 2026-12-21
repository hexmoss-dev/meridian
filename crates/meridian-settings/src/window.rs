//! A sidebar of pages beside the one that is open; on a narrow window the
//! sidebar floats over the page when it is shown.

use meridian_locale::{tr, tr_noop};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_modem::Modem;
use meridian_pages::{Availability, Needs, Probe};
use meridian_toolkit::{
    Align, Answer, App, Axis, Body, Context, Display, Insets, Keystroke, Keysym, Modifiers, Placed,
    Role, Scroll, Secret, Sender, Timer, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, alert, column, empty, empty_state, label, overlay, paint, password_entry, scroll,
    search_entry, sidebar, sidebar_item, sidebar_title, surface::Output, toast,
};

use crate::{
    about, appearance, applet_sources, applets, autostart, behaviour, bluetooth, config,
    connection_details, control_center, date_time, default_apps, displays, dock, edge_style, fonts,
    keyboard, mobile_network, mouse, multitasking, network, notifications, panel, power, privacy,
    screen_time, search, shortcuts, sound, streaming, themes, users, wifi, window_rules,
};

/// A page of settings, made the first time it is shown.
pub trait Page {
    /// Hears every message the window does not take itself, and takes
    /// those that are its own.
    fn update(&mut self, _ui: &Ui, _message: &Message) {}

    /// Like [`Page::update`], returning whether what this page shows may
    /// have changed.
    fn update_changed(&mut self, ui: &Ui, message: &Message) -> bool {
        self.update(ui, message);
        true
    }

    fn view(&self, ui: &Ui) -> View<Message>;

    /// What it shows over the window, with the window shaded under it.
    fn dialog(&self, _ui: &Ui) -> Option<View<Message>> {
        None
    }

    /// What is lifted off it and dragged about, where it is on the window.
    fn lifted(&self) -> Option<View<Message>> {
        None
    }

    /// Hears that it is shown, or no longer is.
    fn showing(&mut self, _shown: bool) {}

    /// True while grabbing every keystroke (including Escape and compositor
    /// shortcuts) during shortcut capture.
    fn keeps_keys(&self) -> bool {
        false
    }

    /// What it keeps under the toolbar over what scrolls.
    fn pinned(&self, _corner_scale: f32) -> Option<View<Message>> {
        None
    }

    /// What it makes of where the page's scrolled view is laid out.
    fn on_placed(&self) -> Option<fn(Placed) -> Message> {
        None
    }
}

/// A question over the window and every dialog, asked by a page: its
/// heading and body, lines listed under them as written, a field to type
/// in with its placeholder, and the answers.
pub struct Asked {
    pub heading: String,
    pub body: String,
    pub listing: Option<String>,
    /// A button under what it lists, telling its message and leaving the
    /// question open.
    pub aside: Option<(String, Message)>,
    pub field: Option<String>,
    /// Its field holds a password, shown as dots and wiped as it goes.
    pub secret: bool,
    pub answers: Vec<Reply>,
}

/// An answer to a question, telling what `told` makes of the text typed;
/// one `needing_text` is pressed only once there is some.
pub struct Reply {
    pub label: String,
    pub look: Answer,
    pub told: Rc<dyn Fn(&str) -> Message>,
    pub needing_text: bool,
}

impl Reply {
    pub fn new(label: impl Into<String>, look: Answer, told: Message) -> Self {
        Self {
            label: label.into(),
            look,
            told: Rc::new(move |_| told.clone()),
            needing_text: false,
        }
    }

    /// One pressed only once some text is typed, which it tells.
    pub fn with_text(
        label: impl Into<String>,
        look: Answer,
        told: impl Fn(&str) -> Message + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            look,
            told: Rc::new(told),
            needing_text: true,
        }
    }

    /// One that only closes the question.
    pub fn close(label: impl Into<String>) -> Self {
        Self::new(label, Answer::Plain, Message::Refresh)
    }
}

impl Asked {
    pub fn new(heading: impl Into<String>, body: impl Into<String>, answers: Vec<Reply>) -> Self {
        Self {
            heading: heading.into(),
            body: body.into(),
            listing: None,
            aside: None,
            field: None,
            secret: false,
            answers,
        }
    }

    /// Tells that what `heading` names failed, and why.
    pub fn failure(heading: impl Into<String>, error: impl Into<String>) -> Self {
        Self::new(heading, error, vec![Reply::close(tr!("close"))])
    }
}

const ASKED_FIELD: &str = "asked";

const DIALOG_HEADER: f32 = 47.0;
const DIALOG_CLEAR: f32 = 20.0;
const DIALOG_CLEAR_FROM: f32 = 680.0;
const DIALOG_CLEAR_GROWTH: f32 = 25.0 / 220.0;

const TOAST_FOR: Duration = Duration::from_secs(5);

type Make = fn(&Sender<Message>) -> Box<dyn Page>;
type MakeNetwork = fn(&Sender<Message>, Rc<network::Nm>) -> Box<dyn Page>;

#[derive(Clone, Copy)]
enum Maker {
    Page(Make),
    Network(MakeNetwork),
}

struct Entry {
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: Option<Maker>,
}

const fn entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: Option<Make>,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: match make {
            Some(make) => Some(Maker::Page(make)),
            None => None,
        },
    }
}

const fn network_entry(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    make: MakeNetwork,
) -> Entry {
    Entry {
        name,
        title,
        icon,
        make: Some(Maker::Network(make)),
    }
}

const SECTIONS: [(&str, &[Entry]); 5] = [
    (
        tr_noop!("devices"),
        &[
            entry(
                "displays",
                tr_noop!("displays"),
                "video-display-symbolic",
                Some(displays::page),
            ),
            network_entry(
                "wifi",
                tr_noop!("wi-fi"),
                "network-wireless-symbolic",
                wifi::page,
            ),
            network_entry(
                mobile_network::NAME,
                tr_noop!("mobile-network"),
                "network-cellular-signal-excellent-symbolic",
                mobile_network::page,
            ),
            network_entry(
                "network",
                tr_noop!("network"),
                "network-wired-symbolic",
                network::page,
            ),
            entry(
                "bluetooth",
                tr_noop!("bluetooth"),
                "bluetooth-symbolic",
                Some(bluetooth::page),
            ),
            entry(
                "sound",
                tr_noop!("sound"),
                "audio-speakers-symbolic",
                Some(sound::page),
            ),
            entry(
                "power",
                tr_noop!("power"),
                "power-profile-balanced-symbolic",
                Some(power::page),
            ),
            entry(
                "keyboard",
                tr_noop!("keyboard"),
                "input-keyboard-symbolic",
                Some(keyboard::page),
            ),
            entry(
                "shortcuts",
                tr_noop!("keyboard-shortcuts"),
                "preferences-desktop-keyboard-shortcuts-symbolic",
                Some(shortcuts::page),
            ),
            entry(
                "mouse",
                tr_noop!("mouse-touchpad"),
                "input-mouse-symbolic",
                Some(mouse::page),
            ),
        ],
    ),
    (
        tr_noop!("look"),
        &[
            entry(
                "appearance",
                tr_noop!("appearance"),
                "preferences-desktop-appearance-symbolic",
                Some(appearance::page),
            ),
            entry(
                "themes",
                tr_noop!("themes"),
                "applications-graphics-symbolic",
                Some(themes::page),
            ),
            entry(
                "fonts",
                tr_noop!("fonts"),
                "preferences-desktop-font-symbolic",
                Some(fonts::page),
            ),
        ],
    ),
    (
        tr_noop!("desktop"),
        &[
            entry(
                "panel",
                tr_noop!("panel"),
                "go-top-symbolic",
                Some(panel::page),
            ),
            entry(
                "control-center",
                tr_noop!("control-center"),
                "view-grid-symbolic",
                Some(control_center::page),
            ),
            entry(
                "dock",
                tr_noop!("dock"),
                "user-bookmarks-symbolic",
                Some(dock::page),
            ),
            entry(
                "notifications",
                tr_noop!("notifications"),
                "preferences-system-notifications-symbolic",
                Some(notifications::page),
            ),
            entry(
                "behaviour",
                tr_noop!("behaviour"),
                "preferences-system-symbolic",
                Some(behaviour::page),
            ),
            entry(
                "multitasking",
                tr_noop!("multitasking"),
                "preferences-desktop-multitasking-symbolic",
                Some(multitasking::page),
            ),
            entry(
                "window-rules",
                tr_noop!("window-rules"),
                "focus-windows-symbolic",
                Some(window_rules::page),
            ),
        ],
    ),
    (
        tr_noop!("apps"),
        &[
            entry(
                "search",
                tr_noop!("search"),
                "system-search-symbolic",
                Some(search::page),
            ),
            entry(
                "default-apps",
                tr_noop!("default-apps"),
                "application-x-addon-symbolic",
                Some(default_apps::page),
            ),
            entry(
                "autostart",
                tr_noop!("autostart"),
                "system-run-symbolic",
                Some(autostart::page),
            ),
        ],
    ),
    (
        tr_noop!("system"),
        &[
            entry(
                "streaming",
                tr_noop!("streaming"),
                "network-transmit-symbolic",
                Some(streaming::page),
            ),
            entry(
                "date-time",
                tr_noop!("date-time"),
                "preferences-system-time-symbolic",
                Some(date_time::page),
            ),
            entry(
                "screen-time",
                tr_noop!("screen-time"),
                "screen-time-symbolic",
                Some(screen_time::page),
            ),
            entry(
                "privacy",
                tr_noop!("privacy-security"),
                "preferences-system-privacy-symbolic",
                Some(privacy::page),
            ),
            entry(
                "users",
                tr_noop!("users"),
                "system-users-symbolic",
                Some(users::page),
            ),
            entry(
                "about",
                tr_noop!("about"),
                "help-about-symbolic",
                Some(about::page),
            ),
        ],
    ),
];

/// Names pages went by before they were merged into others.
const FORMER_NAMES: [(&str, &str); 1] = [("passwords", "privacy")];

const SIDEBAR_SIDES: f32 = 6.0;
const SEARCH_SIDES: f32 = 9.0;
const SEARCH_SYMBOL_OPACITY: f32 = 0.55;
const SEARCH_FIELD: &str = "search-field";
const FOUND_INDENT: f32 = 42.0;

fn follow_modems(sender: &Sender<Message>) {
    let sender = sender.clone();
    // Followed for as long as Settings runs.
    meridian_loop::spawn(async move {
        let modems = match meridian_loop::bus::system().await {
            Ok(connection) => meridian_modem::follow(&connection).await,
            Err(error) => Err(error),
        };
        let mut modems = match modems {
            Ok(modems) => modems,
            Err(error) => {
                tracing::warn!("the modems are not followed: {error}");
                return;
            }
        };
        while let Some(modems) = modems.next().await {
            sender.send(Message::Modems(modems.into()));
        }
    });
}

fn probe_availability(sender: &Sender<Message>, local: Probe) {
    let initial = Availability::from_probe(&local);
    if !initial.needs_bus_probe() {
        return;
    }
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let bus = meridian_loop::bus::system().await.ok();
        let detected = Availability::detect_with(local, bus.as_ref()).await;
        if detected != initial {
            sender.send(Message::Availability(detected));
        }
    });
}

fn in_order() -> impl Iterator<Item = &'static Entry> {
    SECTIONS.iter().flat_map(|(_, pages)| pages.iter())
}

/// What is shown for a moment over the pages, which only one at a time
/// is: a combo row's menu, by the row's id.
#[derive(Default)]
pub struct Ui {
    open: Option<String>,
    drafts: HashMap<String, String>,
    editing: Option<String>,
    sliding: Option<(&'static str, f64)>,
    expanded: HashSet<String>,
    outputs: Rc<[Output]>,
    modems: Rc<[Modem]>,
    height: Cell<f32>,
    display: Option<Display>,
    motor: bool,
}

impl Ui {
    pub fn is_open(&self, id: &str) -> bool {
        self.open.as_deref() == Some(id)
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    /// How tall a dialog's content grows at most, filling the window
    /// but for room around it.
    pub fn dialog_room(&self) -> f32 {
        let height = self.height.get();
        let clear = DIALOG_CLEAR + (height - DIALOG_CLEAR_FROM).max(0.0) * DIALOG_CLEAR_GROWTH;
        (height - DIALOG_HEADER - 2.0 * clear).max(DIALOG_HEADER)
    }

    /// The connection images are handed to the compositor on.
    pub fn display(&self) -> Option<&Display> {
        self.display.as_ref()
    }

    /// The displays there are.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Whether the device has a vibration motor.
    pub fn motor(&self) -> bool {
        self.motor
    }

    /// The mobile modems `ModemManager` tells of.
    pub fn modems(&self) -> &[Modem] {
        &self.modems
    }

    pub fn draft(&self, id: &str) -> Option<&str> {
        self.drafts.get(id).map(String::as_str)
    }

    /// Where the slider over the number `key` is held, while it is.
    pub fn sliding(&self, key: &str) -> Option<f64> {
        (self.sliding).and_then(|(held, value)| (held == key).then_some(value))
    }

    #[cfg(test)]
    pub(crate) fn set_sliding(&mut self, key: &'static str, value: Option<f64>) {
        self.sliding = value.map(|value| (key, value));
    }
}

/// Something done, told for a moment along the bottom of the window.
pub struct Toast {
    pub text: String,
    /// The label of its button, and what pressing it tells.
    pub action: Option<(String, Message)>,
    /// Told once it goes without its button pressed.
    pub gone: Option<Message>,
}

#[derive(Clone)]
pub enum Message {
    /// The page of this name, as other apps open it.
    Show(String),
    /// The page of this name, picked directly in the sidebar.
    Pick(String),
    /// What is typed in the sidebar's search field.
    Search(String),
    /// The sidebar search field given the keyboard, by Ctrl+F.
    StartSearch,
    /// Text typed with nothing taking it, which the search field takes.
    TypedSearch(String),
    /// The search field took the keyboard's focus, or lost it.
    SearchFocused(bool),
    /// The floating sidebar toggled or dismissed in narrow mode.
    ToggleNarrowSidebar,
    /// The page of this name at the row of this key, as the search found it.
    Found(&'static str, &'static str),
    /// The window was asked to close.
    Close,
    /// Something a page shows changed.
    Refresh,
    /// A slider over a settings file's number held at a value, or let go.
    Sliding(&'static str, Option<f64>),
    /// A live visual slider moved while held or let go; commits on pace and on release.
    LiveSlide {
        key: &'static str,
        share: f64,
        value: f64,
        held: bool,
        commit: Rc<dyn Fn(f64)>,
    },
    /// Flush deferred live visual slider commits once their pace window elapses.
    FlushLiveSliders,
    Open(String),
    Dismiss,
    Draft(String, String),
    /// A text row took the keyboard's focus, or lost it.
    Editing(String, bool),
    /// What is typed in a question's field that holds a password.
    AskedSecret(Secret),
    /// Escape, pressed with nothing else taking it: a dialog closes.
    Escape,
    /// A key struck while the page shown keeps every key.
    Struck(Keystroke),
    /// The compositor took back the shortcuts the page shown kept, with
    /// these modifiers held.
    ShortcutsTakenBack(Modifiers),
    /// Something done told for a moment, the same with a button, its
    /// going, and its button pressed, by its count.
    Toast(String),
    ToastWith(Rc<Toast>),
    ToastGone(u64),
    ToastAction(u64),
    /// What was typed in a field is read, or dropped.
    Undraft(String),
    /// An expander row opened or closed.
    Expand(String, bool),
    /// Each of these, in turn.
    Both(Rc<[Message]>),
    Ask(Rc<Asked>),
    /// Opens a chooser of files or of a folder, which tells what it chose.
    Choose(Rc<dyn Fn()>),
    Outputs(Rc<[Output]>),
    Motor(bool),
    Modems(Rc<[Modem]>),
    Availability(Availability),
    Applets(applets::Owner, applets::Message),
    Sources(applet_sources::Message),
    Panel(edge_style::Message),
    Dock(edge_style::Message),
    Notifications(notifications::Message),
    ControlCenter(control_center::Message),
    Multitasking(crate::multitasking::Message),
    WindowRules(window_rules::Message),
    Themes(themes::Message),
    Appearance(appearance::Message),
    Keyboard(keyboard::Message),
    Shortcuts(shortcuts::Message),
    Sound(sound::Message),
    Network(network::Message),
    Wifi(wifi::Message),
    MobileNetwork(mobile_network::Message),
    Displays(displays::Message),
    Bluetooth(bluetooth::Message),
    /// To the details of a saved connection shown.
    Details(connection_details::Message),
    /// The question's answer of this place.
    Answer(usize),
    Power(power::Message),
    Behaviour(behaviour::Message),
    Fonts(fonts::Message),
    DefaultApps(default_apps::Message),
    DateTime(date_time::Message),
    ScreenTime(screen_time::Message),
    Privacy(privacy::Message),
    Users(users::Message),
    Autostart(autostart::Message),
    Streaming(streaming::Message),
    About(about::Message),
}

impl Message {
    fn page_name(&self) -> Option<&'static str> {
        match self {
            Self::Displays(_) => Some("displays"),
            Self::Wifi(_) => Some("wifi"),
            Self::MobileNetwork(_) => Some(mobile_network::NAME),
            Self::Network(_) => Some("network"),
            Self::Bluetooth(_) => Some("bluetooth"),
            Self::Sound(_) => Some("sound"),
            Self::Power(_) => Some("power"),
            Self::Keyboard(_) => Some("keyboard"),
            Self::Shortcuts(_) => Some("shortcuts"),
            Self::Appearance(_) => Some("appearance"),
            Self::Themes(_) => Some("themes"),
            Self::Fonts(_) => Some("fonts"),
            Self::Panel(_) => Some("panel"),
            Self::ControlCenter(_) => Some("control-center"),
            Self::Dock(_) => Some("dock"),
            Self::Behaviour(_) => Some("behaviour"),
            Self::Multitasking(_) => Some("multitasking"),
            Self::WindowRules(_) => Some("window-rules"),
            Self::DefaultApps(_) => Some("default-apps"),
            Self::DateTime(_) => Some("date-time"),
            Self::ScreenTime(_) => Some("screen-time"),
            Self::Privacy(_) => Some("privacy"),
            Self::Users(_) => Some("users"),
            Self::Autostart(_) => Some("autostart"),
            Self::Streaming(_) => Some("streaming"),
            Self::About(_) => Some("about"),
            _ => None,
        }
    }
}

pub struct Settings {
    sender: Sender<Message>,
    pages: Vec<Option<Box<dyn Page>>>,
    nm: Option<Rc<network::Nm>>,
    shown: usize,
    ui: Ui,
    asked: Option<Rc<Asked>>,
    asked_secret: Secret,
    toast: Option<(u64, Rc<Toast>)>,
    toasts: u64,
    live_sliders: config::LiveSliders,
    live_flush: Option<Timer>,
    search: String,
    search_focused: bool,
    narrow: Cell<bool>,
    narrow_sidebar_open: Cell<bool>,
    availability: Availability,
}

impl Settings {
    /// Takes away toast `count` if it shows, telling what its button does
    /// when it was `pressed`, and otherwise what it tells once gone.
    fn end_toast(&mut self, count: u64, pressed: bool) {
        let Some((_, ended)) = self.toast.take_if(|(shown, _)| *shown == count) else {
            return;
        };
        let told = if pressed {
            ended.action.as_ref().map(|(_, told)| told)
        } else {
            ended.gone.as_ref()
        };
        if let Some(told) = told {
            self.update(told.clone());
        }
    }

    fn without_watchers(
        sender: Sender<Message>,
        display: Option<Display>,
        availability: Availability,
    ) -> Self {
        Self {
            pages: in_order().map(|_| None).collect(),
            nm: None,
            sender,
            shown: 0,
            ui: Ui {
                display,
                ..Ui::default()
            },
            asked: None,
            asked_secret: Secret::default(),
            toast: None,
            toasts: 0,
            live_sliders: crate::config::LiveSliders::default(),
            live_flush: None,
            search: String::new(),
            search_focused: false,
            narrow: Cell::new(false),
            narrow_sidebar_open: Cell::new(false),
            availability,
        }
    }

    fn with_local_probe(sender: Sender<Message>, display: Option<Display>, local: Probe) -> Self {
        let initial = Availability::from_probe(&local);
        let mut settings = Self::without_watchers(sender, display, initial);
        settings.show(0);
        follow_modems(&settings.sender);
        probe_availability(&settings.sender, local);
        crate::config::follow(&settings.sender);
        settings
    }

    /// The settings, the pictures they show handed to the compositor on
    /// `display`, where there is one.
    pub fn new(sender: Sender<Message>, display: Option<Display>) -> Self {
        Self::with_local_probe(sender, display, Probe::local())
    }

    fn component_available(&self, name: &str) -> bool {
        match meridian_pages::page(name).map_or(Needs::Nothing, meridian_pages::Page::needs) {
            Needs::Streaming => self.availability.streaming,
            Needs::Bluetooth => self.availability.bluetooth,
            Needs::Wifi => self.availability.wifi,
            Needs::Nothing | Needs::Modem => true,
        }
    }

    fn shown_available(&self) -> bool {
        self.active_page_name()
            .is_none_or(|name| self.component_available(name))
    }

    fn apply_availability(&mut self, availability: Availability) {
        let was_available = self.shown_available();
        self.availability = availability;
        if self.shown_available() && !was_available {
            self.show(self.shown);
        } else if !self.shown_available()
            && was_available
            && let Some(page) = self.pages[self.shown].as_mut()
        {
            page.showing(false);
        }
    }

    fn lists(&self, entry: &Entry, place: usize) -> bool {
        let wanted = self
            .availability
            .lists_name(entry.name, !self.ui.modems.is_empty());
        wanted || place == self.shown
    }

    fn shared_nm(&mut self) -> Rc<network::Nm> {
        Rc::clone(
            self.nm
                .get_or_insert_with(|| network::Nm::follow(&self.sender)),
        )
    }

    fn show(&mut self, at: usize) {
        if let Some(page) = self.pages[self.shown].as_mut()
            && self.shown != at
        {
            page.showing(false);
        }
        self.shown = at;
        self.ui.open = None;
        if self.pages[at].is_none()
            && let Some(entry) = in_order().nth(at)
            && let Some(make) = entry.make
            && self.component_available(entry.name)
        {
            let page = match make {
                Maker::Page(make) => make(&self.sender),
                Maker::Network(make) => {
                    let nm = self.shared_nm();
                    make(&self.sender, nm)
                }
            };
            self.pages[at] = Some(page);
        }
        if self.shown_available()
            && let Some(page) = self.pages[at].as_mut()
        {
            page.showing(true);
        }
    }

    fn sidebar(&self) -> View<Message> {
        if self.search.trim().is_empty() {
            self.pages_list().key("pages").into()
        } else {
            self.found_list().key("found").into()
        }
    }

    fn sidebar_search(&self) -> View<Message> {
        search_entry(&self.search, tr!("search-settings"), Message::Search)
            .on_focus(Message::SearchFocused)
            .key(SEARCH_FIELD)
            .into()
    }

    fn start_search(&mut self) {
        if self.narrow.get() {
            self.narrow_sidebar_open.set(true);
        }
        self.sender.focus_typing(SEARCH_FIELD);
    }

    fn escape(&mut self) {
        if self.asked.is_some() {
            self.asked = None;
            self.asked_secret = Secret::default();
            return;
        }
        if self.search_focused {
            self.search.clear();
            return;
        }
        let page_dialog = self
            .shown_available()
            .then(|| self.pages[self.shown].as_ref())
            .flatten()
            .is_some_and(|page| page.dialog(&self.ui).is_some());
        if !page_dialog && !self.search.is_empty() {
            self.search.clear();
            return;
        }
        let _ = self.forward_to_pages(&Message::Escape);
    }

    fn pages_list(&self) -> Scroll<Message> {
        let mut at = 0;
        let sections = SECTIONS.iter().map(|(title, entries)| {
            let items = entries
                .iter()
                .filter_map(|entry| {
                    let place = at;
                    at += 1;
                    self.lists(entry, place).then(|| {
                        sidebar_item(
                            entry.icon,
                            tr!(entry.title),
                            place == self.shown,
                            Message::Pick(entry.name.to_owned()),
                        )
                        .key(("sidebar", entry.name))
                    })
                })
                .collect();
            (sidebar_title(tr!(*title)).key(*title), items)
        });
        sidebar(sections.collect::<Vec<_>>())
    }

    fn found_list(&self) -> Scroll<Message> {
        let text = self.search.trim().to_lowercase();
        let has_modem = !self.ui.modems.is_empty();
        let mut items = Vec::new();
        for entry in in_order() {
            if !self.availability.lists_name(entry.name, has_modem) {
                continue;
            }
            let indexed = meridian_pages::page(entry.name);
            let found = indexed.map_or_else(
                || tr!(entry.title).to_lowercase().contains(&text),
                |page| page.matches(&text),
            );
            if !found {
                continue;
            }
            items.push(
                sidebar_item(
                    entry.icon,
                    tr!(entry.title),
                    false,
                    Message::Pick(entry.name.to_owned()),
                )
                .key(entry.name),
            );
            let rows = indexed.into_iter().flat_map(|page| page.rows_found(&text));
            items.extend(rows.map(|row| found_row(entry.name, row)));
        }
        if items.is_empty() {
            items.push(
                label(tr!("no-results"))
                    .opacity(SEARCH_SYMBOL_OPACITY)
                    .align(Align::Center, Align::Start)
                    .margin(Insets {
                        top: SIDEBAR_SIDES * 2.0,
                        ..Insets::default()
                    })
                    .key("none")
                    .into(),
            );
        }
        sidebar([(empty(), items)])
    }

    fn page(&self, corner_scale: f32) -> meridian_toolkit::Page<Message> {
        let entry = in_order().nth(self.shown).expect("a page shown");
        let title = tr!(entry.title);
        if !self.component_available(entry.name)
            && let Some((heading, description)) = meridian_pages::page(entry.name)
                .map(meridian_pages::Page::needs)
                .and_then(unavailable_copy)
        {
            return meridian_toolkit::Page::new(
                empty_state(entry.icon, heading)
                    .description(description)
                    .key(("unavailable", entry.name)),
            )
            .title(title);
        }
        let shown = self.pages[self.shown].as_ref();
        let content = shown.map_or_else(empty, |page| page.view(&self.ui));
        let page = meridian_toolkit::Page::scrolled(content.key(entry.name))
            .title(title)
            .when_some(
                shown.and_then(|page| page.pinned(corner_scale)),
                meridian_toolkit::Page::sticky_overlay,
            );
        match shown.and_then(|page| page.on_placed()) {
            Some(placed) => page.on_placed(placed),
            None => page,
        }
    }
}

impl Settings {
    fn question(&self, asked: &Asked) -> View<Message> {
        let text = self.ui.draft(ASKED_FIELD).unwrap_or_default();
        let mut extra: Vec<View<_>> = Vec::new();
        if let Some(listing) = &asked.listing {
            extra.push(
                scroll(
                    Axis::Down,
                    label(listing.clone())
                        .font(meridian_toolkit::Font::MONOSPACE.size(9.0))
                        .wrap()
                        .align(Align::Start, Align::Start),
                )
                .max_content_size(LISTING_HEIGHT)
                .key("listing")
                .into(),
            );
        }
        if let Some((text, told)) = &asked.aside {
            extra.push(
                applets::flat_button(None, Some(text.clone()), text, told.clone())
                    .align(Align::Center, Align::Start)
                    .key("aside"),
            );
        }
        if let Some(placeholder) = &asked.field {
            let submitted = asked.answers.len().checked_sub(1).map(Message::Answer);
            let field = if asked.secret {
                password_entry(&self.asked_secret).on_password_input(Message::AskedSecret)
            } else {
                meridian_toolkit::entry(text)
                    .on_input(|text| Message::Draft(ASKED_FIELD.to_owned(), text))
            };
            let field = field
                .placeholder(placeholder.clone())
                .focus_on_show()
                .align(Align::Fill, Align::Center)
                .margin(Insets {
                    left: 9.0,
                    right: 9.0,
                    ..Insets::default()
                });
            let field = match submitted {
                Some(submitted) => field.on_submit(submitted),
                None => field,
            };
            let metrics = meridian_toolkit::density_metrics();
            extra.push(
                overlay![field]
                    .min_size(0.0, metrics.regular_button)
                    .radius(metrics.regular_button_radius)
                    .background(meridian_toolkit::Paint::Foreground(0.1))
                    .focus_within()
                    .key("field")
                    .into(),
            );
        }
        let has_text = asked_has_text(
            asked,
            self.ui.drafts.get(ASKED_FIELD).map(String::as_str),
            self.asked_secret.as_str(),
        );
        let answers = asked
            .answers
            .iter()
            .enumerate()
            .map(|(at, reply)| (reply.label.clone(), reply.look, Message::Answer(at)));
        let mut alert = alert(asked.heading.clone())
            .body(asked.body.clone())
            .answers(answers);
        for (at, reply) in asked.answers.iter().enumerate() {
            if !asked_answer_enabled(reply, has_text) {
                alert = alert.answer_enabled(at, false);
            }
        }
        if extra.is_empty() {
            alert.into()
        } else {
            alert.content(column(extra).spacing(12.0)).into()
        }
    }
}

/// How tall what a question lists is at most before it scrolls.
const LISTING_HEIGHT: f32 = 240.0;

fn asked_has_text(asked: &Asked, draft: Option<&str>, secret: &str) -> bool {
    if asked.secret {
        !secret.trim().is_empty()
    } else {
        draft.is_some_and(|text| !text.trim().is_empty())
    }
}

fn asked_answer_enabled(reply: &Reply, has_text: bool) -> bool {
    !reply.needing_text || has_text
}

fn typed(keystroke: &Keystroke) -> Option<String> {
    let held = keystroke.modifiers;
    let plain = !held.control && !held.alt && !held.logo;
    (keystroke.pressed && plain && !keystroke.text.chars().any(char::is_control))
        .then(|| keystroke.text.clone())
        .filter(|text| !text.is_empty())
}

fn unavailable_copy(needs: Needs) -> Option<(String, String)> {
    match needs {
        Needs::Streaming => Some((
            tr!("streaming-not-installed"),
            tr!("install-streaming-to-use"),
        )),
        Needs::Bluetooth => Some((
            tr!("bluetooth-unavailable"),
            tr!("bluetooth-service-or-adapter-missing"),
        )),
        Needs::Wifi => Some((
            tr!("wifi-unavailable"),
            tr!("wifi-service-or-adapter-missing"),
        )),
        Needs::Nothing | Needs::Modem => None,
    }
}

fn found_row(page: &'static str, found: &meridian_pages::Row) -> View<Message> {
    let title = tr!(found.title);
    let metrics = meridian_toolkit::density_metrics();
    overlay![
        label(title.clone())
            .ellipsize()
            .align(Align::Start, Align::Center)
            .margin(Insets {
                top: 0.0,
                right: SEARCH_SIDES,
                bottom: 0.0,
                left: FOUND_INDENT,
            })
    ]
    .min_size(0.0, metrics.regular_button)
    .radius(metrics.regular_button_radius)
    .hover_background(paint::LIST_ROW_HOVER)
    .pressed_background(paint::LIST_ROW_PRESSED)
    .on_press(Message::Found(page, found.key))
    .role(Role::Tab)
    .accessible_name(title)
    .key((page, found.key))
    .into()
}

impl Settings {
    fn show_named(&mut self, name: &str, reveal_sidebar: bool) {
        let name = FORMER_NAMES
            .iter()
            .find_map(|&(former, now)| (former == name).then_some(now))
            .unwrap_or(name);
        if let Some(at) = in_order().position(|entry| entry.name == name) {
            self.show(at);
            if reveal_sidebar
                && self.search.trim().is_empty()
                && let Some(entry) = in_order().nth(at)
            {
                self.sender.reveal(("sidebar", entry.name));
            }
        } else {
            tracing::warn!("no page {name}");
        }
    }

    fn push_toast(&mut self, toast: Rc<Toast>) {
        if let Some((replaced, _)) = self.toast {
            self.end_toast(replaced, false);
        }
        self.toasts += 1;
        self.toast = Some((self.toasts, toast));
    }

    fn answer_question(&mut self, at: usize) {
        let Some(asked) = self.asked.take() else {
            return;
        };
        let typed = self.ui.drafts.remove(ASKED_FIELD).unwrap_or_default();
        let secret = std::mem::take(&mut self.asked_secret);
        // A password is taken as typed, spaces and all.
        let text = if asked.secret {
            secret.as_str()
        } else {
            typed.trim()
        };
        if let Some(reply) = asked.answers.get(at)
            && !(reply.needing_text && text.trim().is_empty())
        {
            self.update((reply.told)(text));
        } else {
            self.asked_secret = secret;
            self.asked = Some(asked);
        }
    }

    fn set_sliding(&mut self, key: &'static str, value: Option<f64>) -> bool {
        let next = value.map(|value| (key, value));
        let same = match (self.ui.sliding, next) {
            (Some((held, prev)), Some((now, cur))) => {
                held == now && prev.to_bits() == cur.to_bits()
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        self.ui.sliding = next;
        true
    }

    fn live_slide(
        &mut self,
        key: &'static str,
        share: f64,
        value: f64,
        held: bool,
        commit: Rc<dyn Fn(f64)>,
    ) -> bool {
        let changed = self.set_sliding(key, held.then_some(value));
        if let Some(after) =
            self.live_sliders
                .submit(key, share, value, held, commit, Instant::now())
            && self.live_flush.is_none()
        {
            self.live_flush = Some(self.sender.after(after, Message::FlushLiveSliders));
        }
        changed || !held
    }

    fn flush_live_sliders(&mut self) {
        self.live_flush = None;
        if let Some(after) = self.live_sliders.flush_due(Instant::now()) {
            self.live_flush = Some(self.sender.after(after, Message::FlushLiveSliders));
        }
    }

    fn active_page_name(&self) -> Option<&'static str> {
        in_order().nth(self.shown).map(|entry| entry.name)
    }

    fn forward_to_pages(&mut self, message: &Message) -> bool {
        let targets_shown = message
            .page_name()
            .is_none_or(|name| self.active_page_name() == Some(name));
        let mut shown_changed = false;
        for (index, slot) in self.pages.iter_mut().enumerate() {
            let Some(page) = slot.as_mut() else {
                continue;
            };
            let changed = page.update_changed(&self.ui, message);
            if index == self.shown {
                shown_changed = changed;
            }
        }
        targets_shown && shown_changed
    }
}

impl App for Settings {
    type Message = Message;

    fn update_changed(&mut self, message: Message) -> bool {
        match message {
            Message::Appearance(appearance::Message::DropHover) => false,
            Message::DateTime(date_time::Message::Tick) => in_order()
                .nth(self.shown)
                .is_some_and(|entry| entry.name == "date-time"),
            Message::SearchFocused(focused) => {
                self.search_focused = focused;
                false
            }
            Message::Editing(id, true) => {
                if self.ui.editing.as_ref() == Some(&id) {
                    return false;
                }
                self.ui.editing = Some(id);
                true
            }
            Message::Editing(id, false) => {
                if self.ui.editing.as_ref() != Some(&id) {
                    return false;
                }
                self.ui.editing = None;
                true
            }
            Message::Dismiss => self.ui.open.take().is_some(),
            Message::Undraft(id) => self.ui.drafts.remove(&id).is_some(),
            Message::ToastGone(count) => {
                let active = self
                    .toast
                    .as_ref()
                    .is_some_and(|(shown, _)| *shown == count);
                if active {
                    self.end_toast(count, false);
                }
                active
            }
            Message::Availability(availability) => {
                if self.availability == availability {
                    return false;
                }
                self.update(Message::Availability(availability));
                true
            }
            Message::Sliding(key, value) => self.set_sliding(key, value),
            Message::LiveSlide {
                key,
                share,
                value,
                held,
                commit,
            } => self.live_slide(key, share, value, held, commit),
            Message::FlushLiveSliders => {
                self.flush_live_sliders();
                false
            }
            Message::Both(messages) => {
                let mut changed = false;
                for message in messages.iter() {
                    changed |= self.update_changed(message.clone());
                }
                changed
            }
            message if message.page_name().is_some() => self.forward_to_pages(&message),
            other => {
                self.update(other);
                true
            }
        }
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Show(name) => self.show_named(&name, true),
            Message::Pick(name) => self.show_named(&name, false),
            Message::Search(text) => self.search = text,
            Message::StartSearch => self.start_search(),
            Message::TypedSearch(text) => {
                self.search.push_str(&text);
                self.start_search();
            }
            Message::SearchFocused(focused) => self.search_focused = focused,
            Message::ToggleNarrowSidebar => {
                let open = !self.narrow_sidebar_open.get();
                self.narrow_sidebar_open.set(open);
                if !open {
                    self.search.clear();
                }
            }
            Message::Escape => self.escape(),
            Message::Found(name, key) => {
                self.show_named(name, true);
                self.sender.reveal(key);
            }
            Message::Close => {
                if let Some(page) = self.pages[self.shown].as_mut() {
                    page.showing(false);
                }
                self.sender.close();
            }
            Message::Sliding(key, value) => {
                let _ = self.set_sliding(key, value);
            }
            Message::LiveSlide {
                key,
                share,
                value,
                held,
                commit,
            } => {
                let _ = self.live_slide(key, share, value, held, commit);
            }
            Message::FlushLiveSliders => self.flush_live_sliders(),
            Message::Expand(id, open) => {
                if open {
                    self.ui.expanded.insert(id);
                } else {
                    self.ui.expanded.remove(&id);
                }
            }
            Message::Both(messages) => {
                for message in messages.iter() {
                    self.update(message.clone());
                }
            }
            Message::Draft(id, text) => {
                self.ui.drafts.insert(id, text);
            }
            Message::Editing(id, true) => self.ui.editing = Some(id),
            Message::Editing(id, false) => {
                if self.ui.editing == Some(id) {
                    self.ui.editing = None;
                }
            }
            Message::Toast(text) => self.push_toast(Rc::new(Toast {
                text,
                action: None,
                gone: None,
            })),
            Message::ToastWith(toast) => self.push_toast(toast),
            Message::ToastGone(count) => self.end_toast(count, false),
            Message::ToastAction(count) => self.end_toast(count, true),
            Message::Undraft(id) => {
                self.ui.drafts.remove(&id);
            }
            Message::Choose(choose) => choose(),
            Message::Outputs(outputs) => self.ui.outputs = outputs,
            Message::Motor(motor) => self.ui.motor = motor,
            Message::Modems(modems) => {
                self.ui.modems = Rc::clone(&modems);
                let _ = self.forward_to_pages(&Message::Modems(modems));
            }
            Message::Availability(availability) => self.apply_availability(availability),
            Message::Ask(asked) => {
                self.ui.drafts.remove(ASKED_FIELD);
                self.asked_secret = Secret::default();
                self.asked = Some(asked);
            }
            Message::AskedSecret(text) => self.asked_secret = text,
            Message::Answer(at) => self.answer_question(at),
            Message::Open(id) => self.ui.open = Some(id),
            Message::Dismiss => self.ui.open = None,
            message => {
                let _ = self.forward_to_pages(&message);
            }
        }
    }

    fn body(&self, cx: &Context) -> Body<Message> {
        if let Some((_, height)) = cx.size() {
            self.ui.height.set(height);
        }
        let shown = self
            .shown_available()
            .then(|| self.pages[self.shown].as_ref())
            .flatten();
        let mut over = Vec::new();
        over.extend(shown.and_then(|page| page.lifted()));
        if let Some(dialog) = shown.and_then(|page| page.dialog(&self.ui)) {
            over.push(dialog.key("dialog"));
        }
        if let Some(asked) = &self.asked {
            over.push(self.question(asked).key("asked"));
        }
        if let Some((count, shown)) = &self.toast {
            let toast = toast(shown.text.clone(), Message::ToastGone(*count)).timeout(TOAST_FOR);
            let toast = match &shown.action {
                Some((label, _)) => toast.action(label.clone(), Message::ToastAction(*count)),
                None => toast,
            };
            over.push(toast.key(("toast", *count)).into());
        }
        let keeps_keys = shown.is_some_and(|page| page.keeps_keys());
        let narrow = cx.narrow();
        self.narrow.set(narrow);
        if !narrow {
            self.narrow_sidebar_open.set(false);
        }
        let body = Body::sidebar(self.sidebar(), self.page(cx.style().corner_scale))
            .sidebar_search(self.sidebar_search());
        let body = if narrow {
            body.sidebar_open(self.narrow_sidebar_open.get(), Message::ToggleNarrowSidebar)
        } else {
            body
        }
        .over(over)
        .on_key(move |keystroke| {
            if keeps_keys {
                Some(Message::Struck(keystroke.clone()))
            } else if keystroke.pressed && keystroke.keysym == Keysym::Escape {
                Some(Message::Escape)
            } else {
                typed(keystroke).map(Message::TypedSearch)
            }
        })
        .shortcut("<Control>f", Message::StartSearch)
        .on_close(Message::Close);
        if keeps_keys {
            body.keeps_shortcuts(Message::ShortcutsTakenBack)
        } else {
            body
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::in_order;

    fn sources(folder: &Path, text: &mut String) {
        for entry in fs::read_dir(folder).expect("the sources can be listed") {
            let path = entry.expect("a source").path();
            if path.is_dir() {
                sources(&path, text);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                text.push_str(&fs::read_to_string(&path).expect("a source can be read"));
            }
        }
    }

    #[test]
    fn the_search_knows_every_page_and_the_rows_on_it_are_there() {
        let mut text = String::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut text,
        );
        for entry in in_order() {
            let page = meridian_pages::page(entry.name)
                .unwrap_or_else(|| panic!("{} is not searched", entry.name));
            assert_eq!(page.title, entry.title, "{}", entry.name);
            for row in page.rows {
                for word in [row.title, row.key] {
                    assert!(
                        text.contains(&format!("\"{word}\"")),
                        "{} has no {word}",
                        entry.name
                    );
                }
            }
        }
    }

    fn test_settings(
        sender: super::Sender<super::Message>,
        availability: super::Availability,
    ) -> super::Settings {
        let mut settings = super::Settings::without_watchers(sender, None, availability);
        settings.show(0);
        settings
    }

    #[test]
    fn network_pages_share_one_network_manager_watcher() {
        let mut app = meridian_toolkit::testing::AppDriver::new(|sender| {
            test_settings(sender, super::Availability::all())
        });
        app.send(super::Message::Show("wifi".to_owned()));
        let first = app.with(|settings| {
            settings
                .nm
                .as_ref()
                .map(std::rc::Rc::clone)
                .expect("wifi page initializes shared Nm")
        });
        app.send(super::Message::Show("network".to_owned()));
        app.send(super::Message::Show(super::mobile_network::NAME.to_owned()));
        let after = app.with(|settings| {
            settings
                .nm
                .as_ref()
                .map(std::rc::Rc::clone)
                .expect("shared Nm remains initialized")
        });
        assert!(std::rc::Rc::ptr_eq(&first, &after));
        drop(after);
        assert_eq!(
            std::rc::Rc::strong_count(&first),
            5,
            "Settings + 3 network pages + test handle share one Nm"
        );
    }

    #[test]
    fn needing_text_answer_is_disabled_when_empty_or_whitespace() {
        let cancel = super::Reply::close("Cancel");
        let submit = super::Reply::with_text("Save", meridian_toolkit::Answer::Suggested, |_| {
            super::Message::Refresh
        });
        let plain = super::Asked::new("Name", "", vec![]);
        let mut secret = super::Asked::new("Password", "", vec![]);
        secret.secret = true;

        assert!(!super::asked_has_text(&plain, None, ""));
        assert!(!super::asked_has_text(&plain, Some("   "), ""));
        assert!(super::asked_has_text(&plain, Some("ada"), ""));

        assert!(!super::asked_has_text(&secret, Some("ignored"), ""));
        assert!(!super::asked_has_text(&secret, Some("ignored"), "  "));
        assert!(super::asked_has_text(&secret, None, "s3cr3t"));

        assert!(super::asked_answer_enabled(&cancel, false));
        assert!(!super::asked_answer_enabled(&submit, false));
        assert!(super::asked_answer_enabled(&submit, true));
    }

    #[test]
    fn sidebar_pick_does_not_scroll_while_external_show_reveals_sidebar() {
        use std::{cell::Cell, rc::Rc};

        use meridian_toolkit::{App, Body, Context, Page, View, Widget, empty};

        struct SidebarHarness {
            settings: super::Settings,
            scrolled: Rc<Cell<f32>>,
        }

        impl App for SidebarHarness {
            type Message = super::Message;

            fn update(&mut self, message: Self::Message) {
                self.settings.update(message);
            }

            fn body(&self, _cx: &Context) -> Body<Self::Message> {
                let scrolled = Rc::clone(&self.scrolled);
                let list: View<super::Message> = self
                    .settings
                    .pages_list()
                    .on_scrolled(move |offset| {
                        scrolled.set(offset);
                        super::Message::Refresh
                    })
                    .key("pages")
                    .into();
                Body::sidebar(list, Page::new(empty()))
            }
        }

        let scrolled = Rc::new(Cell::new(0.0));
        let scrolled_in_harness = Rc::clone(&scrolled);
        let mut app = meridian_toolkit::testing::AppDriver::with_size(800.0, 240.0, |sender| {
            SidebarHarness {
                settings: super::Settings {
                    pages: in_order().map(|_| None).collect(),
                    nm: None,
                    sender,
                    shown: 0,
                    ui: super::Ui::default(),
                    asked: None,
                    asked_secret: super::Secret::default(),
                    toast: None,
                    toasts: 0,
                    live_sliders: crate::config::LiveSliders::default(),
                    live_flush: None,
                    search: String::new(),
                    search_focused: false,
                    narrow: Cell::new(false),
                    narrow_sidebar_open: Cell::new(false),
                    availability: super::Availability::all(),
                },
                scrolled: scrolled_in_harness,
            }
        });

        let about_at = in_order()
            .position(|entry| entry.name == "about")
            .expect("about page exists");

        // Direct sidebar click switches pages without scrolling the sidebar.
        app.resize(800.0, 0.0);
        app.press_key(("sidebar", "about"));
        app.resize(800.0, 240.0);
        assert_eq!(app.with(|harness| harness.settings.shown), about_at);
        assert!(
            scrolled.get().abs() < f32::EPSILON,
            "direct sidebar click scrolled sidebar to {}",
            scrolled.get()
        );

        // External Show switches pages and reveals the active sidebar row.
        app.resize(800.0, 0.0);
        app.send(super::Message::Show("about".to_owned()));
        app.resize(800.0, 240.0);
        assert_eq!(app.with(|harness| harness.settings.shown), about_at);
        assert!(
            scrolled.get() > 0.0,
            "external Message::Show did not scroll sidebar to about (offset {})",
            scrolled.get()
        );
    }

    #[test]
    fn unchanged_sound_levels_and_inactive_page_updates_skip_redraws() {
        use meridian_toolkit::App;

        let driver = meridian_toolkit::testing::AppDriver::new(|sender| super::Settings {
            pages: in_order().map(|_| None).collect(),
            nm: None,
            sender,
            shown: 0,
            ui: super::Ui::default(),
            asked: None,
            asked_secret: super::Secret::default(),
            toast: None,
            toasts: 0,
            live_sliders: crate::config::LiveSliders::default(),
            live_flush: None,
            search: String::new(),
            search_focused: false,
            narrow: std::cell::Cell::new(false),
            narrow_sidebar_open: std::cell::Cell::new(false),
            availability: super::Availability::all(),
        });
        let mut settings = super::Settings {
            pages: in_order().map(|_| None).collect(),
            nm: None,
            sender: driver.sender(),
            shown: 0,
            ui: super::Ui::default(),
            asked: None,
            asked_secret: super::Secret::default(),
            toast: None,
            toasts: 0,
            live_sliders: crate::config::LiveSliders::default(),
            live_flush: None,
            search: String::new(),
            search_focused: false,
            narrow: std::cell::Cell::new(false),
            narrow_sidebar_open: std::cell::Cell::new(false),
            availability: super::Availability::all(),
        };

        assert!(settings.update_changed(super::Message::Pick("sound".to_owned())));
        assert!(
            !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.0, 0.0
            )))
        );
        assert!(
            settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.4, 0.0
            )))
        );
        assert!(
            !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.4, 0.0
            )))
        );
        assert!(
            settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.0, 0.0
            )))
        );
        assert!(
            !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.0, 0.0
            )))
        );

        // Background updates for inactive pages do not schedule a redraw.
        assert!(
            !settings.update_changed(super::Message::Power(super::power::Message::OnBattery(
                true
            )))
        );
        assert!(
            !settings.update_changed(super::Message::Power(super::power::Message::Battery(None)))
        );
        assert!(!settings.update_changed(super::Message::Bluetooth(
            super::bluetooth::Message::CloseDetails
        )));

        assert!(settings.update_changed(super::Message::Pick("about".to_owned())));
        assert!(
            !settings.update_changed(super::Message::Sound(super::sound::Message::Levels(
                0.75, 0.25
            )))
        );
        assert!(
            !settings.update_changed(super::Message::Power(super::power::Message::Battery(None)))
        );
    }

    #[test]
    fn sidebar_search_is_always_visible_filters_clears_and_reveals_results() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::all())
        });
        assert!(!app.with(|settings| settings.search_focused));
        assert!(app.shows("About"));

        // Search field is mounted on initial open without pressing Ctrl+F.
        app.type_into_key(super::SEARCH_FIELD, "density");
        assert_eq!(app.with(|settings| settings.search.clone()), "density");
        assert!(app.shows("Appearance"));
        assert!(!app.shows("About"));

        // Picking a matched row switches to its page.
        app.press_key(("appearance", "density"));
        let appearance_at = in_order()
            .position(|entry| entry.name == "appearance")
            .expect("appearance entry");
        assert_eq!(app.with(|settings| settings.shown), appearance_at);

        // Clicking the inline clear button resets search and restores all pages.
        app.press_key("clear");
        assert!(app.with(|settings| settings.search.is_empty()));
        assert!(app.shows("About"));
    }

    #[test]
    fn keyboard_search_focuses_appends_and_clears_on_escape_respecting_modals() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::all())
        });

        // Typing a printable character on a page appends to search and focuses the field.
        app.shortcut("z");
        assert!(app.with(|settings| settings.search == "z" && settings.search_focused));

        // Escape while focused clears search cleanly.
        app.shortcut("Escape");
        assert!(app.with(|settings| settings.search.is_empty()));

        // Ctrl+F focuses the always-visible sidebar search field.
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::all())
        });
        app.shortcut("<Control>f");
        assert!(app.with(|settings| settings.search_focused));
        app.type_into_key(super::SEARCH_FIELD, "wifi");
        assert!(app.shows("Wi-Fi"));
        assert!(!app.shows("About"));

        // Escape dismisses an open Asked modal before clearing non-empty search.
        app.send(super::Message::Ask(std::rc::Rc::new(super::Asked::new(
            "Confirm",
            "Proceed?",
            vec![super::Reply::close("Cancel")],
        ))));
        app.send(super::Message::Escape);
        assert!(app.with(|settings| settings.asked.is_none() && settings.search == "wifi"));

        // Escape with no dialog open clears non-empty search and restores the page list.
        app.send(super::Message::Escape);
        assert!(app.with(|settings| settings.search.is_empty()));
        assert!(app.shows("About"));
    }

    #[test]
    fn narrow_search_opens_sidebar_drawer_focuses_field_and_clears_on_dismiss() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(480.0, 600.0, |sender| {
            test_settings(sender, super::Availability::all())
        });
        assert!(!app.with(|settings| settings.narrow_sidebar_open.get()));

        app.shortcut("<Control>f");
        assert!(app.with(|settings| settings.narrow_sidebar_open.get()));
        assert!(
            app.with(|settings| settings.search_focused),
            "Ctrl+F in narrow mode must open the sidebar drawer and focus the search field"
        );

        // Clicking clear inside the narrow drawer clears text without dismissing the drawer.
        app.type_into_key(super::SEARCH_FIELD, "appearance");
        app.press_key("clear");
        assert!(
            app.with(|settings| {
                settings.narrow_sidebar_open.get() && settings.search.is_empty()
            })
        );

        // Closing the narrow drawer clears any active search query.
        app.send(super::Message::Search("appearance".to_owned()));
        app.send(super::Message::ToggleNarrowSidebar);
        assert!(app.with(|settings| {
            !settings.narrow_sidebar_open.get() && settings.search.is_empty()
        }));

        // Typing printable text re-opens the drawer, appends, and focuses the search field.
        app.send(super::Message::TypedSearch("d".to_owned()));
        assert!(app.with(|settings| {
            settings.narrow_sidebar_open.get() && settings.search == "d" && settings.search_focused
        }));
    }

    #[test]
    fn wide_search_does_not_leave_narrow_sidebar_open_after_resize() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::all())
        });
        assert!(!app.with(|settings| settings.narrow.get()));
        assert!(!app.with(|settings| settings.narrow_sidebar_open.get()));

        app.shortcut("<Control>f");
        assert!(
            app.with(|settings| settings.search_focused && !settings.narrow_sidebar_open.get())
        );

        app.send(super::Message::Search("wifi".to_owned()));
        app.send(super::Message::Escape);
        assert!(
            app.with(|settings| settings.search.is_empty() && !settings.narrow_sidebar_open.get())
        );

        app.resize(480.0, 600.0);
        assert!(app.with(|settings| settings.narrow.get() && !settings.narrow_sidebar_open.get()));

        // Opening the narrow sidebar then resizing wide resets narrow_sidebar_open.
        app.shortcut("<Control>f");
        assert!(app.with(|settings| settings.narrow_sidebar_open.get()));
        app.resize(1200.0, 900.0);
        assert!(app.with(|settings| !settings.narrow.get() && !settings.narrow_sidebar_open.get()));
        app.resize(480.0, 600.0);
        assert!(app.with(|settings| settings.narrow.get() && !settings.narrow_sidebar_open.get()));
    }

    #[test]
    fn unavailable_wifi_deep_link_does_not_instantiate_page_or_start_nm() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::none())
        });
        app.send(super::Message::Show("wifi".to_owned()));

        let wifi_at = in_order()
            .position(|entry| entry.name == "wifi")
            .expect("wifi entry");
        assert!(app.shows("Wi-Fi Is Not Available"));
        assert!(app.with(|settings| settings.nm.is_none()));
        assert!(app.with(|settings| settings.pages[wifi_at].is_none()));

        app.send(super::Message::Availability(super::Availability::all()));
        assert!(app.with(|settings| settings.nm.is_some()));
        assert!(app.with(|settings| settings.pages[wifi_at].is_some()));
    }

    #[test]
    fn uninstalled_optional_pages_hide_from_sidebar_and_search_and_show_empty_state_on_deep_link() {
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            test_settings(sender, super::Availability::none())
        });

        // Optional pages are omitted from the sidebar when uninstalled.
        assert!(!app.shows("Streaming"));
        assert!(!app.shows("Bluetooth"));
        assert!(!app.shows("Wi-Fi"));
        assert!(app.shows("Displays"));

        // Settings search also excludes uninstalled pages and their rows.
        app.send(super::Message::StartSearch);
        app.send(super::Message::Search("streaming".to_owned()));
        assert!(app.shows("No Results"));
        app.send(super::Message::Search("bluetooth".to_owned()));
        assert!(app.shows("No Results"));
        app.send(super::Message::Search("wifi".to_owned()));
        assert!(app.shows("No Results"));
        app.send(super::Message::Search(String::new()));

        // Direct deep-link shows a localized empty state with zero interactive controls,
        // and keeps the open entry visible in the sidebar (`wanted || place == self.shown`).
        app.send(super::Message::Show("streaming".to_owned()));
        assert!(app.shows("Streaming Is Not Installed"));
        assert!(!app.shows("Allow Connections"));
        assert!(!app.shows("Ask Here Each Time"));
        assert!(!app.shows("Live Previews"));
        assert!(app.with(|settings| {
            let place = in_order()
                .position(|entry| entry.name == "streaming")
                .expect("streaming entry");
            let entry = in_order().nth(place).expect("streaming entry");
            settings.lists(entry, place)
        }));

        app.send(super::Message::Show("bluetooth".to_owned()));
        assert!(app.shows("Bluetooth Is Not Available"));
        app.send(super::Message::Show("wifi".to_owned()));
        assert!(app.shows("Wi-Fi Is Not Available"));

        // Becoming available restores sidebar visibility and normal search matches.
        app.send(super::Message::Availability(super::Availability::all()));
        app.send(super::Message::Pick("displays".to_owned()));
        assert!(app.shows("Streaming"));
        assert!(app.shows("Bluetooth"));
        assert!(app.shows("Wi-Fi"));
    }

    #[test]
    fn initial_sidebar_matches_local_availability_without_post_open_shift() {
        let local = super::Availability::local();
        let initial_availability = std::rc::Rc::new(std::cell::Cell::new(None));
        let initial_listed = std::rc::Rc::new(std::cell::Cell::new((false, false, false)));
        let capture_availability = std::rc::Rc::clone(&initial_availability);
        let capture_listed = std::rc::Rc::clone(&initial_listed);
        let lists_by_name = |settings: &super::Settings, name: &str| {
            let place = in_order()
                .position(|entry| entry.name == name)
                .expect("optional entry exists");
            let entry = in_order().nth(place).expect("optional entry exists");
            settings.lists(entry, place)
        };
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            let settings = super::Settings::new(sender, None);
            capture_availability.set(Some(settings.availability));
            capture_listed.set((
                lists_by_name(&settings, "streaming"),
                lists_by_name(&settings, "bluetooth"),
                lists_by_name(&settings, "wifi"),
            ));
            settings
        });
        assert_eq!(
            initial_availability.get(),
            Some(local),
            "Settings::new must seed availability synchronously before first frame"
        );
        assert_eq!(
            initial_listed.get(),
            (local.streaming, local.bluetooth, local.wifi),
            "first-frame sidebar entries must match local availability before async probes settle"
        );
        let settled_texts = app.texts();
        assert_eq!(app.shows("Streaming"), local.streaming);
        assert_eq!(app.shows("Bluetooth"), local.bluetooth);
        assert_eq!(app.shows("Wi-Fi"), local.wifi);

        app.send(super::Message::Availability(local));
        assert_eq!(
            app.texts(),
            settled_texts,
            "sidebar labels must not shift when the matching availability probe arrives"
        );
    }

    #[test]
    fn local_probe_populates_first_frame_sidebar_and_skips_redundant_redraw() {
        use meridian_toolkit::App;

        let full_probe = super::Probe {
            stream_binary: true,
            bluez_unit: true,
            bluetooth_adapter: true,
            nm_unit: true,
            wireless_interface: true,
            ..super::Probe::default()
        };
        let initial = std::rc::Rc::new(std::cell::Cell::new(None));
        let capture = std::rc::Rc::clone(&initial);
        let mut app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            let settings = super::Settings::with_local_probe(sender, None, full_probe.clone());
            capture.set(Some(settings.availability));
            settings
        });
        assert_eq!(initial.get(), Some(super::Availability::all()));

        let labels = app.texts();
        let pos = |text: &str| {
            labels
                .iter()
                .position(|shown| shown == text)
                .unwrap_or_else(|| panic!("{text} missing from initial sidebar"))
        };
        assert!(pos("Displays") < pos("Wi-Fi"));
        assert!(pos("Wi-Fi") < pos("Network"));
        assert!(pos("Network") < pos("Bluetooth"));
        assert!(pos("Bluetooth") < pos("Sound"));
        assert!(pos("Streaming") < pos("Date & Time"));

        // Deep-linking opens directly instead of flashing an unavailable empty state.
        app.send(super::Message::Show("wifi".to_owned()));
        assert!(!app.shows("Wi-Fi Is Not Available"));
        let wifi_at = in_order()
            .position(|entry| entry.name == "wifi")
            .expect("wifi entry");
        assert!(app.with(|settings| settings.pages[wifi_at].is_some()));

        let mut direct = super::Settings::with_local_probe(app.sender(), None, full_probe);
        assert!(!direct.update_changed(super::Message::Availability(super::Availability::all())));
    }

    #[test]
    fn partial_local_probe_hides_missing_pages_and_skips_matching_redraw() {
        use meridian_toolkit::App;

        let wired_probe = super::Probe {
            stream_unit: true,
            bluez_bus_activatable: true,
            bluetooth_adapter: true,
            nm_unit: true,
            ..super::Probe::default()
        };
        let expected = super::Availability {
            streaming: true,
            bluetooth: true,
            wifi: false,
        };
        let app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            super::Settings::with_local_probe(sender, None, wired_probe.clone())
        });
        assert!(app.shows("Streaming"));
        assert!(app.shows("Bluetooth"));
        assert!(!app.shows("Wi-Fi"));

        let mut direct = super::Settings::with_local_probe(app.sender(), None, wired_probe);
        assert_eq!(direct.availability, expected);
        assert!(!direct.update_changed(super::Message::Availability(expected)));
    }

    #[test]
    fn sliding_deduplicates_identical_values_and_live_slide_paces_commits() {
        use std::{cell::RefCell, rc::Rc};

        use meridian_toolkit::App;

        let app = meridian_toolkit::testing::AppDriver::with_size(1200.0, 900.0, |sender| {
            super::Settings::new(sender, None)
        });
        let mut settings = super::Settings::new(app.sender(), None);

        assert!(settings.update_changed(super::Message::Sliding("speed", Some(1.25))));
        assert!(!settings.update_changed(super::Message::Sliding("speed", Some(1.25))));
        assert!(settings.update_changed(super::Message::Sliding("speed", Some(1.5))));
        assert!(settings.update_changed(super::Message::Sliding("speed", None)));
        assert!(!settings.update_changed(super::Message::Sliding("speed", None)));

        let committed: Rc<RefCell<Vec<f64>>> = Rc::default();
        let log = Rc::clone(&committed);
        let commit: Rc<dyn Fn(f64)> = Rc::new(move |value| log.borrow_mut().push(value));

        assert!(settings.update_changed(super::Message::LiveSlide {
            key: "glass-clarity",
            share: 0.2,
            value: 0.2,
            held: true,
            commit: Rc::clone(&commit),
        }));
        assert_eq!(*committed.borrow(), vec![0.2]);

        // Duplicate held tick skips both view rebuild and commit.
        assert!(!settings.update_changed(super::Message::LiveSlide {
            key: "glass-clarity",
            share: 0.2,
            value: 0.2,
            held: true,
            commit: Rc::clone(&commit),
        }));
        assert_eq!(*committed.borrow(), vec![0.2]);

        // Release at a new value clears sliding state and flushes immediately.
        assert!(settings.update_changed(super::Message::LiveSlide {
            key: "glass-clarity",
            share: 0.8,
            value: 0.8,
            held: false,
            commit,
        }));
        assert_eq!(settings.ui.sliding("glass-clarity"), None);
        assert_eq!(*committed.borrow(), vec![0.2, 0.8]);
    }
}
