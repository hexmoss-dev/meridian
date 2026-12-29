//! A sidebar of pages beside the one that is open; on a narrow window the
//! sidebar floats over the page when it is shown.

mod catalog;
mod preload;
mod question;
mod subpage;
mod ui;

use meridian_locale::tr;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_modem::Modem;
use meridian_pages::{Availability, Probe};
use meridian_toolkit::{
    Align, App, Body, Context, Display, Insets, Keystroke, Keysym, Modifiers, Placed, Role, Scroll,
    Secret, Sender, Subscription, Timer, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, empty, label, overlay, paint, search_entry, sidebar, sidebar_item, sidebar_title,
    subscription, surface::Output, toast,
};

#[cfg(test)]
pub(crate) use self::preload::Message as PreloadMessage;
#[cfg(test)]
use self::question::{asked_answer_enabled, asked_has_text};
use self::{
    catalog::{Entry, SECTIONS, in_order},
    preload::{follow_modems, probe_availability},
    question::{ASKED_FIELD, question_view},
    subpage::SubpageStack,
};
pub use self::{
    preload::Preload,
    question::{Asked, Reply},
    subpage::SubpageView,
    ui::{Toast, Ui},
};
use crate::{
    about, appearance, applet_sources, applets, autostart, behaviour, bluetooth, config,
    connection_details, connectivity, control_center, date_time, default_apps, displays,
    edge_style, fonts, keyboard, mobile_network, network, notifications, power, privacy,
    screen_time, shortcuts, sound, streaming, themes, users, wifi, window_rules,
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

    /// Renders the level-2 subpage `id` of this page, or `None` when none
    /// matches.
    fn subpage(&self, _ui: &Ui, _id: &str) -> Option<SubpageView> {
        None
    }

    /// Notified whenever this page's active level-2 subpage changes (`None` =
    /// landing page).
    fn subpage_changed(&mut self, _ui: &Ui, _id: Option<&str>) {}

    /// What it shows over the window, with the window shaded under it.
    fn dialog(&self, _ui: &Ui) -> Option<View<Message>> {
        None
    }

    /// What is lifted off it and dragged about, where it is on the window.
    fn lifted(&self) -> Option<View<Message>> {
        None
    }

    /// Notified whenever this page becomes active or inactive.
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

const SIDEBAR_SIDES: f32 = 6.0;
const SEARCH_SIDES: f32 = 9.0;
const SEARCH_SYMBOL_OPACITY: f32 = 0.55;
const FOUND_INDENT: f32 = 42.0;

const TOAST_FOR: Duration = Duration::from_secs(5);
const SEARCH_FIELD: &str = "search-field";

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
    /// Pushes a level-2 subpage on the active Settings page.
    PushSubpage(String),
    /// Pops the active level-2 subpage back to its landing page.
    PopSubpage,
    /// The page of this name, optional level-2 subpage, and optional row key
    /// to scroll to, as search or an in-page link found it.
    Found(&'static str, Option<&'static str>, Option<&'static str>),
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
    Preload(preload::Message),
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
    Connectivity(connectivity::Message),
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
            Self::Notifications(_) => Some("notifications"),
            Self::Behaviour(_) => Some("behaviour"),
            Self::Multitasking(_) => Some("multitasking"),
            Self::WindowRules(_) => Some("window-rules"),
            Self::DefaultApps(_) => Some("default-apps"),
            Self::DateTime(_) => Some("date-time"),
            Self::ScreenTime(_) => Some("screen-time"),
            Self::Privacy(_) => Some("privacy"),
            Self::Users(_) => Some("users"),
            Self::Autostart(_) => Some("autostart"),
            Self::Connectivity(_) | Self::Streaming(_) => Some("connectivity"),
            Self::About(_) => Some("about"),
            _ => None,
        }
    }
}

