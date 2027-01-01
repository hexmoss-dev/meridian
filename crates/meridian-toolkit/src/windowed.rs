//! High-level application entry point: [`App`] describes a main window (and
//! optional [`ExtraWindow`] secondary windows) while the toolkit manages
//! window chrome, toolbars, sidebars, menus, shortcuts, about dialogs, and
//! toasts.
//!
//! ```no_run
//! use meridian_toolkit::prelude::*;
//!
//! #[derive(Default)]
//! struct Notes {
//!     inspector_open: bool,
//! }
//!
//! impl App for Notes {
//!     type Message = ();
//!
//!     fn update(&mut self, (): ()) {}
//!
//!     fn body(&self, _cx: &Context) -> Body<()> {
//!         Body::page(Page::new(label("Main document")).title("Notes"))
//!     }
//!
//!     fn windows(&self) -> Vec<ExtraWindow<()>> {
//!         if !self.inspector_open {
//!             return Vec::new();
//!         }
//!         vec![ExtraWindow::new("inspector", "Inspector", |_win_cx| {
//!             Body::page(Page::new(label("Details")).title("Inspector"))
//!         })]
//!     }
//! }
//! ```

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::Hash,
    rc::Rc,
};

use meridian_style::Choices;
use wayland_client::{Proxy, protocol::wl_surface::WlSurface};

use crate::{
    about::About,
    app::{Component, Context, Sender, Surface},
    app_window::{AppWindow, AppWindowMessage, Body, WindowGeometry},
    display::Display,
    portal,
    sender::ToastCommand,
    shortcuts::ShortcutSection,
    subscription::Subscription,
    surface::{WindowOptions, WindowState},
    view::Key,
};

type ExtraBody<M> = Box<dyn FnOnce(&Context) -> Body<M>>;

/// A secondary window opened alongside an app's main window, returned from
/// [`App::windows`].
#[must_use]
pub struct ExtraWindow<M> {
    pub(crate) key: Key,
    pub(crate) options: WindowOptions,
    pub(crate) body: ExtraBody<M>,
    pub(crate) window_menu: Option<bool>,
    pub(crate) parent_main: bool,
}

impl<M> ExtraWindow<M> {
    /// A secondary window known by `key`, titled `title`, whose `body` builder
    /// receives that secondary window's own [`Context`].
    ///
    /// By default it is parented to the main window (`xdg_toplevel::set_parent`)
    /// so auxiliary tool windows keep their own size without colliding with
    /// remembered app sizes. Call [`Self::independent`] for peer document windows.
    pub fn new(
        key: impl Hash,
        title: impl Into<String>,
        body: impl FnOnce(&Context) -> Body<M> + 'static,
    ) -> Self {
        Self {
            key: Key::of(key),
            options: WindowOptions {
                title: title.into(),
                ..WindowOptions::default()
            },
            body: Box::new(body),
            window_menu: None,
            parent_main: true,
        }
    }

    /// Initial window size in logical pixels.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.options.size = (width, height);
        self
    }

    /// Minimum window size in logical pixels.
    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.options.min_size = (width, height);
        self
    }

    /// Maximum window size in logical pixels; 0 along an axis leaves that axis
    /// unbounded.
    pub fn max_size(mut self, width: u32, height: u32) -> Self {
        self.options.max_size = (width, height);
        self
    }

    /// Controls whether the window can be resized interactively. When `false`,
    /// both `min_size` and `max_size` lock to the resolved size and maximizing
    /// is disabled.
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.options.resizable = resizable;
        self
    }

    /// Opens the window maximized when `maximized` is true.
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.options.maximized = maximized;
        self
    }

    /// Marks the window as modal when `modal` is true.
    pub fn modal(mut self, modal: bool) -> Self {
        self.options.modal = modal;
        self
    }

    /// Marks the window as an independent top-level peer instead of transient
    /// for the main window.
    pub fn independent(mut self) -> Self {
        self.parent_main = false;
        self
    }

    /// Controls whether the built-in window menu button (Shortcuts / About) is
    /// shown on this window.
    pub fn window_menu(mut self, show: bool) -> Self {
        self.window_menu = Some(show);
        self
    }

    /// Replaces the window's [`WindowOptions`].
    pub fn options(mut self, options: WindowOptions) -> Self {
        self.options = options;
        self
    }
}

