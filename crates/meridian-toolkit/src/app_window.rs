//! What every app's main window is: a panel docked at its side when it has a
//! sidebar or a list, and one at its other side for details of what the page
//! shows, its page under a toolbar on the window's ground, the window's own
//! buttons, a window menu with the app's keyboard shortcuts and its about
//! dialog, and the keys that close it.

mod body;
mod chrome;
mod dispatch;
mod menu_bar;
mod page;
mod relocation;
mod sidebar_search;
mod state;
#[cfg(test)]
mod tests;
mod toolbar;

#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use self::relocation::RELOCATION_HYSTERESIS;
pub(crate) use self::toolbar::header_band_backdrop;
pub use self::{
    body::{Body, WindowGeometry},
    page::Page,
    relocation::RelocatedPart,
    toolbar::ToolbarItem,
};

#[cfg(test)]
use std::hash::Hash;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use meridian_motion::Spring;

#[cfg(test)]
use crate::Sender;
use crate::{
    WidgetInput, WidgetMotion,
    about::About,
    app::{Surface, window_keyed},
    display::Display,
    navigation,
    preferences::{ButtonLayout, Following},
    sender::{NotOpened, ToastAsk},
    shortcuts::ShortcutSection,
    surface::{WindowOptions, WindowState},
    view::{Key, Sink, View, Widget, empty},
};

use self::{
    body::{Keys, Panel},
    chrome::{Chrome, crossfade_keyed_page},
    dispatch::{Dispatch, bind_window_surface},
};

/// How tall the toolbar over a page is at the default corner size.
pub const TOOLBAR: f32 = navigation::CAPSULE + 2.0 * INSET;
pub(crate) const SPLIT_WIDTH: f32 = 600.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const TOOLBAR_SIDES: f32 = INSET;
pub(crate) const TOOLBAR_SPACING: f32 = 8.0;
/// How narrow the middle of the toolbar, a title or a path with what is
/// beside it, gets before the actions leave for the window menu.
pub(crate) const MIDDLE_LEAST: f32 = 240.0;
const TITLE_SIDES: f32 = 14.0;
pub(crate) const INSET: f32 = 5.0;
pub(crate) const BOTTOM_BAR_INSET: f32 = 12.0;
/// Room before the window's buttons on the panel's top row.
pub(crate) const PANEL_SIDES: f32 = 13.0;
pub(crate) const PANEL_TOP: f32 = 10.0;

pub(crate) fn window_inset(corner_scale: f32) -> f32 {
    (INSET * corner_scale.max(0.5)).round()
}

/// How tall the toolbar over a page is at `corner_scale`.
pub fn toolbar_height(corner_scale: f32) -> f32 {
    navigation::capsule_height() + 2.0 * window_inset(corner_scale)
}

pub(crate) fn panel_radius(style: &meridian_style::Style) -> f32 {
    let inset = window_inset(style.corner_scale);
    let gap = if style.simple_corners {
        inset
    } else {
        inset / meridian_style::CONTINUOUS
    };
    (meridian_style::WINDOW_RADIUS * style.corner_scale - gap).max(0.0)
}
pub(crate) const SIDEBAR_SHARE: f32 = 0.25;
pub(crate) const SIDEBAR_LEAST: f32 = 200.0;
pub(crate) const SIDEBAR_MOST: f32 = 280.0;
pub(crate) const LIST_SHARE: f32 = 0.3;
pub(crate) const LIST_LEAST: f32 = 240.0;
pub(crate) const LIST_MOST: f32 = 380.0;
pub(crate) const PAGE_LEAST: f32 = 400.0;
pub(crate) const SLIDE: Spring = Spring::QUICK;
const TOAST_PLAIN: Duration = Duration::from_secs(4);
const TOAST_ACTION: Duration = Duration::from_secs(8);
const TOAST_FOR: Duration = Duration::from_secs(5);
const SIDEBAR_KEY: &str = "F9";
const SWIPE_EDGE: f32 = 16.0;
const SWIPE_FAR: f32 = 40.0;
const INFO_KEY: &str = "F8";

