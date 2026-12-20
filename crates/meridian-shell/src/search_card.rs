//! Search and the apps: one card, centered between the bar and the dock.
//! Opened as Search it is only a field until something is typed, then
//! grows down over what that finds, one to a row: a sum, apps, open
//! windows, the pages of Settings and what the session can be asked to do.
//! Enter or a click opens the row chosen. Opened to browse the apps it is
//! as tall as three quarters of its width from the start, the apps in
//! sections under the field (`browse`), and typing shows the rows in their
//! place. Search opens over the desktop on its shortcut, from the panel
//! magnifier, or when typing in the overview; the apps open on their own
//! shortcut and from the dock.

pub(crate) mod browse;
mod sections;

use meridian_locale::{tr, tr_noop};
use std::{cell::RefCell, rc::Rc};

use meridian_config::groups;
use meridian_desktop::DesktopEntry;
use meridian_pages::Page;
use meridian_toolkit::{
    Align, Axis, Context, Font, Insets, Keysym, MenuItem, Paint, Sender, Spring, View, Widget,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, column, empty, entry, icon, label,
    lazy_grid, menu, menu_at, overlay, row, scroll,
    style::{CONTINUOUS, Choices, Style, Tier},
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Output, Running, Surface,
        WidgetMaterial, layer,
    },
};

use self::{browse::Chosen, sections::Section};
use crate::{
    Shell,
    apps::{self, AppChoice, Face},
    calculator, config,
    edge::Edge,
    search::{SESSION_ACTIONS, Searchable, Usage, find_apps},
    session,
};

/// The app action meridian runs on its shortcut, and the bar on a click;
/// its name among the overlays too.
pub const ACTION: &str = "search";
const BROWSE: &str = "show-apps";
const APPS: &str = "apps";
const WIDTH: f32 = browse::COLUMNS as f32 * browse::TILE_WIDTH + 2.0 * browse::SIDES;
const TALL: f32 = 0.75;
const MARGIN: f32 = 24.0;
const MAX_APPS: usize = 10;
const MAX_WINDOWS: usize = 6;
const MAX_PAGES: usize = 5;
/// Of the card: how round it is; of its field, how tall, how far from its
/// sides, the gap after its symbol, and its font.
const RADIUS: f32 = 18.5;
const FIELD: f32 = 54.0;
const FIELD_SIDES: f32 = 20.0;
const FIELD_SPACING: f32 = 14.0;
const FIELD_FONT: Font = Font::BODY.size(14.3);
const FIELD_SYMBOL: f32 = 16.0;
const FIELD_SYMBOL_OPACITY: f32 = 0.7;
const LINE: f32 = 0.1;
const ROWS_PADDING: f32 = 8.0;
/// Of a row: how tall, and how far its content is from its sides. Its
/// corners bend over as far as the card's less the padding.
const ROW: f32 = 44.0;
const ROW_SIDES: f32 = 12.0;
const ROW_SPACING: f32 = 12.0;
/// How tall the list gets before it scrolls: eight rows and the room
/// around them.
const LIST_HEIGHT: f32 = 8.0 * ROW + 2.0 * ROWS_PADDING;
const ICON: f32 = 28.0;
const SYMBOL: f32 = 18.0;
/// The mark of an app that runs sandboxed, right after its name.
const SANDBOX_MARK: &str = "package-x-generic-symbolic";
const SANDBOX_MARK_SIZE: f32 = 12.0;
const SANDBOX_MARK_SPACING: f32 = 6.0;
const KIND_FONT: Font = Font::BODY.size(9.17);
const KIND_OPACITY: f32 = 0.7;
const NONE_OPACITY: f32 = 0.6;

