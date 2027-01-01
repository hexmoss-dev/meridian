use std::rc::Rc;

use crate::{
    IntoView,
    menu::{MenuItem, TopMenu},
    shortcuts::ShortcutSection,
    surface::WindowState,
    view::{Keystroke, Length, Modifiers, View},
};

use super::{Page, ToolbarItem};

pub(super) enum Panel<M> {
    Sidebar(View<M>),
    List {
        list: View<M>,
        back: M,
    },
    Pages {
        pages: Vec<Page<M>>,
        back: Rc<dyn Fn(usize) -> M>,
    },
}

/// Logical dimensions, display scale factor, compositor state, and active
/// output reported by [`Body::on_window_change`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct WindowGeometry {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub state: WindowState,
    pub output: Option<crate::surface::Output>,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            scale: 1.0,
            state: WindowState::default(),
            output: None,
        }
    }
}

impl WindowGeometry {
    #[must_use]
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    #[must_use]
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    #[must_use]
    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    #[must_use]
    pub fn state(mut self, state: WindowState) -> Self {
        self.state = state;
        self
    }

    #[must_use]
    pub fn output(mut self, output: crate::surface::Output) -> Self {
        self.output = Some(output);
        self
    }
}

/// What an [`App`](crate::App) window shows: a single [`Page`]
/// ([`Body::page`]), a sidebar beside a page ([`Body::sidebar`]), an adaptive
/// master-detail split ([`Body::list`]), or a pushed page stack
/// ([`Body::pages`]), together with window-level menus, shortcuts, overlays,
/// and close/geometry hooks.
#[must_use]
pub struct Body<M> {
    pub(super) panel: Option<Panel<M>>,
    pub(super) page: Option<Page<M>>,
    pub(super) menu: Vec<Vec<MenuItem<M>>>,
    pub(super) menu_footer: Vec<MenuItem<M>>,
    pub(super) menu_bar: Option<Vec<TopMenu<M>>>,
    pub(super) app_menu_preferences: Option<MenuItem<M>>,
    pub(super) app_menu_section: Vec<MenuItem<M>>,
    pub(super) over: Vec<View<M>>,
    pub(super) list_leading: Vec<View<M>>,
    pub(super) list_title: Option<String>,
    pub(super) sidebar_search: Option<View<M>>,
    pub(super) actions: Vec<View<M>>,
    pub(super) keys: Option<Keys<M>>,
    pub(super) shortcuts: Vec<(String, M)>,
    pub(super) documented_shortcuts: Vec<(String, String, String)>,
    pub(super) shortcut_sections: Option<Vec<ShortcutSection>>,
    pub(super) info: Option<View<M>>,
    pub(super) info_label: Option<String>,
    pub(super) sidebar_width: Option<(f32, f32)>,
    pub(super) sidebar_proportional: bool,
    pub(super) info_width: Option<(f32, f32)>,
    pub(super) sidebar_hidden_default: bool,
    pub(super) sidebar_open: Option<(bool, M)>,
    pub(super) info_hidden_default: bool,
    pub(super) info_open: Option<(bool, M)>,
    pub(super) close: Option<M>,
    pub(super) taken_back: Option<TakenBack<M>>,
    pub(super) default_shortcuts: bool,
    pub(super) window_title: Option<String>,
    pub(super) window_min_size: Option<(u32, u32)>,
    pub(super) window_max_size: Option<(u32, u32)>,
    pub(super) window_menu: bool,
    pub(super) toast_bottom: Option<f32>,
    pub(super) toast_above_modal: bool,
    pub(crate) window_change: Option<Rc<dyn Fn(WindowGeometry) -> M>>,
}

pub(super) type Keys<M> = Rc<dyn Fn(&Keystroke) -> Option<M>>;

pub(super) type TakenBack<M> = Rc<dyn Fn(Modifiers) -> M>;

impl<M> Body<M> {
    fn empty_with(panel: Option<Panel<M>>, page: Option<Page<M>>) -> Self {
        Self {
            panel,
            page,
            menu: Vec::new(),
            menu_footer: Vec::new(),
            menu_bar: None,
            app_menu_preferences: None,
            app_menu_section: Vec::new(),
            over: Vec::new(),
            list_leading: Vec::new(),
            list_title: None,
            sidebar_search: None,
            actions: Vec::new(),
            keys: None,
            shortcuts: Vec::new(),
            documented_shortcuts: Vec::new(),
            shortcut_sections: None,
            info: None,
            info_label: None,
            sidebar_width: None,
            sidebar_proportional: false,
            info_width: None,
            sidebar_hidden_default: false,
            sidebar_open: None,
            info_hidden_default: false,
            info_open: None,
            close: None,
            taken_back: None,
            default_shortcuts: true,
            window_title: None,
            window_min_size: None,
            window_max_size: None,
            window_menu: true,
            toast_bottom: None,
            toast_above_modal: false,
            window_change: None,
        }
    }