/// What an app's window is told of, through the message of the app's own
/// that carries it.
#[derive(Debug, Clone)]
pub enum AppWindowMessage {
    /// Which of the window's buttons go at its start and its end.
    Layout(ButtonLayout),
    State(WindowState),
    /// Compositor-suggested upper size bounds (`xdg_toplevel::configure_bounds`).
    Bounds(Option<(u32, u32)>),
    /// How wide and tall the window is laid out.
    Sized(f32, f32),
    /// Show or Hide Sidebar in the window menu, or its key, was pressed.
    Sidebar,
    /// The sidebar shown over the page was done with: a row picked, or a
    /// press beside it.
    SidebarAway,
    /// Show or Hide Details in the window menu, or the info sidebar's key,
    /// was pressed, or a button an app has for it.
    Info,
    /// The info sidebar shown over the page was done with.
    InfoAway,
    About,
    Shortcuts,
    /// The dialog shown was closed.
    Dismissed,
    /// A link of the about dialog was pressed.
    Open(String),
    /// Nothing opened the link or file the app asked to open.
    NotOpened(String),
    /// The active toast was closed or expired.
    ToastAway,
    /// How many of its buffers' pixels a logical pixel of the window is.
    Scale(f32),
    /// The display output the window is currently on, or `None` if unentered.
    Output(Option<crate::surface::Output>),
    /// The toolbar of the page of this title, as above, left these of its
    /// actions out for want of room, by their place among them.
    ActionsLeftOut(String, Vec<usize>),
    /// The toolbar of the page of this title measured this tall.
    ToolbarSized(String, f32),
    /// The floating bottom bar of the page of this title measured this tall.
    BottomBarSized(String, f32),
    /// A relocated toolbar capsule at the bottom of the page of this title
    /// measured this wide.
    RelocatedSized(String, RelocatedPart, f32),
    /// Active bottom clearance changed after a page read [`crate::Context::bottom_clearance`].
    BottomClearanceChanged,
    /// The toolbar of the page of this title had `available` width for its
    /// middle view, whose natural width measured `natural`.
    ToolbarMiddleFit(String, f32, f32),
    /// Whether the scrolled page of this title has scrolled past its top edge.
    PageScrolled(String, crate::view::ScrollPastTop),
    /// Whether a global menu host is active on the window's primary output.
    GlobalMenuActive(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    About,
    Shortcuts,
}

struct ActiveToast {
    generation: u64,
    text: String,
    action: Option<(String, Rc<dyn Fn()>)>,
    timeout: Duration,
    above_modal: bool,
}

/// The main window of an app, as every app has it, kept by the component
/// the app runs in.
pub struct AppWindow {
    display: Option<Display>,
    about: About,
    shortcuts: Vec<ShortcutSection>,
    body_shortcut_sections: RefCell<Option<Vec<ShortcutSection>>>,
    body_shortcuts: RefCell<Vec<ShortcutSection>>,
    body_bound_shortcuts: RefCell<Vec<String>>,
    layout: ButtonLayout,
    _following: Following,
    state: WindowState,
    window_bounds: Option<(u32, u32)>,
    last_max_size: Cell<(u32, u32)>,
    predicted_no_maximize: Cell<Option<bool>>,
    fixed_size: Cell<bool>,
    width: Option<f32>,
    height: Option<f32>,
    sidebar_hidden: bool,
    sidebar_out: bool,
    sidebar_toggled: bool,
    sidebar_hidden_default: Cell<bool>,
    sidebar_controlled: Cell<Option<bool>>,
    info_hidden: bool,
    info_out: bool,
    info_toggled: bool,
    info_hidden_default: Cell<bool>,
    info_controlled: Cell<Option<bool>>,
    has_sidebar: Cell<bool>,
    has_list: Cell<bool>,
    has_info: Cell<bool>,
    size_read: Cell<bool>,
    default_shortcuts: Cell<bool>,
    sidebar_bounds: Cell<Option<(f32, f32)>>,
    info_bounds: Cell<Option<(f32, f32)>>,
    inset: Cell<f32>,
    bottom_clearance: Cell<f32>,
    bottom_clearance_read: Rc<Cell<bool>>,
    shown: Option<Shown>,
    scale: f32,
    output: Option<crate::surface::Output>,
    left_out: RefCell<HashMap<String, Vec<usize>>>,
    toolbar_heights: RefCell<HashMap<String, f32>>,
    bottom_bar_heights: RefCell<HashMap<String, f32>>,
    bottom_bar_estimates: RefCell<HashMap<String, f32>>,
    relocations: RefCell<HashMap<String, relocation::ToolbarRelocation>>,
    toolbar_caps: RefCell<HashMap<String, relocation::ToolbarCapabilities>>,
    scrolled_pages: RefCell<HashMap<String, crate::view::ScrollPastTop>>,
    active_toolbar_keys: RefCell<HashSet<String>>,
    toast: Option<ActiveToast>,
    toast_gen: u64,
    tell_not_opened: NotOpened,
    quit: Option<Rc<dyn Fn()>>,
    global_menu_active: bool,
    pending_open_menu: Rc<Cell<Option<u32>>>,
}

struct Rooms {
    info: f32,
    left: f32,
    right: f32,
    sidebar_shown: bool,
    sidebar_out: bool,
    info_docked: bool,
    info_shown: bool,
    info_out: bool,
}

struct WindowBindings<M> {
    shortcuts: Vec<(String, M)>,
    default_shortcuts: bool,
    sidebar_toggle: Sink<M>,
    info_toggle: Sink<M>,
    keys: Option<Keys<M>>,
    global_menu_mnemonics: Vec<(char, u32)>,
    global_menu_open_active: bool,
}

#[derive(Clone, Copy)]
struct PanelConfig {
    has_info: bool,
    sidebar_width: Option<(f32, f32)>,
    info_width: Option<(f32, f32)>,
    sidebar_hidden_default: bool,
    controlled_sidebar: Option<bool>,
    info_hidden_default: bool,
    controlled_info: Option<bool>,
}

impl AppWindow {
    /// A window on `display`, or with none under a test's driver, for a
    /// [`crate::surface::Component`] that manages one or more windows of its own.
    #[cfg(test)]
    pub fn new<M: 'static>(
        display: Option<&Display>,
        about: About,
        sender: &Sender<M>,
        told: impl Fn(AppWindowMessage) -> M + 'static,
    ) -> Self {
        Self::on(display, about, sender, told)
    }