enum Opens {
    App(DesktopEntry),
    Sum(String),
    Window(u32),
    Page(&'static str),
    Action(&'static str),
}

struct Hit {
    opens: Opens,
    title: String,
    kind: &'static str,
    icon: Face,
}

impl Hit {
    fn symbolic(&self) -> bool {
        matches!(
            self.opens,
            Opens::Sum(_) | Opens::Page(_) | Opens::Action(_)
        )
    }

    fn app(&self) -> Option<&DesktopEntry> {
        match &self.opens {
            Opens::App(app) => Some(app),
            _ => None,
        }
    }
}

type ShownListener = Box<dyn Fn(bool)>;

pub struct SearchCard {
    app: Running<Card>,
    shown_listener: Rc<RefCell<Option<ShownListener>>>,
    _following: config::Following,
}

impl SearchCard {
    /// Registers the shell actions for Search, Show Apps, and Overview-to-Search handoff.
    pub fn install(shell: &Rc<Shell>, application: &crate::actions::Actions) -> Rc<Self> {
        let outputs = shell.display.outputs();
        let sort_by_most_used = config::get::<groups::Search>().sort_by_most_used;
        let shown_listener: Rc<RefCell<Option<ShownListener>>> = Rc::default();
        let told = Rc::clone(&shown_listener);
        let app = Running::new(&shell.display, |sender| Card {
            sender,
            shell: Rc::clone(shell),
            application: application.clone(),
            apps: Vec::new(),
            usage: Usage::default(),
            sort_by_most_used,
            stale: true,
            outputs,
            output: None,
            shown: false,
            opened: 0,
            drawn: false,
            text: String::new(),
            hits: Rc::default(),
            listed: false,
            selected: 0,
            sight: 0,
            menu: None,
            browsing: false,
            sections: Vec::new(),
            browse_apps: Vec::new(),
            chip: None,
            tile: None,
            tile_menu: None,
            dock: None,
            over_dock: false,
            shown_listener: told,
        });
        let sender = app.sender();
        if sort_by_most_used {
            meridian_loop::spawn(async move {
                sender.send(Message::UsageLoaded(Usage::read().await));
            });
        } else {
            Usage::clear_stored();
        }
        let sender = app.sender();
        let following = config::follow::<groups::Search>(move |search| {
            sender.send(Message::SortByMostUsed(search.sort_by_most_used));
        });
        let search = Rc::new(Self {
            shown_listener,
            app,
            _following: following,
        });
        let sender = search.app.sender();
        shell
            .apps
            .connect_changed(move || sender.send(Message::Stale));
        let sender = search.app.sender();
        shell
            .display
            .on_outputs(move |outputs| sender.send(Message::Outputs(outputs.to_vec())));
        search.take_actions(application);
        search
    }

    /// Runs `listener` as it opens to browse the apps, with whether the
    /// dock goes over it, and once it is gone, with false.
    pub fn connect_shown(&self, listener: impl Fn(bool) + 'static) {
        self.shown_listener.replace(Some(Box::new(listener)));
    }

    /// Opens it to browse the apps on the display named `output`, or the
    /// one the pointer is on; or closes it.
    pub fn browse(&self, output: Option<String>) {
        if self.app.with(|card| card.shown) {
            self.app.sender().send(Message::Close);
            return;
        }
        let sender = self.app.sender();
        match output {
            Some(output) => sender.send(Message::Browse(Some(output))),
            None => meridian_loop::spawn(async move {
                let connector = session::pointer_output().await.ok();
                sender.send(Message::Browse(connector));
            }),
        }
    }

    /// Closes it, opened by itself.
    pub fn close(&self) {
        if self.app.with(|card| card.shown) {
            self.app.sender().send(Message::Close);
        }
    }

    /// Keeps it clear of the dock along `edge`, whose plate reaches `depth`
    /// in from it.
    pub fn keep_clear_of_dock(&self, edge: Edge, depth: f32) {
        self.app.sender().send(Message::DockReaches(edge, depth));
    }

    fn take_actions(self: &Rc<Self>, application: &crate::actions::Actions) {
        let weak = Rc::downgrade(self);
        application.add(ACTION, None, move |_| {
            if let Some(search) = weak.upgrade() {
                search.toggle();
            }
        });
        let weak = Rc::downgrade(self);
        application.add(BROWSE, None, move |_| {
            if let Some(search) = weak.upgrade() {
                search.browse(None);
            }
        });
        let sender = self.app.sender();
        application.add("search-open", Some("(ss)"), move |value| {
            if let Some((output, text)) =
                value.and_then(|value| <(String, String)>::try_from(value).ok())
            {
                sender.send(Message::OpenWith {
                    output: (!output.is_empty()).then_some(output),
                    text,
                });
            }
        });
        let sender = self.app.sender();
        application.add("search-key", Some("s"), move |key| {
            if let Some(key) = key.and_then(|key| String::try_from(key).ok()) {
                sender.send(Message::HandoffKey(key));
            }
        });
    }

    fn toggle(&self) {
        if self.app.with(|card| card.shown) {
            self.app.sender().send(Message::Close);
            return;
        }
        let sender = self.app.sender();
        meridian_loop::spawn(async move {
            let connector = session::pointer_output().await.ok();
            sender.send(Message::Open(connector));
        });
    }
}

#[derive(Debug, Clone)]
enum Message {
    Open(Option<String>),
    OpenWith {
        output: Option<String>,
        text: String,
    },
    Browse(Option<String>),
    Close,
    HandoffKey(String),
    Typed(String),
    Move(isize),
    Choose,
    Chose(usize),
    Menu(usize, f32, f32),
    AppChose(usize, AppChoice),
    MenuClosed,
    Drawn(u64),
    Stale,
    Outputs(Vec<Output>),
    DockReaches(Edge, f32),
    Chip(Option<Section>),
    Step(Keysym),
    Start(String),
    TileMenu(String),
    TileMenuClosed,
    TileChose(String, AppChoice),
    Details(String),
    UsageLoaded(Usage),
    SortByMostUsed(bool),
}

struct Card {
    sender: Sender<Message>,
    shell: Rc<Shell>,
    application: crate::actions::Actions,
    apps: Vec<(String, DesktopEntry, Searchable)>,
    usage: Usage,
    sort_by_most_used: bool,
    stale: bool,
    outputs: Vec<Output>,
    output: Option<String>,
    shown: bool,
    opened: u64,
    drawn: bool,
    text: String,
    hits: Rc<Vec<Hit>>,
    /// The rows are on the card: something was typed since it showed.
    listed: bool,
    selected: usize,
    sight: u64,
    menu: Option<(usize, f32, f32)>,
    browsing: bool,
    sections: Vec<Section>,
    browse_apps: Vec<(Section, DesktopEntry)>,
    chip: Option<Section>,
    tile: Option<Chosen>,
    tile_menu: Option<String>,
    dock: Option<(Edge, f32)>,
    over_dock: bool,
    shown_listener: Rc<RefCell<Option<ShownListener>>>,
}

struct Frame {
    width: f32,
    top: f32,
    height: f32,
    left: f32,
    right: f32,
    columns: usize,
    tile: f32,
}

impl Card {
    fn open(&mut self, output: Option<String>) {
        if self.shown {
            return;
        }
        let sender = self.sender.clone();
        self.shell
            .overlays
            .opening(ACTION, move || sender.send(Message::Close));
        self.output = output;
        self.start_over();
        self.show();
        self.tell_dock();
    }

    fn open_with(&mut self, output: Option<String>, text: String) {
        self.browsing = false;
        if self.shown {
            self.output = output;
            self.start_over();
            self.tell_dock();
        } else {
            self.open(output);
        }
        if !text.is_empty() {
            self.typed(text);
        }
    }

    fn browse(&mut self, output: Option<String>) {
        self.browsing = true;
        self.open(output);
    }

    fn closed(&mut self) {
        if !self.shown {
            return;
        }
        self.shell.overlays.closed(ACTION);
        self.vanish();
        self.tell_dock();
    }

    fn tell_dock(&mut self) {
        let over = self.shown && self.browsing;
        if std::mem::replace(&mut self.over_dock, over) == over {
            return;
        }
        if let Some(listener) = &*self.shown_listener.borrow() {
            listener(over);
        }
    }

    fn start_over(&mut self) {
        self.shell.apps.flush_settling();
        if std::mem::take(&mut self.stale) {
            self.list_apps();
        }
        self.text.clear();
        self.chip = None;
        self.tile = None;
        self.tile_menu = None;
        self.find();
    }

    fn start_app(&mut self, id: &str) {
        self.tile_menu = None;
        if let Some(app) = self.app_by_id(id) {
            self.start(&app);
            self.done();
        }
    }

    fn app_by_id(&self, id: &str) -> Option<DesktopEntry> {
        self.apps
            .iter()
            .find(|(kept, _, _)| kept == id)
            .map(|(_, app, _)| app.clone())
    }

    fn tile_chose(&mut self, id: &str, choice: &AppChoice) {
        self.tile_menu = None;
        if let Some(app) = self.app_by_id(id) {
            self.app_did(&app, choice);
        }
    }

    fn show_details(&mut self, id: &str) {
        self.tile_menu = None;
        if let Some(app) = self.app_by_id(id) {
            apps::show_page(&app);
            self.done();
        }
    }

    fn record_launch(&mut self, app: &DesktopEntry) {
        if self.sort_by_most_used {
            self.usage.remember_started(app);
            self.sort_browse_apps();
        }
    }

    fn sort_browse_apps(&mut self) {
        sections::sort_apps(
            &mut self.browse_apps,
            self.sort_by_most_used.then_some(&self.usage),
        );
    }

    fn start(&mut self, app: &DesktopEntry) {
        apps::launch(app, false);
        self.record_launch(app);
    }

    fn show(&mut self) {
        if !self.shown {
            self.shown = true;
            self.opened += 1;
            self.drawn = false;
            self.listed = false;
            self.menu = None;
        }
    }

    fn vanish(&mut self) {
        self.shown = false;
        self.menu = None;
        self.tile_menu = None;
        self.browsing = false;
    }

    fn handoff_key(&mut self, key: &str) {
        if !self.shown {
            return;
        }
        match key {
            "Escape" => self.closed(),
            "Return" => self.choose(self.selected),
            "Down" | "Tab" => self.move_by(1),
            "Up" | "ISO_Left_Tab" => self.move_by(-1),
            "BackSpace" => {
                let mut text = self.text.clone();
                text.pop();
                self.typed(text);
            }
            typed if typed.chars().count() == 1 => {
                let text = format!("{}{typed}", self.text);
                self.typed(text);
            }
            _ => {}
        }
    }

    fn typed(&mut self, text: String) {
        self.text = text;
        self.find();
        if !self.text.trim().is_empty() {
            self.listed = true;
        }
    }

    fn list_apps(&mut self) {
        let shown = apps::shown();
        self.browse_apps = shown
            .iter()
            .map(|app| (Section::of(&app.categories()), app.clone()))
            .collect();
        self.sections = sections::present(&self.browse_apps);
        if let Some(chip) = self.chip
            && !self.sections.contains(&chip)
        {
            self.chip = None;
        }
        self.sort_browse_apps();
        self.apps = shown
            .into_iter()
            .map(|app| {
                let searchable = Searchable::of(&app);
                (app.id().to_owned(), app, searchable)
            })
            .collect();
    }

    /// What the field's text finds, the first chosen; emptied, what it
    /// found stays to fold away. Exact session action matches rank ahead of
    /// Settings pages while partial action matches stay last, so Enter on a
    /// half-typed word does not restart.
    fn find(&mut self) {
        let text = self.text.trim().to_lowercase();
        if text.is_empty() {
            return;
        }
        let mut hits = Vec::new();
        let finds = config::get::<groups::Search>();
        if finds.sums
            && let Some(value) = calculator::evaluate(&text)
        {
            let result = calculator::written(value);
            hits.push(Hit {
                title: format!("= {result}"),
                kind: tr_noop!("enter-copies-it"),
                icon: themed("accessories-calculator-symbolic"),
                opens: Opens::Sum(result),
            });
        }
        let found = find_apps(
            self.apps
                .iter()
                .map(|(id, _, searchable)| (id.as_str(), searchable)),
            &text,
            &self.usage,
        );
        hits.extend(
            found
                .into_iter()
                .take(MAX_APPS)
                .filter_map(|id| self.apps.iter().find(|(kept, _, _)| kept == id))
                .map(|(_, app, _)| Hit {
                    title: app.name(),
                    kind: tr_noop!("application"),
                    icon: apps::app_face(Some(app)),
                    opens: Opens::App(app.clone()),
                }),
        );
        if finds.open_windows {
            hits.extend(self.windows_found(&text));
        }
        let (exact_actions, other_actions): (Vec<Hit>, Vec<Hit>) = SESSION_ACTIONS
            .iter()
            .filter(|action| action.matches(&text))
            .map(|action| Hit {
                title: tr!(action.title),
                kind: tr_noop!("action"),
                icon: themed(action.icon),
                opens: Opens::Action(action.name),
            })
            .partition(|hit| hit.title.to_lowercase() == text);
        hits.extend(exact_actions);
        if finds.settings_pages {
            hits.extend(
                meridian_pages::PAGES
                    .iter()
                    .filter(|page| self.lists(page) && page.matches(&text))
                    .take(MAX_PAGES)
                    .map(|page| Hit {
                        title: tr!(page.title),
                        kind: tr_noop!("settings-2"),
                        icon: themed(page.icon),
                        opens: Opens::Page(page.name),
                    }),
            );
        }
        hits.extend(other_actions);
        self.hits = Rc::new(hits);
        self.menu = None;
        self.select(0);
    }

    fn windows_found(&self, text: &str) -> Vec<Hit> {
        self.shell
            .wayland
            .windows()
            .into_iter()
            .filter(|window| {
                window.title.to_lowercase().contains(text)
                    || window.app_id.to_lowercase().contains(text)
            })
            .take(MAX_WINDOWS)
            .map(|window| {
                let app = self.shell.apps.for_app_id(&window.app_id);
                Hit {
                    icon: apps::app_face(app.as_ref()),
                    title: if window.title.is_empty() {
                        app.map_or(window.app_id, |app| app.name())
                    } else {
                        window.title
                    },
                    kind: tr_noop!("window"),
                    opens: Opens::Window(window.id),
                }
            })
            .collect()
    }

    fn finding(&self) -> bool {
        self.listed && !self.text.trim().is_empty()
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.sight += 1;
    }

    fn move_by(&mut self, by: isize) {
        let count = self.hits.len();
        if self.finding() && count > 0 {
            self.select(self.selected.saturating_add_signed(by).min(count - 1));
        }
    }

    fn choose(&mut self, index: usize) {
        if !self.finding() {
            if let Some(app) = self.chosen_app().filter(|_| self.browsing) {
                self.start(&app);
                self.done();
            }
            return;
        }
        let Some(hit) = self.hits.get(index) else {
            return;
        };
        let launched = match &hit.opens {
            Opens::App(app) => Some(app.clone()),
            Opens::Sum(result) => {
                self.shell.wayland.copy(result);
                None
            }
            Opens::Window(id) => {
                self.shell.wayland.activate(*id);
                None
            }
            Opens::Page(page) => {
                apps::open_settings_page(page);
                None
            }
            Opens::Action(action) => {
                self.application.activate(action, None);
                None
            }
        };
        if let Some(app) = launched {
            self.start(&app);
        }
        self.done();
    }

    fn app_chose(&mut self, index: usize, choice: &AppChoice) {
        self.menu = None;
        if let Some(app) = self.hits.get(index).and_then(Hit::app).cloned() {
            self.app_did(&app, choice);
        }
    }

    fn app_did(&mut self, app: &DesktopEntry, choice: &AppChoice) {
        let app = app.clone();
        let started = match choice {
            AppChoice::Pin(pinned) => {
                apps::pin_to_dock(app.id(), *pinned);
                false
            }
            AppChoice::NewWindow => {
                apps::launch(&app, true);
                true
            }
            AppChoice::Run(action) => {
                apps::run_action(&app, action);
                true
            }
        };
        if started {
            self.record_launch(&app);
            self.done();
        }
    }

    fn done(&mut self) {
        self.closed();
    }

    fn lists(&self, page: &Page) -> bool {
        self.shell
            .availability
            .get()
            .lists_page(page, self.shell.modem.get())
    }

    fn display(&self) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| Some(&output.name) == self.output.as_ref())
            .or_else(|| self.outputs.first())
    }