/// An app showing a main window (and optional secondary windows), started by
/// [`Program::run`](crate::Program::run): what it keeps, how its messages
/// change that, and the body of its window described from it.
pub trait App: 'static {
    /// What its views tell it, as they are used.
    type Message: Clone + 'static;

    /// Applies `message` to update the application's state.
    fn update(&mut self, message: Self::Message);

    /// Applies `message` and reports whether [`Self::body`] needs to run again.
    /// Override to return `false` for no-op messages.
    fn update_changed(&mut self, message: Self::Message) -> bool {
        self.update(message);
        true
    }

    /// What its main window shows. `cx` tells the style and how the window
    /// is: whether it is narrow, suspended, and how big.
    fn body(&self, cx: &Context) -> Body<Self::Message>;

    /// Secondary windows open alongside the main window, each managed with
    /// full window chrome under its own key and receiving its own [`Context`]
    /// in [`ExtraWindow::new`].
    fn windows(&self) -> Vec<ExtraWindow<Self::Message>> {
        Vec::new()
    }

    /// The choices its style is made of, from the `session`'s.
    fn choices(&self, session: Choices) -> Choices {
        session
    }

    /// The work that keeps running for it as it is: what the toolkit
    /// starts, keeps and stops after each update.
    fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<Self::Message>> {
        Vec::new()
    }

    /// Whether its main window shows: false for a program that
    /// [keeps running](crate::Program::keeps_running) between uses, as one
    /// waiting for calls does, while it is not in use. Such an app hides
    /// its window by telling itself a message from
    /// [`Body::on_close`] in place of closing.
    fn shows(&self) -> bool {
        true
    }
}

enum ChromeEvent {
    Main(AppWindowMessage),
    Extra(Key, AppWindowMessage),
    CloseMain,
    CloseExtra(Key),
    Made(Key, WlSurface),
    Toast(ToastCommand),
}

pub(crate) struct Made {
    pub(crate) options: WindowOptions,
    pub(crate) about: About,
    pub(crate) shortcuts: Vec<ShortcutSection>,
    pub(crate) keeps_running: bool,
}

type OnWindowChange<M> = Rc<dyn Fn(WindowGeometry) -> M>;
type GeometryKey = (u32, u32, u32, WindowState, Option<crate::surface::Output>);

/// An app in its main window (and any secondary windows), run as a
/// component: what [`Program::show_on`](crate::Program::show_on) shows and
/// the test driver runs.
pub struct Windowed<A: App> {
    app: A,
    sender: Sender<A::Message>,
    window: AppWindow,
    extras: RefCell<HashMap<Key, AppWindow>>,
    closed_extras: RefCell<HashSet<Key>>,
    chrome_queue: Rc<RefCell<Vec<ChromeEvent>>>,
    wake: Rc<dyn Fn()>,
    display: Option<Display>,
    about: About,
    shortcuts: Vec<ShortcutSection>,
    options: WindowOptions,
    closed: bool,
    main_shown: Cell<bool>,
    portal_surfaces: RefCell<HashMap<Key, WlSurface>>,
    active_portal_key: Cell<Option<Key>>,
    window_change: RefCell<Option<OnWindowChange<A::Message>>>,
    reported_geometry: RefCell<Option<GeometryKey>>,
    extra_window_changes: RefCell<HashMap<Key, OnWindowChange<A::Message>>>,
    extra_reported_geometry: RefCell<HashMap<Key, GeometryKey>>,
}