    /// `page` alone.
    pub fn page(page: Page<M>) -> Self {
        Self::empty_with(None, Some(page))
    }

    /// `sidebar`, the app's areas, at the window's side, and `page` beside
    /// it.
    pub fn sidebar(sidebar: impl IntoView<M>, page: Page<M>) -> Self {
        Self::empty_with(Some(Panel::Sidebar(sidebar.into())), Some(page))
    }

    /// `pages` stacked one over another, the last on top, sliding horizontally
    /// on [`Spring::SMOOTH`](meridian_motion::Spring::SMOOTH) as pages are
    /// pushed and popped. Each pushed page gets a back button on its toolbar;
    /// clicking it, swiping back, Escape, or Alt+Left tells what `back` makes
    /// of how many pages remain.
    pub fn pages(
        pages: impl IntoIterator<Item = Page<M>>,
        back: impl Fn(usize) -> M + 'static,
    ) -> Self {
        Self::empty_with(
            Some(Panel::Pages {
                pages: pages.into_iter().collect(),
                back: Rc::new(back),
            }),
            None,
        )
    }

    /// `list` at the window's side, and `open`, what is open from it,
    /// beside it. On a narrow window the list is its first page, and what
    /// is open is pushed over it with a back button telling `back`.
    pub fn list(list: impl IntoView<M>, open: Option<Page<M>>, back: M) -> Self {
        Self::empty_with(
            Some(Panel::List {
                list: list.into(),
                back,
            }),
            open,
        )
    }

    /// Enables or disables the toolkit's built-in window shortcuts
    /// (`<Control>w`, `<Control>q`, `<Control>question`, `F10`).
    pub fn default_shortcuts(mut self, enabled: bool) -> Self {
        self.default_shortcuts = enabled;
        self
    }

    /// Overrides the Wayland window title (`xdg_toplevel::set_title`) for this
    /// window, replacing [`Program::name`](crate::Program::name) dynamically.
    pub fn window_title(mut self, title: impl Into<String>) -> Self {
        self.window_title = Some(title.into());
        self
    }

    /// Overrides the minimum window size (`xdg_toplevel::set_min_size`) for
    /// this window in logical pixels; `0` along an axis falls back to the
    /// view's minimum size.
    pub fn window_min_size(mut self, width: u32, height: u32) -> Self {
        self.window_min_size = Some((width, height));
        self
    }

    /// Overrides the maximum window size (`xdg_toplevel::set_max_size`) for
    /// this window in logical pixels; `0` along an axis leaves that axis
    /// unbounded.
    pub fn window_max_size(mut self, width: u32, height: u32) -> Self {
        self.window_max_size = Some((width, height));
        self
    }

    /// Controls whether the built-in window menu button (Shortcuts / About) is
    /// shown on this window (default `true`). When `false`, the button is
    /// omitted unless the page has its own menu items or overflowed actions.
    pub fn window_menu(mut self, show: bool) -> Self {
        self.window_menu = show;
        self
    }

    /// `info`, details of what the page shows, in a sidebar at the
    /// window's other side: docked beside the page while there is room,
    /// else floating over it from that edge once shown. F8 and Show Details
    /// in the window menu hide and show it.
    pub fn info(mut self, info: impl IntoView<M>) -> Self {
        self.info = Some(info.into());
        self
    }

    /// Overrides the window menu label for the trailing [`Self::info`] sidebar
    /// (defaulting to the localized `"Show Details"` / `"Hide Details"` labels).
    pub fn info_label(mut self, label: impl Into<String>) -> Self {
        self.info_label = Some(label.into());
        self
    }

    /// Minimum and maximum widths for the leading sidebar or list panel,
    /// clamped and rounded to whole pixels.
    pub fn sidebar_width(mut self, min: impl Into<Length>, max: impl Into<Length>) -> Self {
        let min = min.into().0;
        let max = max.into().0;
        self.sidebar_width = Some((min.min(max), max.max(min)));
        self
    }