    fn field(&self) -> View<Message> {
        let stepping = self.browsing && !self.finding();
        let parts: Vec<View<Message>> = vec![
            icon("system-search-symbolic", FIELD_SYMBOL)
                .opacity(FIELD_SYMBOL_OPACITY)
                .align(Align::Center, Align::Center)
                .into(),
            entry(&self.text)
                .font(FIELD_FONT)
                .placeholder(tr!("search"))
                .no_focus_ring()
                .autofocus()
                .on_input(|text| Message::Typed(text.clone()))
                .on_key(move |keystroke| {
                    if !keystroke.pressed {
                        return None;
                    }
                    match keystroke.keysym {
                        Keysym::Escape => Some(Message::Close),
                        key @ (Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down)
                            if stepping =>
                        {
                            Some(Message::Step(key))
                        }
                        Keysym::Down | Keysym::Tab => Some(Message::Move(1)),
                        Keysym::Up | Keysym::ISO_Left_Tab => Some(Message::Move(-1)),
                        Keysym::Return | Keysym::KP_Enter => Some(Message::Choose),
                        _ => None,
                    }
                })
                .expand_width()
                .align(Align::Fill, Align::Center)
                .into(),
        ];
        row(parts)
            .spacing(FIELD_SPACING)
            .min_size(0.0, FIELD)
            .margin(Insets {
                left: FIELD_SIDES,
                right: FIELD_SIDES,
                ..Insets::default()
            })
            .into()
    }