pub struct Settings {
    pub(super) sender: Sender<Message>,
    pub(super) pages: Vec<Option<Box<dyn Page>>>,
    pub(super) nm: Option<Rc<network::Nm>>,
    pub(super) preload: Preload,
    pub(super) shown: usize,
    pub(super) subpage: SubpageStack,
    pub(super) ui: Ui,
    asked: Option<Rc<Asked>>,
    asked_secret: Secret,
    toast: Option<(u64, Rc<Toast>)>,
    toasts: u64,
    live_sliders: config::LiveSliders,
    live_flush: Option<Timer>,
    pub(super) search: String,
    search_focused: bool,
    narrow: Cell<bool>,
    narrow_sidebar_open: Cell<bool>,
    pub(super) availability: Availability,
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
            preload: Preload::inert(),
            sender,
            shown: 0,
            subpage: SubpageStack::default(),
            ui: Ui {
                display,
                availability,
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

    fn with_local_probe(sender: Sender<Message>, display: Option<Display>, local: &Probe) -> Self {
        let initial = Availability::from_probe(local);
        let mut settings = Self::without_watchers(sender, display, initial);
        settings.show(0);
        follow_modems(&settings.sender);
        probe_availability(&settings.sender, local.clone());
        crate::config::follow(&settings.sender);
        let sender = settings.sender.clone();
        let nm = &mut settings.nm;
        settings.preload.start(&sender, local, initial, || {
            let _ = nm.get_or_insert_with(|| network::Nm::follow(&sender));
        });
        settings
    }

    /// The settings, the pictures they show handed to the compositor on
    /// `display`, where there is one.
    pub fn new(sender: Sender<Message>, display: Option<Display>) -> Self {
        Self::with_local_probe(sender, display, &Probe::local())
    }

    fn sidebar(&self) -> View<Message> {
        if self.search.trim().is_empty() {
            self.pages_list().key("pages").into()
        } else {
            self.found_list().key("found").into()
        }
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
            self.push_found_entries(&mut items, entry, &text, has_modem);
        }
        if items.is_empty() {
            items.push(no_results_view());
        }
        sidebar([(empty(), items)])
    }