impl<A: App> Windowed<A> {
    /// The app, as it is.
    pub fn app(&self) -> &A {
        &self.app
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn send_window_message(&self, message: AppWindowMessage) {
        self.chrome_queue
            .borrow_mut()
            .push(ChromeEvent::Main(message));
        (self.wake)();
    }

    /// Overrides the window's button layout for deterministic tests.
    #[cfg(feature = "testing")]
    pub fn set_button_layout(&self, layout: crate::ButtonLayout) {
        self.send_window_message(AppWindowMessage::Layout(layout));
    }

    /// Current reported size, state, and output of the main window.
    #[cfg(feature = "testing")]
    pub fn window_geometry(&self) -> Option<WindowGeometry> {
        self.window.geometry()
    }

    pub(crate) fn new(
        sender: &Sender<A::Message>,
        display: Option<&Display>,
        made: Made,
        build: impl FnOnce(Sender<A::Message>) -> A,
    ) -> Self {
        let chrome_queue: Rc<RefCell<Vec<ChromeEvent>>> = Rc::default();
        let waking = sender.clone();
        let wake: Rc<dyn Fn()> = Rc::new(move || waking.wake());

        let q = Rc::clone(&chrome_queue);
        let w = Rc::clone(&wake);
        sender.asks().close.replace(Some(Rc::new(move || {
            q.borrow_mut().push(ChromeEvent::CloseMain);
            w();
        })));

        let q = Rc::clone(&chrome_queue);
        let w = Rc::clone(&wake);
        let main_key = Key::of("main");
        sender.asks().close_window.replace(Some(Rc::new(move |key| {
            let event = if key == main_key {
                ChromeEvent::CloseMain
            } else {
                ChromeEvent::CloseExtra(key)
            };
            q.borrow_mut().push(event);
            w();
        })));

        let q = Rc::clone(&chrome_queue);
        let w = Rc::clone(&wake);
        sender.asks().not_opened.replace(Some(Rc::new(move |uri| {
            q.borrow_mut()
                .push(ChromeEvent::Main(AppWindowMessage::NotOpened(uri)));
            w();
        })));

        let q = Rc::clone(&chrome_queue);
        let w = Rc::clone(&wake);
        sender.asks().toast.replace(Some(Rc::new(move |ask| {
            q.borrow_mut().push(ChromeEvent::Toast(ask));
            w();
        })));

        let main_run = Self::dispatch_main(&chrome_queue, &wake);
        let mut window = AppWindow::on_run(display, made.about.clone(), &main_run)
            .shortcuts(made.shortcuts.clone());
        if made.keeps_running {
            let quitter = sender.clone();
            window = window.on_quit(Rc::new(move || quitter.quit()));
        }

        Self {
            app: build(sender.clone()),
            sender: sender.clone(),
            window,
            extras: RefCell::default(),
            closed_extras: RefCell::default(),
            chrome_queue,
            wake,
            display: display.cloned(),
            about: made.about,
            shortcuts: made.shortcuts,
            options: made.options,
            closed: false,
            main_shown: Cell::new(false),
            portal_surfaces: RefCell::default(),
            active_portal_key: Cell::new(None),
            window_change: RefCell::default(),
            reported_geometry: RefCell::new(None),
            extra_window_changes: RefCell::default(),
            extra_reported_geometry: RefCell::default(),
        }
    }

    fn next_geometry_message(&self) -> Option<A::Message> {
        let geometry = self.window.geometry()?;
        let key = (
            geometry.width.to_bits(),
            geometry.height.to_bits(),
            geometry.scale.to_bits(),
            geometry.state,
            geometry.output.clone(),
        );
        if self.reported_geometry.borrow().as_ref() == Some(&key) {
            return None;
        }
        let handler = self.window_change.borrow().clone()?;
        *self.reported_geometry.borrow_mut() = Some(key);
        Some(handler(geometry))
    }

    fn next_extra_geometry_message(&self, key: Key, win: &AppWindow) -> Option<A::Message> {
        let geometry = win.geometry()?;
        let geo_key = (
            geometry.width.to_bits(),
            geometry.height.to_bits(),
            geometry.scale.to_bits(),
            geometry.state,
            geometry.output.clone(),
        );
        if self.extra_reported_geometry.borrow().get(&key) == Some(&geo_key) {
            return None;
        }
        let handler = self.extra_window_changes.borrow().get(&key)?.clone();
        self.extra_reported_geometry
            .borrow_mut()
            .insert(key, geo_key);
        Some(handler(geometry))
    }

    fn set_portal_parent_for(&self, key: Key) {
        let surface = self
            .portal_surfaces
            .borrow()
            .get(&key)
            .filter(|surface| surface.is_alive())
            .cloned();
        if let (Some(surface), Some(display)) = (surface, self.display.clone()) {
            portal::over(move || display.export(&surface));
            self.active_portal_key.set(Some(key));
        }
    }

    fn clear_portal_parent_for(&self, key: Key, was_shown: bool) {
        self.portal_surfaces.borrow_mut().remove(&key);
        let was_active = self.active_portal_key.get() == Some(key);
        if !was_active && !was_shown {
            return;
        }
        let fallback = self
            .portal_surfaces
            .borrow()
            .iter()
            .find(|(_, surface)| surface.is_alive())
            .map(|(&other, _)| other);
        if let Some(other) = fallback {
            self.set_portal_parent_for(other);
        } else {
            self.active_portal_key.set(None);
            portal::over(|| None);
        }
    }

    fn clear_portal_parent(&self) {
        self.portal_surfaces.borrow_mut().clear();
        if self.main_shown.replace(false) || self.active_portal_key.replace(None).is_some() {
            portal::over(|| None);
        }
    }

    fn dispatch_main(
        queue: &Rc<RefCell<Vec<ChromeEvent>>>,
        wake: &Rc<dyn Fn()>,
    ) -> Rc<dyn Fn(AppWindowMessage)> {
        let queue = Rc::clone(queue);
        let wake = Rc::clone(wake);
        Rc::new(move |message| {
            queue.borrow_mut().push(ChromeEvent::Main(message));
            wake();
        })
    }

    fn dispatch_extra(
        queue: &Rc<RefCell<Vec<ChromeEvent>>>,
        wake: &Rc<dyn Fn()>,
        key: Key,
    ) -> Rc<dyn Fn(AppWindowMessage)> {
        let queue = Rc::clone(queue);
        let wake = Rc::clone(wake);
        Rc::new(move |message| {
            queue.borrow_mut().push(ChromeEvent::Extra(key, message));
            wake();
        })
    }

    fn prune_extra_windows(
        &self,
        active_keys: &HashSet<Key>,
        main_key: Key,
        extras: &mut HashMap<Key, AppWindow>,
    ) {
        self.closed_extras
            .borrow_mut()
            .retain(|key| active_keys.contains(key));
        extras.retain(|key, _| active_keys.contains(key));
        self.extra_window_changes
            .borrow_mut()
            .retain(|key, _| active_keys.contains(key));
        self.extra_reported_geometry
            .borrow_mut()
            .retain(|key, _| active_keys.contains(key));
        let stale_portal_keys: Vec<Key> = self
            .portal_surfaces
            .borrow()
            .keys()
            .copied()
            .filter(|key| *key != main_key && !active_keys.contains(key))
            .collect();
        for stale in stale_portal_keys {
            self.clear_portal_parent_for(stale, false);
        }
    }

    fn extra_window_hooks(&self, key: Key) -> (Rc<dyn Fn()>, impl Fn(WlSurface) + 'static) {
        let q_close = Rc::clone(&self.chrome_queue);
        let w_close = Rc::clone(&self.wake);
        let close_extra: Rc<dyn Fn()> = Rc::new(move || {
            q_close.borrow_mut().push(ChromeEvent::CloseExtra(key));
            w_close();
        });
        let q_made = Rc::clone(&self.chrome_queue);
        let w_made = Rc::clone(&self.wake);
        let on_made = move |surface| {
            q_made.borrow_mut().push(ChromeEvent::Made(key, surface));
            w_made();
        };
        (close_extra, on_made)
    }

    fn build_extra_window(
        &self,
        cx: &Context,
        main_key: Key,
        spec: ExtraWindow<A::Message>,
        extras: &mut HashMap<Key, AppWindow>,
    ) -> Option<Surface<A::Message>> {
        if self.closed_extras.borrow().contains(&spec.key) {
            return None;
        }
        let key = spec.key;
        let mut options = spec.options;
        if options.app_id.is_empty() {
            options.app_id.clone_from(&self.options.app_id);
        }
        if spec.parent_main && options.parent.is_none() && options.parent_window.is_none() {
            options.parent_window = Some(main_key);
        }
        let run = Self::dispatch_extra(&self.chrome_queue, &self.wake, key);
        let win = extras.entry(key).or_insert_with(|| {
            AppWindow::on_run(self.display.as_ref(), self.about.clone(), &run)
                .shortcuts(self.shortcuts.clone())
        });
        win.reset_size_read();
        win.set_fixed_size(options.is_fixed_size());
        let win_cx = win.context(cx);
        let mut body = (spec.body)(&win_cx);
        win.note_size_read(win_cx.size_read.get());
        if let Some(show_menu) = spec.window_menu {
            body = body.window_menu(show_menu);
        }
        self.sync_extra_window_change(key, win, body.window_change.take());
        let (close_extra, on_made) = self.extra_window_hooks(key);
        let mut surface = win
            .managed_window(
                key,
                options,
                body,
                run,
                close_extra,
                win_cx.style.corner_scale,
            )
            .on_made_run(on_made);
        if !win_cx.window_state().active
            && let Some(unfocused) = &cx.unfocused_style
        {
            surface = surface.with_style_override(Rc::clone(unfocused));
        }
        Some(surface)
    }

    fn sync_extra_window_change(
        &self,
        key: Key,
        win: &AppWindow,
        handler: Option<OnWindowChange<A::Message>>,
    ) {
        match handler {
            Some(handler) => {
                self.extra_window_changes.borrow_mut().insert(key, handler);
                if let Some(msg) = self.next_extra_geometry_message(key, win) {
                    self.sender.send(msg);
                }
            }
            None => {
                self.extra_window_changes.borrow_mut().remove(&key);
            }
        }
    }

    fn build_extra_windows(
        &self,
        cx: &Context,
        main_key: Key,
        surfaces: &mut Vec<Surface<A::Message>>,
    ) {
        let extra_specs = self.app.windows();
        let active_keys: HashSet<Key> = extra_specs.iter().map(|spec| spec.key).collect();
        let mut extras = self.extras.borrow_mut();
        self.prune_extra_windows(&active_keys, main_key, &mut extras);
        for spec in extra_specs {
            if let Some(surface) = self.build_extra_window(cx, main_key, spec, &mut extras) {
                surfaces.push(surface);
            }
        }
    }

    fn apply_toast_command(&mut self, main_key: Key, command: ToastCommand) -> bool {
        match command {
            ToastCommand::Show(ask) => match ask.target {
                None => {
                    self.window.show_toast(ask);
                    true
                }
                Some(key) if key == main_key => {
                    self.window.show_toast(ask);
                    true
                }
                Some(key) => {
                    if let Some(window) = self.extras.borrow_mut().get_mut(&key) {
                        window.show_toast(ask);
                        true
                    } else {
                        false
                    }
                }
            },
            ToastCommand::Clear(target) => match target {
                None => self.window.clear_toast(),
                Some(key) if key == main_key => self.window.clear_toast(),
                Some(key) => self
                    .extras
                    .borrow_mut()
                    .get_mut(&key)
                    .is_some_and(AppWindow::clear_toast),
            },
        }
    }
}

impl<A: App> Component for Windowed<A> {
    type Message = A::Message;