    fn parts(&self, width: f32, grows_to: Option<f32>, style: &Style) -> Vec<View<Message>> {
        let mut parts = vec![self.field()];
        if self.listed {
            let results = self.results(width, grows_to, style);
            // Emptied, or before the card is drawn, the rows fold away
            // into the field, as the card closes over them.
            let results = if self.drawn && self.finding() {
                results
            } else {
                results.visible_height(0.0)
            };
            if grows_to.is_some() {
                parts.push(results);
            } else {
                parts.insert(0, results);
            }
        }
        parts
    }

    fn card(&self, frame: &Frame, style: &Style) -> View<Message> {
        let inside = if self.browsing {
            self.browse_card(frame, style)
        } else {
            column(self.parts(frame.width, Some(LIST_HEIGHT), style)).into()
        };
        card_frame(frame.width, inside, style)
    }

    fn browse_card(&self, frame: &Frame, style: &Style) -> View<Message> {
        let line = || {
            empty()
                .min_size(0.0, 1.0)
                .background(Paint::Foreground(LINE))
        };
        let mut parts = vec![self.field()];
        if self.finding() {
            parts.push(self.results(frame.width, Some(f32::INFINITY), style));
        } else {
            parts.push(self.chips());
            parts.push(line());
            parts.push(self.grid_view(frame.columns, frame.tile));
        }
        column(parts)
            .min_size(frame.width, frame.height)
            .max_width(frame.width)
            .max_height(frame.height)
            .into()
    }