    /// Sizes a [`Body::sidebar`] panel strictly proportionally to window width
    /// instead of fitting its content width, for sidebars with live-updating
    /// telemetry or sparklines.
    pub fn sidebar_proportional(mut self) -> Self {
        self.sidebar_proportional = true;
        self
    }

    /// Minimum and maximum widths for the trailing info sidebar, clamped and
    /// rounded to whole pixels.
    pub fn info_width(mut self, min: impl Into<Length>, max: impl Into<Length>) -> Self {
        let min = min.into().0;
        let max = max.into().0;
        self.info_width = Some((min.min(max), max.max(min)));
        self
    }

    /// Starts the leading sidebar or list panel hidden on wide windows until toggled.
    pub fn sidebar_hidden_by_default(mut self) -> Self {
        self.sidebar_hidden_default = true;
        self
    }

    /// Controls whether the leading sidebar or list panel is open; toggling it via
    /// the toolbar button, window menu, F9, or dismissing a floating sheet sends
    /// `on_toggle`.
    pub fn sidebar_open(mut self, open: bool, on_toggle: M) -> Self {
        self.sidebar_open = Some((open, on_toggle));
        self
    }

    /// Starts the trailing info sidebar hidden on wide windows until toggled.
    pub fn info_hidden_by_default(mut self) -> Self {
        self.info_hidden_default = true;
        self
    }

    /// Controls whether the trailing info sidebar is open; toggling it via
    /// the window menu, F8, or dismissing a floating sheet sends `on_toggle`.
    pub fn info_open(mut self, open: bool, on_toggle: M) -> Self {
        self.info_open = Some((open, on_toggle));
        self
    }

    /// `items` of the app's own in its window menu, under the page's and
    /// over Keyboard Shortcuts and About.
    pub fn menu(
        mut self,
        items: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
    ) -> Self {
        self.menu = items
            .into_iter()
            .map(|section| section.into_iter().collect())
            .collect();
        self
    }

    /// Trailing window-menu items placed in their own section after Keyboard
    /// Shortcuts and About (for example a custom Quit action).
    pub fn menu_footer(mut self, items: impl IntoIterator<Item = MenuItem<M>>) -> Self {
        self.menu_footer = items.into_iter().collect();
        self
    }

    /// Opts this window into publishing a structured menu bar to the desktop
    /// panel (`meridian-app-menu-v1`) with an automatically synthesized leading
    /// App menu. When no global menu host is active on the window's output (or
    /// on another compositor), these menus fold cleanly into submenus inside
    /// the in-window `⋯` window menu without altering toolbar layout.
    pub fn menu_bar(mut self, menus: impl IntoIterator<Item = TopMenu<M>>) -> Self {
        self.menu_bar = Some(menus.into_iter().collect());
        self
    }

    /// Configures the `Preferences` (or `Settings`) item placed inside the
    /// synthesized App menu when [`Self::menu_bar`] is set.
    pub fn app_menu_preferences(mut self, item: MenuItem<M>) -> Self {
        self.app_menu_preferences = Some(item);
        self
    }

    /// Adds an optional app-specific section inside the synthesized App menu
    /// (between Preferences/Keyboard Shortcuts and Quit) when [`Self::menu_bar`]
    /// is set.
    pub fn app_menu_section(mut self, items: impl IntoIterator<Item = MenuItem<M>>) -> Self {
        self.app_menu_section = items.into_iter().collect();
        self
    }

    /// `views` over all of the window, under the dialogs of the window's
    /// own: an alert, a dialog, a toast.
    pub fn over(mut self, views: impl IntoIterator<Item = impl IntoView<M>>) -> Self {
        self.over.extend(views.into_iter().map(Into::into));
        self
    }

    /// `item` on the panel's top row, after those before it; a button is flat
    /// unless it is suggested or destructive.
    pub fn action(mut self, item: impl ToolbarItem<M>) -> Self {
        self.actions.push(item.into_toolbar_item());
        self
    }

    /// `item` at the start of the panel's top row, after any leading window
    /// buttons; shown in both wide and narrow layouts.
    pub fn list_leading(mut self, item: impl ToolbarItem<M>) -> Self {
        self.list_leading.push(item.into_toolbar_item());
        self
    }

    /// Title shown centered on the panel's top row in both wide and narrow
    /// layouts.
    pub fn list_title(mut self, title: impl Into<String>) -> Self {
        self.list_title = Some(title.into());
        self
    }