    fn update(&mut self, message: Self::Message) {
        self.app.update(message);
    }

    fn update_changed(&mut self, message: Self::Message) -> bool {
        self.app.update_changed(message)
    }

    fn poll_internal(&mut self) -> bool {
        let events = std::mem::take(&mut *self.chrome_queue.borrow_mut());
        if events.is_empty() {
            return false;
        }
        let mut changed = false;
        let mut main_event = false;
        let mut touched_extras = HashSet::new();
        let main_key = Key::of("main");
        for event in events {
            match event {
                ChromeEvent::Main(message) => {
                    let became_active =
                        matches!(message, AppWindowMessage::State(state) if state.active);
                    changed |= self.window.update_changed(message);
                    main_event = true;
                    if became_active {
                        self.set_portal_parent_for(main_key);
                    }
                }
                ChromeEvent::Extra(key, message) => {
                    let became_active =
                        matches!(message, AppWindowMessage::State(state) if state.active);
                    if let Some(window) = self.extras.borrow_mut().get_mut(&key) {
                        changed |= window.update_changed(message);
                        touched_extras.insert(key);
                    }
                    if became_active {
                        self.set_portal_parent_for(key);
                    }
                }
                ChromeEvent::CloseMain => {
                    self.closed = true;
                    let was_shown = self.main_shown.replace(false);
                    self.clear_portal_parent_for(main_key, was_shown);
                    changed = true;
                }
                ChromeEvent::CloseExtra(key) => {
                    self.closed_extras.borrow_mut().insert(key);
                    self.clear_portal_parent_for(key, false);
                    changed = true;
                }
                ChromeEvent::Made(key, surface) => {
                    let allowed = if key == main_key {
                        !self.closed && self.app.shows()
                    } else {
                        !self.closed_extras.borrow().contains(&key)
                    };
                    if allowed && surface.is_alive() {
                        self.portal_surfaces.borrow_mut().insert(key, surface);
                        if key == main_key {
                            self.main_shown.set(true);
                        }
                        if self.active_portal_key.get().is_none() || key == main_key {
                            self.set_portal_parent_for(key);
                        }
                    }
                }
                ChromeEvent::Toast(command) => {
                    changed |= self.apply_toast_command(main_key, command);
                }
            }
        }
        if main_event && let Some(msg) = self.next_geometry_message() {
            changed |= self.app.update_changed(msg);
        }
        let extra_msgs: Vec<A::Message> = {
            let extras = self.extras.borrow();
            touched_extras
                .into_iter()
                .filter_map(|key| {
                    extras
                        .get(&key)
                        .and_then(|win| self.next_extra_geometry_message(key, win))
                })
                .collect()
        };
        for msg in extra_msgs {
            changed |= self.app.update_changed(msg);
        }
        changed
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Self::Message>> {
        self.window.reset_size_read();
        self.window.set_fixed_size(self.options.is_fixed_size());
        let main_cx = self.window.context(cx);
        let main_key = Key::of("main");
        let mut surfaces = Vec::new();
        if !self.closed && self.app.shows() {
            self.main_shown.set(true);
            let mut body = self.app.body(&main_cx);
            *self.window_change.borrow_mut() = body.window_change.take();
            if let Some(msg) = self.next_geometry_message() {
                self.sender.send(msg);
            }
            let main_run = Self::dispatch_main(&self.chrome_queue, &self.wake);
            let q = Rc::clone(&self.chrome_queue);
            let w = Rc::clone(&self.wake);
            let close_main: Rc<dyn Fn()> = Rc::new(move || {
                q.borrow_mut().push(ChromeEvent::CloseMain);
                w();
            });
            let q = Rc::clone(&self.chrome_queue);
            let w = Rc::clone(&self.wake);
            let mut surface = self
                .window
                .managed_window(
                    main_key,
                    self.options.clone(),
                    body,
                    main_run,
                    close_main,
                    main_cx.style.corner_scale,
                )
                .on_made_run(move |surface| {
                    q.borrow_mut().push(ChromeEvent::Made(main_key, surface));
                    w();
                });
            if !main_cx.window_state().active
                && let Some(unfocused) = &cx.unfocused_style
            {
                surface = surface.with_style_override(Rc::clone(unfocused));
            }
            surfaces.push(surface);
        } else {
            let was_shown = self.main_shown.replace(false);
            self.clear_portal_parent_for(main_key, was_shown);
        }
        self.window.note_size_read(main_cx.size_read.get());
        self.build_extra_windows(cx, main_key, &mut surfaces);
        surfaces
    }

    fn choices(&self, session: Choices) -> Choices {
        Choices {
            app: true,
            ..self.app.choices(session)
        }
    }

    fn subscriptions(&self, cx: &Context) -> Vec<Subscription<Self::Message>> {
        let cx = self.window.context(cx);
        let subs = self.app.subscriptions(&cx);
        self.window.note_size_read(cx.size_read.get());
        subs
    }
}

impl<A: App> Drop for Windowed<A> {
    fn drop(&mut self) {
        self.clear_portal_parent();
    }
}

#[cfg(test)]
mod tests;