    /// Where the card goes on the display it is on: as wide as seven tiles
    /// where the display is as wide, and browsing three quarters as tall,
    /// centered in the room between the bar and the dock. Opened as Search
    /// its top is where it would be browsing, so that the field is in one
    /// place whichever way it opened.
    fn frame(&self) -> Frame {
        let (width, height) = self.display().map_or((WIDTH, WIDTH), |output| {
            (output.width as f32, output.height as f32)
        });
        let (left, right, below) = match self.dock {
            Some((Edge::Left, depth)) => (depth, 0.0, 0.0),
            Some((Edge::Right, depth)) => (0.0, depth, 0.0),
            Some((_, depth)) => (0.0, 0.0, depth),
            None => (0.0, 0.0, 0.0),
        };
        let above = config::get::<groups::Panel>().height as f32;
        let across = (width - left - right - 2.0 * MARGIN).max(0.0);
        let card = WIDTH.min(across).max(0.0);
        let room = (height - above - below - 2.0 * MARGIN).max(FIELD);
        let tall = (card * TALL).round().clamp(FIELD, room);
        let columns = ((card - 2.0 * browse::SIDES) / browse::TILE_WIDTH)
            .floor()
            .clamp(1.0, browse::COLUMNS as f32);
        Frame {
            width: card,
            top: (above + MARGIN + (room - tall) / 2.0).floor(),
            height: tall,
            left,
            right,
            columns: columns as usize,
            tile: ((card - 2.0 * browse::SIDES) / columns).floor(),
        }
    }