    fn push_found_entries(
        &self,
        items: &mut Vec<View<Message>>,
        entry: &Entry,
        text: &str,
        has_modem: bool,
    ) {
        if !self.availability.lists_name(entry.name, has_modem) {
            return;
        }
        let indexed = meridian_pages::page(entry.name);
        let found = indexed.map_or_else(
            || tr!(entry.title).to_lowercase().contains(text),
            |page| page.matches_with(text, self.availability, has_modem),
        );
        if !found {
            return;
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
        let Some(page) = indexed else {
            return;
        };
        let matched_rows: Vec<_> = page
            .rows_found_with(text, self.availability, has_modem)
            .collect();
        for sub in page.subpages_found_with(text, self.availability, has_modem) {
            if !matched_rows.iter().any(|row| row.title == sub.title) {
                items.push(found_entry(entry.name, Some(sub.id), None, sub.title));
            }
        }
        items.extend(
            matched_rows
                .into_iter()
                .map(|row| found_entry(entry.name, row.subpage, Some(row.key), row.title)),
        );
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
        if page_dialog {
            let _ = self.forward_to_pages(&Message::Escape);
            return;
        }
        if !self.search.is_empty() {
            self.search.clear();
            return;
        }
        if self.pop_subpage() {
            return;
        }
        let _ = self.forward_to_pages(&Message::Escape);
    }

    fn page(&self, corner_scale: f32) -> meridian_toolkit::Page<Message> {
        let entry = in_order().nth(self.shown).expect("a page shown");
        let title = tr!(entry.title);
        if let Some(unavailable) = self.unavailable_page(entry, &title) {
            return unavailable;
        }
        if let Some(sub_id) = self.subpage.active()
            && let Some(subpage) = self.subpage_view(entry, &title, sub_id)
        {
            return subpage;
        }
        let shown = self.pages[self.shown].as_deref();
        let content = shown.map_or_else(empty, |page| page.view(&self.ui));
        let page = meridian_toolkit::Page::scrolled(content.key(entry.name))
            .title(title)
            .key((entry.name, ""))
            .when_some(
                shown.and_then(|page| page.pinned(corner_scale)),
                meridian_toolkit::Page::sticky_overlay,
            );
        match shown.and_then(Page::on_placed) {
            Some(placed) => page.on_placed(placed),
            None => page,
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
        let empty = if asked.secret {
            text.is_empty()
        } else {
            text.trim().is_empty()
        };
        if let Some(reply) = asked.answers.get(at)
            && !(reply.needing_text && empty)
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

fn no_results_view() -> View<Message> {
    label(tr!("no-results"))
        .opacity(SEARCH_SYMBOL_OPACITY)
        .align(Align::Center, Align::Start)
        .margin(Insets {
            top: SIDEBAR_SIDES * 2.0,
            ..Insets::default()
        })
        .key("none")
        .into()
}

fn found_entry(
    page: &'static str,
    subpage: Option<&'static str>,
    row: Option<&'static str>,
    title_id: &'static str,
) -> View<Message> {
    let title = tr!(title_id);
    let metrics = meridian_toolkit::density_metrics();
    let item = overlay![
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
    .on_press(Message::Found(page, subpage, row))
    .role(Role::Tab)
    .accessible_name(title);
    match row {
        Some(key) => item.key((page, key)).into(),
        None => item.key((page, "subpage", subpage.unwrap_or(""))).into(),
    }
}

fn typed(keystroke: &Keystroke) -> Option<String> {
    let held = keystroke.modifiers;
    let plain = !held.control && !held.alt && !held.logo;
    (keystroke.pressed && plain && !keystroke.text.chars().any(char::is_control))
        .then(|| keystroke.text.clone())
        .filter(|text| !text.is_empty())
}

impl Settings {
    fn apply_overlay_message(&mut self, message: Message) -> Option<Message> {
        match message {
            Message::Toast(text) => self.push_toast(Rc::new(Toast {
                text,
                action: None,
                gone: None,
            })),
            Message::ToastWith(toast) => self.push_toast(toast),
            Message::ToastGone(count) => self.end_toast(count, false),
            Message::ToastAction(count) => self.end_toast(count, true),
            Message::Ask(asked) => {
                self.ui.drafts.remove(ASKED_FIELD);
                self.asked_secret = Secret::default();
                self.asked = Some(asked);
            }
            Message::AskedSecret(text) => self.asked_secret = text,
            Message::Answer(at) => self.answer_question(at),
            other => return Some(other),
        }
        None
    }

    fn apply_probe_message(&mut self, message: Message) -> Option<Message> {
        match message {
            Message::Outputs(outputs) => self.ui.outputs = outputs,
            Message::Motor(motor) => self.ui.motor = motor,
            Message::Modems(modems) => {
                self.ui.modems = Rc::clone(&modems);
                let _ = self.forward_to_pages(&Message::Modems(modems));
            }
            Message::Availability(availability) => self.apply_availability(availability),
            Message::Preload(message) => {
                let _ = self.apply_preload(&message);
            }
            other => return Some(other),
        }
        None
    }

    fn update_ui_state(&mut self, message: Message) {
        let Some(message) = self.ui.apply_transient(message) else {
            return;
        };
        let Some(message) = self.apply_overlay_message(message) else {
            return;
        };
        let Some(message) = self.apply_probe_message(message) else {
            return;
        };
        match message {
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
            Message::Choose(choose) => choose(),
            other => {
                let _ = self.forward_to_pages(&other);
            }
        }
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
            Message::PushSubpage(id) => self.push_subpage(id),
            Message::PopSubpage => self.pop_subpage(),
            Message::Preload(message) => self.apply_preload(&message),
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
            Message::Pick(name) => self.show_target(&name, None, false),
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
            Message::PushSubpage(id) => {
                let _ = self.push_subpage(id);
            }
            Message::PopSubpage => {
                let _ = self.pop_subpage();
            }
            Message::Escape => self.escape(),
            Message::Found(name, subpage, key) => {
                self.show_target(name, subpage, true);
                if let Some(key) = key {
                    self.sender.reveal(key);
                }
            }
            Message::Close => {
                if let Some(page) = self.pages[self.shown].as_mut() {
                    page.showing(false);
                }
                self.sender.close();
            }
            Message::Both(messages) => {
                for message in messages.iter() {
                    self.update(message.clone());
                }
            }
            other => self.update_ui_state(other),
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
            over.push(question_view(&self.ui, asked, &self.asked_secret).key("asked"));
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

    fn subscriptions(&self, cx: &Context) -> Vec<Subscription<Message>> {
        (self.active_page_name() == Some("date-time") && !cx.suspended())
            .then(|| {
                subscription::every(Duration::from_secs(1))
                    .map(|_| Message::DateTime(date_time::Message::Tick))
            })
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests;
