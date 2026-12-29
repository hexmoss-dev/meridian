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
mod results;
mod sections;
mod view;

use std::{cell::RefCell, rc::Rc};

use meridian_config::groups;
use meridian_desktop::DesktopEntry;
use meridian_toolkit::{
    Context, Keysym, Sender, View, WidgetInput, overlay,
    style::Choices,
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Output, Running, Surface,
        layer,
    },
};

use self::{
    browse::{Chosen, GridArrival},
    results::Hit,
    sections::Section,
};
use crate::{
    Shell,
    apps::{self, AppChoice},
    config,
    edge::Edge,
    search::{Searchable, Usage},
    session,
};

/// The app action meridian runs on its shortcut, and the bar on a click;
/// its name among the overlays too.
pub const ACTION: &str = "search";
const BROWSE: &str = "show-apps";
const APPS: &str = "apps";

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
            grid_arrival: GridArrival::default(),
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
    GridScrolled(f32),
    GridSettled(u64),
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
    grid_arrival: GridArrival,
    dock: Option<(Edge, f32)>,
    over_dock: bool,
    shown_listener: Rc<RefCell<Option<ShownListener>>>,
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
            self.arm_grid_arrival();
        }
    }

    pub(super) fn arm_grid_arrival(&mut self) {
        self.grid_arrival.arm();
    }

    fn vanish(&mut self) {
        self.shown = false;
        self.menu = None;
        self.tile_menu = None;
        self.grid_arrival.clear();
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
            self.grid_arrival.disarm();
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

    fn done(&mut self) {
        self.closed();
    }

    fn display(&self) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| Some(&output.name) == self.output.as_ref())
            .or_else(|| self.outputs.first())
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
            Message::Drawn(opened) => {
                if opened == self.opened {
                    self.drawn = true;
                    self.grid_arrival.on_drawn();
                }
            }
            Message::GridScrolled(offset) => self.grid_arrival.on_scrolled(offset),
            Message::GridSettled(seq) => self.grid_arrival.on_settled(seq),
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
        let style = cx.style();
        let mut layers = vec![self.placed_card(style)];
        layers.extend(self.menu(style));
        let root = root_overlay(layers);
        let mut options = LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
            .exclusive_zone(-1)
            .keyboard(KeyboardInteractivity::Exclusive)
            .namespace(if self.browsing { APPS } else { ACTION });
        options.output.clone_from(&self.output);
        let spring = crate::motion::search_card_spring(self.browsing);
        let surface =
            layer((ACTION, self.opened), options, root).on_shown(Message::Drawn(self.opened));
        vec![surface.fading(spring)]
    }
}

fn root_overlay(layers: Vec<View<Message>>) -> View<Message> {
    overlay(layers)
        .on_press(Message::Close)
        .on_key(|keystroke| {
            (keystroke.pressed && keystroke.keysym == Keysym::Escape).then_some(Message::Close)
        })
        .into()
}

#[cfg(test)]
mod tests;