    fn placed_card(&self, style: &Style) -> View<Message> {
        let frame = self.frame();
        self.card(&frame, style)
            .absorbs_presses()
            .align(Align::Center, Align::Start)
            .margin(Insets {
                top: frame.top,
                left: frame.left,
                right: frame.right,
                ..Insets::default()
            })
    }

    fn results(&self, width: f32, grows_to: Option<f32>, style: &Style) -> View<Message> {
        let list: View<Message> = if self.hits.is_empty() {
            label(tr!("nothing-found"))
                .opacity(NONE_OPACITY)
                .min_size(0.0, ROW)
                .align(Align::Center, Align::Center)
                .into()
        } else {
            let (hits, selected, radius) =
                (Rc::clone(&self.hits), self.selected, row_radius(style));
            lazy_grid(
                1,
                hits.len(),
                (width - 2.0 * ROWS_PADDING, ROW),
                move |at| hit_row(&hits[at], at, at == selected, radius),
            )
            .scroll_into_view(selected, selected, self.sight)
            .into()
        };
        let list = scroll(Axis::Down, overlay![list.margin(Insets::all(ROWS_PADDING))]);
        let line = empty()
            .min_size(0.0, 1.0)
            .background(Paint::Foreground(LINE));
        match grows_to {
            Some(most) => column![line, list.max_content_size(most)].into(),
            None => column![list.max_content_size(f32::INFINITY), line].into(),
        }
    }

    fn menu(&self) -> Option<View<Message>> {
        let (at, x, y) = self.menu?;
        let app = self.hits.get(at).and_then(Hit::app)?;
        let pinned = Some(apps::pinned().iter().any(|id| id == app.id()));
        let sections = apps::app_menu_items(
            app,
            vec![MenuItem::new(tr!("open"), Message::Chose(at))],
            pinned,
            Vec::new(),
            move |choice| Message::AppChose(at, choice),
        );
        Some(menu_at((x, y), true, menu(sections), Message::MenuClosed))
    }
}