    #[cfg(test)]
    pub(crate) fn on<M: 'static>(
        display: Option<&Display>,
        about: About,
        sender: &Sender<M>,
        told: impl Fn(AppWindowMessage) -> M + 'static,
    ) -> Self {
        let sender = sender.clone();
        let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sender.send(told(msg)));
        Self::on_run(display, about, &run)
    }

    pub(crate) fn on_run(
        display: Option<&Display>,
        about: About,
        run: &Rc<dyn Fn(AppWindowMessage)>,
    ) -> Self {
        let laying = Rc::clone(run);
        let (layout, following) = ButtonLayout::initial_and_follow(display, move |layout| {
            laying(AppWindowMessage::Layout(layout));
        });
        let telling = Rc::clone(run);
        let tell_not_opened: NotOpened =
            Rc::new(move |uri| telling(AppWindowMessage::NotOpened(uri)));
        Self {
            display: display.cloned(),
            about,
            shortcuts: Vec::new(),
            body_shortcut_sections: RefCell::new(None),
            body_shortcuts: RefCell::new(Vec::new()),
            body_bound_shortcuts: RefCell::new(Vec::new()),
            layout,
            _following: following,
            state: WindowState::default(),
            window_bounds: None,
            last_max_size: Cell::new((0, 0)),
            predicted_no_maximize: Cell::new(None),
            fixed_size: Cell::new(false),
            width: None,
            height: None,
            sidebar_hidden: false,
            sidebar_out: false,
            sidebar_toggled: false,
            sidebar_hidden_default: Cell::new(false),
            sidebar_controlled: Cell::new(None),
            info_hidden: false,
            info_out: false,
            info_toggled: false,
            info_hidden_default: Cell::new(false),
            info_controlled: Cell::new(None),
            has_sidebar: Cell::new(false),
            has_list: Cell::new(false),
            has_info: Cell::new(false),
            size_read: Cell::new(false),
            default_shortcuts: Cell::new(true),
            sidebar_bounds: Cell::new(None),
            info_bounds: Cell::new(None),
            inset: Cell::new(INSET),
            bottom_clearance: Cell::new(0.0),
            bottom_clearance_read: Rc::new(Cell::new(false)),
            shown: None,
            scale: 1.0,
            output: None,
            left_out: RefCell::new(HashMap::new()),
            toolbar_heights: RefCell::new(HashMap::new()),
            bottom_bar_heights: RefCell::new(HashMap::new()),
            bottom_bar_estimates: RefCell::new(HashMap::new()),
            relocations: RefCell::new(HashMap::new()),
            toolbar_caps: RefCell::new(HashMap::new()),
            scrolled_pages: RefCell::new(HashMap::new()),
            active_toolbar_keys: RefCell::new(HashSet::new()),
            toast: None,
            toast_gen: 0,
            tell_not_opened,
            quit: None,
            global_menu_active: false,
            pending_open_menu: Rc::new(Cell::new(None)),
        }
    }

    pub(crate) fn on_quit(mut self, quit: Rc<dyn Fn()>) -> Self {
        self.quit = Some(quit);
        self
    }

    pub(crate) fn show_toast(&mut self, ask: ToastAsk) {
        self.toast_gen = self.toast_gen.wrapping_add(1);
        let timeout = if ask.action.is_some() {
            TOAST_ACTION
        } else {
            TOAST_PLAIN
        };
        self.toast = Some(ActiveToast {
            generation: self.toast_gen,
            text: ask.text,
            action: ask.action,
            timeout,
            above_modal: ask.above_modal,
        });
    }

    pub(crate) fn clear_toast(&mut self) -> bool {
        self.toast.take().is_some()
    }

    /// The app's own `shortcuts`, listed after those every window has;
    /// overridden per frame when [`Body::shortcuts`] is set.
    #[must_use]
    pub fn shortcuts(mut self, shortcuts: Vec<ShortcutSection>) -> Self {
        self.shortcuts = shortcuts;
        self
    }

    /// `cx` with this window's size and narrow state filled in.
    #[must_use]
    pub fn context(&self, cx: &crate::Context) -> crate::Context {
        let style = if !self.effective_state().active
            && let Some(unfocused) = &cx.unfocused_style
        {
            **unfocused
        } else {
            cx.style
        };
        crate::Context {
            style,
            unfocused_style: cx.unfocused_style.clone(),
            clock_24h: cx.clock_24h,
            window: Some(self.facts()),
            size_read: Cell::new(false),
        }
    }

    pub(crate) fn reset_size_read(&self) {
        self.size_read.set(false);
    }

    pub(crate) fn note_size_read(&self, read: bool) {
        if read {
            self.size_read.set(true);
        }
    }

    /// Whether the window is too narrow for a panel beside its page.
    #[must_use]
    pub fn narrow(&self) -> bool {
        self.width.is_some_and(|width| width < SPLIT_WIDTH)
    }

    pub(crate) fn set_fixed_size(&self, fixed: bool) {
        self.fixed_size.set(fixed);
    }

    pub(crate) fn geometry(&self) -> Option<WindowGeometry> {
        let (width, height) = self.width.zip(self.height)?;
        Some(WindowGeometry {
            width,
            height,
            scale: self.scale,
            state: self.effective_state(),
            output: self.output.clone(),
        })
    }

    pub(crate) fn facts(&self) -> crate::app::WindowFacts {
        self.bottom_clearance_read.set(false);
        let narrow = self.narrow();
        let info_docked = self.info_docks();
        let info_open = match self.info_controlled.get() {
            Some(open) => open,
            None if info_docked => !self.docked_info_hidden(),
            None => self.info_out,
        };
        let sidebar_open = match self.sidebar_controlled.get() {
            Some(open) => open,
            None if narrow => self.sidebar_out,
            None => !self.docked_sidebar_hidden(),
        };
        crate::app::WindowFacts {
            narrow,
            scale: self.scale,
            size: self.width.zip(self.height),
            state: self.effective_state(),
            output: self.output.clone(),
            sidebar_open,
            sidebar_floating: narrow,
            info_open,
            info_floating: !info_docked,
            bottom_clearance: self.bottom_clearance.get(),
            bottom_clearance_read: Some(Rc::clone(&self.bottom_clearance_read)),
        }
    }

    /// The main window, known by `key` among the component's surfaces and
    /// made as `options` say, showing `body` with the dialog shown over it.
    /// `close` is told as it is asked to close, by its button, Ctrl+W,
    /// Ctrl+Q or the compositor, unless `body` has another told then.
    #[cfg(test)]
    pub fn window<M: Clone + 'static>(
        &self,
        key: impl Hash,
        options: WindowOptions,
        body: Body<M>,
        told: impl Fn(AppWindowMessage) -> M + 'static,
        close: M,
        corner_scale: f32,
    ) -> Surface<M> {
        self.build_window(
            Key::of(key),
            options,
            body,
            Dispatch::Tell(Rc::new(told)),
            Sink::Tell(close),
            corner_scale,
        )
    }

    pub(crate) fn managed_window<M: Clone + 'static>(
        &self,
        key: Key,
        options: WindowOptions,
        body: Body<M>,
        run: Rc<dyn Fn(AppWindowMessage)>,
        close: Rc<dyn Fn()>,
        corner_scale: f32,
    ) -> Surface<M> {
        self.build_window(
            key,
            options,
            body,
            Dispatch::Run(run),
            Sink::Run(close),
            corner_scale,
        )
    }

    fn build_window<M: Clone + 'static>(
        &self,
        key: Key,
        mut options: WindowOptions,
        body: Body<M>,
        told: Dispatch<M>,
        close: Sink<M>,
        corner_scale: f32,
    ) -> Surface<M> {
        self.inset.set(window_inset(corner_scale));
        let previous_bottom_clearance = self.bottom_clearance.replace(0.0);
        let width = self.width.unwrap_or(options.size.0 as f32);
        let mut body = body;
        apply_body_window_options(&mut options, &mut body);
        self.fixed_size.set(options.is_fixed_size());
        self.update_predicted_no_maximize(options.max_size);
        self.record_body_shortcuts(
            body.default_shortcuts,
            body.shortcut_sections.take(),
            &body.shortcuts,
            std::mem::take(&mut body.documented_shortcuts),
        );
        collect_page_overlays(&mut body.page, &mut body.panel, &mut body.over);
        let close = body.close.take().map_or(close, Sink::Tell);
        let modal_open = self.shown.is_some() || body.over.iter().any(View::has_modal);
        let prepared_menu =
            self.prepare_menu_bar(&mut body, &options.title, &told, &close, modal_open);
        let (controlled_sidebar, sidebar_toggle, sidebar_away) = resolve_panel_controls(
            body.sidebar_open.take(),
            &told,
            AppWindowMessage::Sidebar,
            AppWindowMessage::SidebarAway,
        );
        let (controlled_info, info_toggle, info_away) = resolve_panel_controls(
            body.info_open.take(),
            &told,
            AppWindowMessage::Info,
            AppWindowMessage::InfoAway,
        );
        let rooms = self.record_panel_rooms(
            width,
            body.panel.as_ref(),
            PanelConfig {
                has_info: body.info.is_some(),
                sidebar_width: body.sidebar_width,
                info_width: body.info_width,
                sidebar_hidden_default: body.sidebar_hidden_default,
                controlled_sidebar,
                info_hidden_default: body.info_hidden_default,
                controlled_info,
            },
        );
        let chrome = self.build_chrome(
            &mut body,
            &rooms,
            (&told, &close),
            (&sidebar_toggle, sidebar_away, &info_toggle),
            prepared_menu.folded_menus,
            prepared_menu.folded_preferences,
            prepared_menu.folded_app_section,
            (prepared_menu.has_menu_bar, prepared_menu.active),
        );
        let shown = self.compose_body(
            &chrome,
            body.panel.take(),
            body.page.take(),
            body.info.take(),
            &rooms,
            info_away,
            body.sidebar_proportional,
        );
        let dialog = self.dialog(&told);
        let active_toast = self.active_toast(&told, body.toast_bottom);
        if self.bottom_clearance_read.get()
            && (self.bottom_clearance.get() - previous_bottom_clearance).abs() >= 0.5
            && let Dispatch::Run(run) = &told
        {
            run(AppWindowMessage::BottomClearanceChanged);
        }
        let toast_above_modal =
            body.toast_above_modal || self.toast.as_ref().is_some_and(|toast| toast.above_modal);
        let root = told.attach_sized(compose_window_overlays(
            shown,
            std::mem::take(&mut body.over),
            active_toast,
            toast_above_modal,
            dialog,
        ));
        let bindings = WindowBindings {
            shortcuts: std::mem::take(&mut body.shortcuts),
            default_shortcuts: body.default_shortcuts,
            sidebar_toggle,
            info_toggle,
            keys: body.keys.take(),
            global_menu_mnemonics: prepared_menu.mnemonics,
            global_menu_open_active: prepared_menu.open_active,
        };
        let root = self.attach_window_shortcuts(root, bindings, &told, &close);
        bind_window_surface(
            window_keyed(key, options, root)
                .with_app_menu(prepared_menu.surface)
                .with_app_menu_open(Rc::clone(&self.pending_open_menu)),
            close,
            told,
            body.taken_back.take(),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal window chrome constructor assembling resolved body parts"
    )]
    fn build_chrome<'a, M: Clone + 'static>(
        &'a self,
        body: &mut Body<M>,
        rooms: &Rooms,
        (told, close): (&Dispatch<M>, &Sink<M>),
        (sidebar_toggle, sidebar_away, info_toggle): (&Sink<M>, Sink<M>, &Sink<M>),
        folded_menus: Vec<crate::MenuItem<M>>,
        folded_preferences: Option<crate::MenuItem<M>>,
        folded_app_section: Vec<crate::MenuItem<M>>,
        (has_menu_bar, global_menu_active): (bool, bool),
    ) -> Chrome<'a, M> {
        Chrome {
            window: self,
            told: told.clone(),
            close: close.clone(),
            sidebar_toggle: sidebar_toggle.clone(),
            sidebar_away,
            info_toggle: info_toggle.clone(),
            menu: RefCell::new(std::mem::take(&mut body.menu)),
            menu_footer: RefCell::new(std::mem::take(&mut body.menu_footer)),
            folded_menu_bar: RefCell::new(folded_menus),
            folded_preferences: RefCell::new(folded_preferences),
            folded_app_section: RefCell::new(folded_app_section),
            has_menu_bar,
            global_menu_active,
            leading: RefCell::new(std::mem::take(&mut body.list_leading)),
            panel_title: RefCell::new(body.list_title.take()),
            sidebar_search: RefCell::new(body.sidebar_search.take()),
            actions: RefCell::new(std::mem::take(&mut body.actions)),
            end_on_info: rooms.right > 0.0,
            sidebars: self.sidebar_visibility(body.panel.as_ref(), rooms),
            info_label: body.info_label.take(),
            show_window_menu: body.window_menu,
        }
    }

    fn record_panel_rooms<M>(
        &self,
        width: f32,
        panel: Option<&Panel<M>>,
        config: PanelConfig,
    ) -> Rooms {
        self.has_sidebar
            .set(matches!(panel, Some(Panel::Sidebar(_))));
        self.has_list.set(matches!(panel, Some(Panel::List { .. })));
        self.has_info.set(config.has_info);
        self.sidebar_bounds.set(config.sidebar_width);
        self.info_bounds.set(config.info_width);
        self.sidebar_hidden_default
            .set(config.sidebar_hidden_default);
        self.sidebar_controlled.set(config.controlled_sidebar);
        self.info_hidden_default.set(config.info_hidden_default);
        self.info_controlled.set(config.controlled_info);
        self.rooms(
            width,
            config.sidebar_hidden_default,
            config.controlled_sidebar,
            config.info_hidden_default,
            config.controlled_info,
        )
    }

    fn sidebar_visibility<M>(
        &self,
        panel: Option<&Panel<M>>,
        rooms: &Rooms,
    ) -> (Option<bool>, Option<bool>) {
        let narrow = self.narrow();
        let leading = match panel {
            Some(Panel::Sidebar(_)) => Some(rooms.sidebar_shown),
            Some(Panel::List { .. }) if !narrow => Some(rooms.sidebar_shown),
            _ => None,
        };
        (leading, self.has_info.get().then_some(rooms.info_shown))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal window composition helper wiring resolved panel chrome"
    )]
    fn compose_body<M: Clone + 'static>(
        &self,
        chrome: &Chrome<'_, M>,
        panel: Option<Panel<M>>,
        page: Option<Page<M>>,
        info: Option<View<M>>,
        rooms: &Rooms,
        info_away: Sink<M>,
        sidebar_proportional: bool,
    ) -> View<M> {
        let narrow = self.narrow();
        let sidebar_out = rooms.sidebar_out;
        self.active_toolbar_keys.borrow_mut().clear();
        let main = match panel {
            None => {
                let page = page.unwrap_or_else(|| Page::new(empty()));
                let page_key = page.key;
                let view = chrome.page(page, true, None, true, false);
                crossfade_keyed_page(view, page_key, "page-stack")
            }
            Some(Panel::Sidebar(sidebar)) => {
                let page = page.unwrap_or_else(|| Page::new(empty()));
                chrome.with_sidebar(
                    sidebar,
                    page,
                    rooms.left,
                    narrow,
                    sidebar_out,
                    sidebar_proportional,
                )
            }
            Some(Panel::List { list, back }) => {
                chrome.with_list(list, page, back, narrow, rooms.left)
            }
            Some(Panel::Pages { pages, back }) => chrome.with_pages(pages, &back),
        };
        let main = main.key("main");
        let info_bounds = self.info_bounds_resolved();
        let (info_children, info_docked, info_shown) = match info {
            Some(info) => {
                let [shade, panel] = chrome.info_sidebar(
                    info,
                    rooms.info,
                    rooms.info_docked,
                    rooms.info_shown,
                    rooms.info_out,
                    info_away,
                );
                (
                    vec![main, shade, panel],
                    rooms.info_docked,
                    rooms.info_shown,
                )
            }
            None => (vec![main], false, false),
        };
        // The sidebars slide and fade as they are put away and come back,
        // the page widening and narrowing with them.
        let view = crate::view::side_panel(
            crate::tree::SidePanel::new(
                SIDEBAR_SHARE,
                info_bounds,
                state::MIN_SCRIM_GAP,
                false,
                info_docked,
                info_shown,
            ),
            info_children,
        )
        .transition_on_resize(
            SLIDE,
            (
                rooms.left > 0.0,
                sidebar_out,
                rooms.right > 0.0,
                rooms.info_out,
                self.inset().to_bits(),
            ),
        );
        self.prune_toolbar_maps();
        view
    }

    fn attach_window_shortcuts<M: Clone + 'static>(
        &self,
        root: View<M>,
        bindings: WindowBindings<M>,
        told: &Dispatch<M>,
        close: &Sink<M>,
    ) -> View<M> {
        let narrow = self.narrow();
        let root = bindings
            .shortcuts
            .into_iter()
            .fold(root, |root, (accelerator, message)| {
                root.shortcut(&accelerator, message)
            });
        let root = if bindings.default_shortcuts {
            let root = if self.app_overrides_shortcut("<Control>w") {
                root
            } else {
                close.clone().attach_shortcut(root, "<Control>w")
            };
            let root = if self.app_overrides_shortcut("<Control>q") {
                root
            } else if let Some(quit) = &self.quit {
                Sink::Run(Rc::clone(quit)).attach_shortcut(root, "<Control>q")
            } else {
                close.clone().attach_shortcut(root, "<Control>q")
            };
            if self.app_overrides_shortcut("<Control>question") {
                root
            } else {
                told.sink(AppWindowMessage::Shortcuts)
                    .attach_shortcut(root, "<Control>question")
            }
        } else {
            root
        };
        let root = if self.has_sidebar.get() || (self.has_list.get() && !narrow) {
            bindings.sidebar_toggle.attach_shortcut(root, SIDEBAR_KEY)
        } else {
            root
        };
        let root = if self.has_info.get() {
            bindings.info_toggle.attach_shortcut(root, INFO_KEY)
        } else {
            root
        };
        let allow_f10 = bindings.default_shortcuts && !self.app_overrides_shortcut("F10");
        let open_active = bindings.global_menu_open_active;
        let mnemonics = bindings.global_menu_mnemonics;
        let open_slot = Rc::clone(&self.pending_open_menu);
        match (bindings.keys, open_active) {
            (Some(keys), true) => root.on_key(move |keystroke| {
                if let Some(msg) = keys(keystroke) {
                    return Some(msg);
                }
                if let Some(top_id) =
                    menu_bar::match_global_menu_key(keystroke, allow_f10, &mnemonics)
                {
                    open_slot.set(Some(top_id));
                }
                None
            }),
            (Some(keys), false) => root.on_key(move |keystroke| keys(keystroke)),
            (None, true) => root.on_key(move |keystroke| {
                if let Some(top_id) =
                    menu_bar::match_global_menu_key(keystroke, allow_f10, &mnemonics)
                {
                    open_slot.set(Some(top_id));
                }
                None
            }),
            (None, false) => root,
        }
    }
}