    /// Pins `search` in a lifted capsule at the top of the leading sidebar or
    /// list panel, with sidebar items scrolling cleanly underneath it.
    pub fn sidebar_search(mut self, search: impl IntoView<M>) -> Self {
        self.sidebar_search = Some(search.into());
        self
    }

    /// `message` told by `accelerator` whatever the window shows, a page
    /// pushed over the list too.
    pub fn shortcut(mut self, accelerator: &str, message: M) -> Self {
        self.shortcuts.push((accelerator.to_owned(), message));
        self
    }

    /// Sets the shortcut sections shown in the window's Keyboard Shortcuts
    /// dialog, overriding startup sections passed to
    /// [`Program::shortcuts`](crate::Program::shortcuts). Passing an empty
    /// iterator clears startup sections while keeping bindings added with
    /// [`Self::shortcut_in`].
    pub fn shortcuts(mut self, sections: impl IntoIterator<Item = ShortcutSection>) -> Self {
        self.shortcut_sections = Some(sections.into_iter().collect());
        self
    }

    /// Registers `accelerator` to send `message` and documents it under
    /// `section` as `label` in the window's Keyboard Shortcuts dialog.
    /// Sections sharing a title (including `"General"`) are merged.
    pub fn shortcut_in(
        mut self,
        section: impl Into<String>,
        label: impl Into<String>,
        accelerator: &str,
        message: M,
    ) -> Self {
        let accel = accelerator.to_owned();
        self.documented_shortcuts
            .push((section.into(), label.into(), accel.clone()));
        self.shortcuts.push((accel, message));
        self
    }

    /// What `struck` makes of each key no view with the focus takes, as a
    /// keypad typing wherever the focus is.
    pub fn on_key(mut self, struck: impl Fn(&Keystroke) -> Option<M> + 'static) -> Self {
        self.keys = Some(Rc::new(struck));
        self
    }

    /// `message` told in place of closing as the window is asked to close,
    /// by its button, Ctrl+W, Ctrl+Q or the compositor: for an app that
    /// asks first whether to keep what is unsaved, and then closes with
    /// [`Sender::close`](crate::app::Sender::close).
    pub fn on_close(mut self, message: M) -> Self {
        self.close = Some(message);
        self
    }

    /// Has the window take every key, the compositor's shortcuts too, as
    /// while a shortcut is being recorded, and the app told what
    /// `taken_back` makes of the modifiers held as the compositor takes
    /// them back, which it does on a shortcut of its own.
    pub fn keeps_shortcuts(mut self, taken_back: impl Fn(Modifiers) -> M + 'static) -> Self {
        self.taken_back = Some(Rc::new(taken_back));
        self
    }

    /// Logical bottom margin for imperative toasts raised through
    /// [`Sender::toast`](crate::app::Sender::toast) or
    /// [`Sender::toast_action`](crate::app::Sender::toast_action), raising
    /// them above floating bottom bars or composers. Non-finite values keep
    /// the default clearance, and negative values clamp to zero.
    pub fn toast_bottom(mut self, bottom: impl Into<Length>) -> Self {
        let bottom = bottom.into().0;
        self.toast_bottom = bottom.is_finite().then(|| bottom.max(0.0));
        self
    }

    /// Layers imperative toasts above app `.modal()` overlays (such as a media
    /// lightbox or full-window call overlay) while keeping them beneath
    /// built-in About and Shortcuts dialogs.
    pub fn toast_above_modal(mut self, above: bool) -> Self {
        self.toast_above_modal = above;
        self
    }

    /// Tells the app whenever the window's logical size or compositor
    /// [`WindowState`] changes (for example to persist window dimensions and
    /// maximized state across sessions).
    pub fn on_window_change(mut self, changed: impl Fn(WindowGeometry) -> M + 'static) -> Self {
        self.window_change = Some(Rc::new(changed));
        self
    }

    /// Applies `apply` when `condition` is true, otherwise returns `self` unchanged.
    pub fn when(self, condition: bool, apply: impl FnOnce(Self) -> Self) -> Self {
        if condition { apply(self) } else { self }
    }

    /// Applies `apply` with the inner value when `value` is `Some`, otherwise
    /// returns `self` unchanged.
    pub fn when_some<T>(self, value: Option<T>, apply: impl FnOnce(Self, T) -> Self) -> Self {
        match value {
            Some(value) => apply(self, value),
            None => self,
        }
    }
}