impl Component for Card {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Open(output) => {
                self.browsing = false;
                self.open(output);
            }
            Message::OpenWith { output, text } => self.open_with(output, text),
            Message::Browse(output) => self.browse(output),
            Message::Close => self.closed(),
            Message::HandoffKey(key) => self.handoff_key(&key),
            Message::Typed(text) => self.typed(text),
            Message::Move(by) => self.move_by(by),
            Message::Choose => self.choose(self.selected),
            Message::Chose(index) => self.choose(index),
            Message::Menu(index, x, y) => {
                self.select(index);
                self.menu = Some((index, x, y));
            }
            Message::AppChose(index, choice) => self.app_chose(index, &choice),
            Message::MenuClosed => self.menu = None,
            Message::Drawn(opened) => self.drawn |= opened == self.opened,
            Message::Stale => {
                if self.shown {
                    self.list_apps();
                    self.find();
                } else {
                    self.stale = true;
                }
            }
            Message::Outputs(outputs) => self.outputs = outputs,
            Message::DockReaches(edge, depth) => self.dock = Some((edge, depth)),
            Message::Chip(chip) => self.choose_chip(chip),
            Message::Step(key) => self.step(key),
            Message::Start(id) => self.start_app(&id),
            Message::TileMenu(id) => self.tile_menu = Some(id),
            Message::TileMenuClosed => self.tile_menu = None,
            Message::TileChose(id, choice) => self.tile_chose(&id, &choice),
            Message::Details(id) => self.show_details(&id),
            Message::UsageLoaded(loaded) => {
                if self.sort_by_most_used {
                    self.usage.merge_loaded(loaded);
                    self.sort_browse_apps();
                    if self.finding() {
                        self.find();
                    }
                }
            }
            Message::SortByMostUsed(enabled) => {
                if self.sort_by_most_used == enabled {
                    return;
                }
                self.sort_by_most_used = enabled;
                if !enabled {
                    self.usage.clear();
                }
                self.sort_browse_apps();
                if self.finding() {
                    self.find();
                }
            }
        }
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        if !self.shown {
            return Vec::new();
        }
        let mut layers = vec![self.placed_card(cx.style())];
        layers.extend(self.menu());
        let root = overlay(layers).on_press(Message::Close);
        let mut options = LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
            .exclusive_zone(-1)
            .keyboard(KeyboardInteractivity::Exclusive)
            .namespace(if self.browsing { APPS } else { ACTION });
        options.output.clone_from(&self.output);
        let surface = layer(ACTION, options, root).on_shown(Message::Drawn(self.opened));
        // Opened again as it fades out, a card is there at once in place of
        // the going one.
        vec![surface.fading_out(Spring::SWIFT)]
    }
}

fn corner_divisor(style: &Style) -> f32 {
    if style.simple_corners {
        1.0
    } else {
        CONTINUOUS
    }
}

fn card_radius(style: &Style) -> f32 {
    let max_outer = (FIELD / 2.0) / corner_divisor(style);
    (RADIUS * style.corner_scale).min(max_outer)
}

fn row_radius(style: &Style) -> f32 {
    (card_radius(style) - ROWS_PADDING / corner_divisor(style)).max(0.0)
}

fn card_frame<M: 'static>(width: f32, inside: View<M>, style: &Style) -> View<M> {
    let radius = card_radius(style);
    // Cut to the card inside it, which would cut off its own shadow.
    let inside = inside.exact_radius(radius).clip().animate(Spring::SWIFT);
    overlay![inside]
        .min_size(width, 0.0)
        .exact_radius(radius)
        .part(Tier::Card)
        .animate(Spring::SWIFT)
        .key("search-card")
        .into()
}

fn themed(name: &str) -> Face {
    Face::Named(name.to_owned())
}