fn apply_body_window_options<M>(options: &mut WindowOptions, body: &mut Body<M>) {
    if let Some(title) = body.window_title.take() {
        options.title = title;
    }
    if let Some(min_size) = body.window_min_size.take() {
        options.min_size = min_size;
    }
    if let Some(max_size) = body.window_max_size.take() {
        options.max_size = max_size;
    }
}

fn compose_window_overlays<M>(
    shown: View<M>,
    over: Vec<View<M>>,
    active_toast: Option<View<M>>,
    toast_above_modal: bool,
    dialog: Option<View<M>>,
) -> View<M> {
    let (modal_over, non_modal_over): (Vec<_>, Vec<_>) =
        over.into_iter().partition(View::has_modal);
    if toast_above_modal {
        crate::overlay![
            shown,
            ..non_modal_over,
            ..modal_over,
            ..active_toast,
            ..dialog
        ]
        .into()
    } else {
        crate::overlay![
            shown,
            ..non_modal_over,
            ..active_toast,
            ..modal_over,
            ..dialog
        ]
        .into()
    }
}

fn resolve_panel_controls<M: Clone + 'static>(
    controlled: Option<(bool, M)>,
    told: &Dispatch<M>,
    toggle: AppWindowMessage,
    away: AppWindowMessage,
) -> (Option<bool>, Sink<M>, Sink<M>) {
    match controlled {
        Some((open, on_toggle)) => (
            Some(open),
            Sink::Tell(on_toggle.clone()),
            Sink::Tell(on_toggle),
        ),
        None => (None, told.sink(toggle), told.sink(away)),
    }
}

fn collect_page_overlays<M>(
    page: &mut Option<Page<M>>,
    panel: &mut Option<Panel<M>>,
    over: &mut Vec<View<M>>,
) {
    let take_page_over = |page: &mut Page<M>| -> Vec<View<M>> {
        let mut taken = std::mem::take(&mut page.over);
        let scope = chrome::page_glass_scope(page.background);
        for view in &mut taken {
            if view.look.glass_scope.is_none() {
                view.look_mut().glass_scope = Some(scope);
            }
        }
        taken
    };
    if let Some(page) = page {
        over.splice(0..0, take_page_over(page));
    }
    if let Some(Panel::Pages { pages, .. }) = panel
        && let Some(top) = pages.last_mut()
    {
        over.splice(0..0, take_page_over(top));
    }
}