fn hit_row(hit: &Hit, at: usize, chosen: bool, radius: f32) -> View<Message> {
    let size = if hit.symbolic() { SYMBOL } else { ICON };
    let mut named: Vec<View<_>> = vec![
        label(hit.title.clone())
            .ellipsize()
            .align(Align::Start, Align::Center)
            .into(),
    ];
    if hit.app().is_some_and(apps::sandboxed) {
        named.push(
            icon(SANDBOX_MARK, SANDBOX_MARK_SIZE)
                .opacity(KIND_OPACITY)
                .align(Align::Center, Align::Center)
                .into(),
        );
    }
    let content = row![
        overlay![hit.icon.view(size).align(Align::Center, Align::Center)].min_size(ICON, 0.0),
        row(named).spacing(SANDBOX_MARK_SPACING).expand_width(),
        label(tr!(hit.kind))
            .font(KIND_FONT)
            .opacity(KIND_OPACITY)
            .align(Align::End, Align::Center),
    ]
    .spacing(ROW_SPACING)
    .margin(Insets {
        left: ROW_SIDES,
        right: ROW_SIDES,
        ..Insets::default()
    });
    let row = overlay![content]
        .exact_radius(radius)
        .list_item(chosen)
        .on_press(Message::Chose(at));
    if hit.app().is_some() {
        row.on_secondary_press(move |x, y| Message::Menu(at, x, y))
            .into()
    } else {
        row.into()
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{
        Align, Context, Insets, View, Widget, WidgetLayout, column, empty, overlay,
        style::{CONTINUOUS, Choices},
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    use super::{
        FIELD, Hit, Message, Opens, ROW, ROWS_PADDING, WIDTH, card_frame, hit_row, row_radius,
        themed,
    };

    struct CardProbe {
        choices: Choices,
        height: f32,
        include_row: bool,
    }

    impl Component for CardProbe {
        type Message = Message;

        fn choices(&self, _: Choices) -> Choices {
            self.choices
        }

        fn update(&mut self, _: Message) {}

        fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
            let style = cx.style();
            let inside: View<Message> = if self.include_row {
                let hit = Hit {
                    opens: Opens::Sum("4".to_owned()),
                    title: "= 4".to_owned(),
                    kind: "enter-copies-it",
                    icon: themed("accessories-calculator-symbolic"),
                };
                column![
                    empty().min_size(WIDTH, FIELD),
                    overlay![hit_row(&hit, 0, true, row_radius(style)).key("hit-row")]
                        .min_size(WIDTH - 2.0 * ROWS_PADDING, ROW)
                        .margin(Insets::all(ROWS_PADDING)),
                ]
                .min_size(WIDTH, self.height)
                .into()
            } else {
                empty().min_size(WIDTH, self.height)
            };
            let card = card_frame(WIDTH, inside, style).align(Align::Center, Align::Start);
            vec![window("search-probe", WindowOptions::default(), card)]
        }
    }

    fn measured(choices: Choices, height: f32, include_row: bool) -> (f32, Option<f32>) {
        let driver = Driver::with_size(1200.0, 900.0, |_| CardProbe {
            choices,
            height,
            include_row,
        });
        let card = driver
            .drawn_background_of_key("search-card")
            .expect("search card paints background");
        let row = driver
            .drawn_background_of_key("hit-row")
            .map(|rect| rect.radii[0]);
        (card.radii[0], row)
    }

    #[test]
    fn search_card_keeps_consistent_corner_radius_when_empty_or_populated() {
        for simple_corners in [false, true] {
            let divisor = if simple_corners { 1.0 } else { CONTINUOUS };
            for corner_scale in [0.0, 0.5, 1.0, 1.5, 2.0] {
                let choices = Choices {
                    corner_scale,
                    simple_corners,
                    ..Choices::default()
                };
                let (empty_radius, _) = measured(choices, FIELD, false);
                let (populated_radius, row_radius) =
                    measured(choices, FIELD + 1.0 + ROW + 2.0 * ROWS_PADDING, true);
                let (browse_radius, _) = measured(choices, (WIDTH * 0.75).round(), false);

                assert!(
                    (empty_radius - populated_radius).abs() < 1e-4,
                    "scale={corner_scale} simple={simple_corners}: empty={empty_radius} populated={populated_radius}"
                );
                assert!(
                    (empty_radius - browse_radius).abs() < 1e-4,
                    "scale={corner_scale} simple={simple_corners}: empty={empty_radius} browse={browse_radius}"
                );

                let row_radius = row_radius.expect("selected hit row paints background");
                let expected_row = (populated_radius - ROWS_PADDING / divisor).max(0.0);
                assert!(
                    (row_radius - expected_row).abs() < 1e-4,
                    "scale={corner_scale} simple={simple_corners}: outer={populated_radius} row={row_radius} expected_row={expected_row}"
                );
            }
        }
    }
}
