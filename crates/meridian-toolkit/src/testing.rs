//! Driving an app or a component inside a test, with no compositor and no
//! GPU: its views are described, laid out and read as assistive
//! technologies read them, and pressed and typed into as they act on
//! them, so a test finds what it presses by its role and name or the text
//! it shows:
//!
//! ```
//! use meridian_toolkit::{prelude::*, testing::AppDriver};
//!
//! #[derive(Default)]
//! struct Counter {
//!     count: u32,
//! }
//!
//! impl App for Counter {
//!     type Message = ();
//!
//!     fn update(&mut self, (): ()) {
//!         self.count += 1;
//!     }
//!
//!     fn body(&self, _: &Context) -> Body<()> {
//!         Body::page(
//!             Page::new(col![
//!                 label(self.count.to_string()),
//!                 button("Add One").on_press(()),
//!             ])
//!             .title("Counter"),
//!         )
//!     }
//! }
//!
//! let mut counter = AppDriver::new(|_| Counter::default());
//! counter.press("Add One");
//! assert!(counter.shows("1"));
//! assert_eq!(counter.with(|counter| counter.count), 1);
//! ```
//!
//! The driver runs the thread's loop as it settles, so timers, tasks and
//! subscriptions run as they do in a program. Nothing is drawn: pictures
//! and glyphs are only measured.

mod actions;
mod app_driver;
mod input;
mod pointer_lock;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

pub use self::app_driver::AppDriver;
use self::input::sync_popover_focus;
use crate::{
    access,
    app::{Component, Context},
    clipboard::{ClipboardFiles, ClipboardImage},
    draw::{Ids, unseen},
    export::Exported,
    focus::Focus,
    input::Fingers,
    sender::{Command, Sender, Wake},
    subscription::Subscribed,
    tree::{Node, Place},
    view::Key,
};

/// How long [`Driver::run_until`] waits before the test fails.
const PATIENCE: Duration = Duration::from_secs(5);
const ROOM: (f32, f32) = (800.0, 600.0);
/// How many rounds of updates telling more a settling takes at most.
const ROUNDS: usize = 1000;
/// Header read cap used by the headless test driver to resolve file picture
/// dimensions for `aspect_fit` without full image decoding.
const PICTURE_HEADER_LIMIT: u64 = 64 * 1024;
/// Maximum post-allocate aspect-fit file picture sync rounds in tests.
const MAX_ASPECT_SYNC_PASSES: usize = 4;

type ExportAsk = (Option<Key>, Box<dyn FnOnce(Option<Exported>)>);

/// A component run inside a test.
pub struct Driver<C: Component> {
    looping: meridian_loop::Loop,
    component: C,
    inbox: Rc<RefCell<Vec<C::Message>>>,
    sender: Sender<C::Message>,
    _woken: Rc<Unwoken>,
    style: Style,
    clock_24h: bool,
    typesetter: Typesetter,
    default_size: (f32, f32),
    surfaces: Vec<Laid<C::Message>>,
    subscribed: Subscribed,
    described: bool,
    opened: Vec<String>,
    opened_in: Vec<(String, String)>,
    opens_nothing: bool,
    fullscreen: Option<bool>,
    activations: Vec<(Option<Key>, Option<String>)>,
    quit_requested: Rc<Cell<bool>>,
    clipboard_text: Option<String>,
    primary_text: Option<String>,
    clipboard_image: Option<ClipboardImage>,
    clipboard_files: Option<ClipboardFiles>,
    pending_exports: Rc<RefCell<Vec<ExportAsk>>>,
    export_enabled: bool,
    export_handles: HashMap<Key, String>,
    next_export_id: u64,
    pointer_lock_supported: bool,
    pointer_locked_surface: Option<Key>,
    relative_time_us: u64,
    handle_dirty: Rc<Cell<bool>>,
}

struct Laid<M> {
    key: Key,
    size: (f32, f32),
    title: Option<String>,
    window_options: Option<crate::surface::WindowOptions>,
    window_state: crate::surface::WindowState,
    app_menu: Option<crate::app::AppMenuSurface<M>>,
    app_menu_open: Option<Rc<Cell<Option<u32>>>>,
    root: Node<M>,
    ids: Ids,
    focus: Focus,
    fingers: Fingers,
    felt: Vec<crate::haptics::Haptic>,
    popover_focus: Option<(meridian_canvas::NodeId, Focus)>,
    text_actions: Rc<RefCell<Vec<(meridian_canvas::NodeId, crate::focus::TextAction)>>>,
}

/// Settling is what the driver does after each message, so nothing waits
/// to be woken.
struct Unwoken;

impl Wake for Unwoken {
    fn wake(self: Rc<Self>) {}
}

impl<C: Component + 'static> Driver<C> {
    /// Runs the component `build` makes, given what tells it messages,
    /// on a loop made for the thread, settled once described.
    ///
    /// # Panics
    ///
    /// The thread's loop cannot be made.
    pub fn new(build: impl FnOnce(Sender<C::Message>) -> C) -> Self {
        Self::with_size(ROOM.0, ROOM.1, build)
    }

    /// Runs the component `build` makes in surfaces defaulting to `width` by
    /// `height` logical pixels, settled once described.
    ///
    /// # Panics
    ///
    /// The thread's loop cannot be made.
    pub fn with_size(width: f32, height: f32, build: impl FnOnce(Sender<C::Message>) -> C) -> Self {
        let looping = meridian_loop::Loop::new().expect("a loop for the test");
        let inbox = Rc::new(RefCell::new(Vec::new()));
        let woken = Rc::new(Unwoken);
        let weak = Rc::downgrade(&woken);
        let sender = Sender::new(Rc::clone(&inbox), weak);
        let quit_requested = Rc::new(Cell::new(false));
        let quit_flag = Rc::clone(&quit_requested);
        sender.asks().quit.replace(Some(Rc::new(move || {
            quit_flag.set(true);
        })));
        let pending_exports: Rc<RefCell<Vec<ExportAsk>>> = Rc::default();
        let exports_queue = Rc::clone(&pending_exports);
        sender
            .asks()
            .export_window
            .replace(Some(Rc::new(move |target, done| {
                exports_queue.borrow_mut().push((target, done));
            })));
        let component = build(sender.clone());
        let style = Style::new(component.choices(Choices::default()));
        let mut driver = Self {
            looping,
            component,
            inbox,
            sender,
            _woken: woken,
            style,
            clock_24h: true,
            typesetter: Typesetter::default(),
            default_size: (width.max(1.0), height.max(1.0)),
            surfaces: Vec::new(),
            subscribed: Subscribed::new(),
            described: false,
            opened: Vec::new(),
            opened_in: Vec::new(),
            fullscreen: None,
            activations: Vec::new(),
            opens_nothing: false,
            quit_requested,
            clipboard_text: None,
            primary_text: None,
            clipboard_image: None,
            clipboard_files: None,
            pending_exports,
            export_enabled: true,
            export_handles: HashMap::new(),
            next_export_id: 0,
            pointer_lock_supported: true,
            pointer_locked_surface: None,
            relative_time_us: 0,
            handle_dirty: Rc::new(Cell::new(false)),
        };
        driver.settle();
        driver
    }

    /// Tells the component `message`, and settles.
    pub fn send(&mut self, message: C::Message) {
        self.inbox.borrow_mut().push(message);
        self.settle();
    }

    /// What `read` makes of the component as it is.
    pub fn with<R>(&self, read: impl FnOnce(&C) -> R) -> R {
        read(&self.component)
    }

    /// What tells the component messages.
    pub fn sender(&self) -> Sender<C::Message> {
        self.sender.clone()
    }

    /// Runs what is ready on the loop and tells the component what came
    /// of it, describing it again, until nothing more comes.
    ///
    /// # Panics
    ///
    /// Each update tells the component more, without end.
    pub fn settle(&mut self) {
        for _ in 0..ROUNDS {
            let _ = self.looping.settle();
            let messages = std::mem::take(&mut *self.inbox.borrow_mut());
            let mut changed = self.component.poll_internal();
            let had_messages = !messages.is_empty();
            for message in messages {
                changed |= self.component.update_changed(message);
            }
            changed |= self.component.poll_internal();
            if changed || !self.described {
                self.describe();
            } else if self.handle_dirty.replace(false) {
                for at in 0..self.surfaces.len() {
                    self.relayout(at);
                    let mut told = Vec::new();
                    self.surfaces[at].root.tell_laid_out(&mut told);
                    self.inbox.borrow_mut().extend(told);
                }
            } else if !self.drain_commands() && !had_messages {
                return;
            }
        }
        panic!("the component never settles: each of its updates tells it more");
    }

    /// Waits on the loop until `done`, settling as things come: for work
    /// the component runs on the loop or a thread.
    ///
    /// # Panics
    ///
    /// Five seconds go by first.
    pub fn run_until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let until = Instant::now() + PATIENCE;
        loop {
            self.settle();
            if done(self) {
                return;
            }
            assert!(Instant::now() < until, "timed out waiting for {what}");
            self.wait();
        }
    }

    fn wait(&mut self) {
        let _ = self.looping.turn(Some(Duration::from_millis(10)));
    }

    /// The links and files the component asked to open, in order.
    pub fn opened(&self) -> &[String] {
        &self.opened
    }

    /// The links and files the component asked to open in an app it
    /// chose, each with that app's id, in order.
    pub fn opened_in(&self) -> &[(String, String)] {
        &self.opened_in
    }

    /// How many times the component asked to raise or activate its main window.
    pub fn raised_count(&self) -> usize {
        self.activations
            .iter()
            .filter(|(target, _)| target.is_none())
            .count()
    }

    /// Whether the component asked to raise or activate the window keyed `key`.
    pub fn raised_window(&self, key: impl std::hash::Hash) -> bool {
        let wanted = Key::of(key);
        self.activations
            .iter()
            .any(|(target, _)| *target == Some(wanted))
    }

    /// Whether the component last asked for its window to cover the
    /// screen, or to no longer; none when it never asked.
    pub fn fullscreen_asked(&self) -> Option<bool> {
        self.fullscreen
    }

    /// Whether the component called [`Sender::quit`].
    pub fn quit_requested(&self) -> bool {
        self.quit_requested.get()
    }

    /// Last value passed to [`Sender::set_keep_in_background`], if any.
    pub fn keep_in_background(&self) -> Option<bool> {
        self.sender.asks().keep_in_background.get()
    }

    /// Current logical size of the surface keyed `key`, if open.
    pub fn surface_size(&self, key: impl std::hash::Hash) -> Option<(f32, f32)> {
        let wanted = Key::of(key);
        self.surfaces
            .iter()
            .find(|laid| laid.key == wanted)
            .map(|laid| laid.size)
    }

    /// Drawn line-number gutter `(fill, divider_rule)` rectangles of the
    /// visible [`CodeEditor`](crate::CodeEditor) keyed `key` (or inside a
    /// subtree keyed `key`), in surface coordinates.
    #[must_use]
    pub fn drawn_code_editor_gutter_of_key(
        &self,
        key: impl std::hash::Hash,
    ) -> Option<(meridian_canvas::Rect, meridian_canvas::Rect)> {
        let key = Key::of(key);
        self.surfaces.iter().find_map(|laid| {
            find_code_editor_gutter_of_key(&laid.root, crate::input::Frame::SURFACE, key, false)
        })
    }

    /// Opens none of what the component asks to open from here on, as a
    /// session with no app for it, so that what tells so can be tested.
    pub fn open_nothing(&mut self) {
        self.opens_nothing = true;
    }

    /// Controls whether [`Sender::export_window`] and [`Sender::export_window_on`]
    /// yield synthetic [`Exported`] handles (`true`, default) or `None`
    /// (`false`, simulating a compositor without `xdg-foreign`).
    pub fn set_export_enabled(&mut self, enabled: bool) {
        self.export_enabled = enabled;
    }

    /// Sets or clears a custom synthetic `xdg-foreign` handle returned when
    /// exporting the window keyed `key`.
    pub fn set_export_handle(
        &mut self,
        key: impl std::hash::Hash,
        handle: Option<impl Into<String>>,
    ) {
        let key = Key::of(key);
        match handle {
            Some(handle) => {
                self.export_handles.insert(key, handle.into());
            }
            None => {
                self.export_handles.remove(&key);
            }
        }
    }

    /// Returns the last text copied via [`Sender::copy_text`] or seeded via
    /// [`Self::set_clipboard_text`].
    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard_text.as_deref()
    }

    /// Seeds plain text on the test clipboard for [`Sender::read_clipboard_text`].
    pub fn set_clipboard_text(&mut self, text: Option<impl Into<String>>) {
        self.clipboard_text = text.map(Into::into);
        self.sync_clipboard_presence();
    }

    /// Returns the last text placed on the primary selection.
    pub fn primary_selection_text(&self) -> Option<&str> {
        self.primary_text.as_deref()
    }

    /// Seeds plain text on the primary selection for middle-click paste tests.
    pub fn set_primary_selection_text(&mut self, text: Option<impl Into<String>>) {
        self.primary_text = text.map(Into::into);
    }

    /// Returns the last image copied via [`Sender::copy_image`] or seeded via
    /// [`Self::set_clipboard_image`].
    pub fn clipboard_image(&self) -> Option<&ClipboardImage> {
        self.clipboard_image.as_ref()
    }

    /// Seeds an image on the test clipboard for [`Sender::read_clipboard_image`].
    pub fn set_clipboard_image(&mut self, image: Option<ClipboardImage>) {
        self.clipboard_image = image;
        self.sync_clipboard_presence();
    }

    /// Seeds file URIs on the test clipboard for [`Sender::read_clipboard_files`].
    pub fn set_clipboard_files(&mut self, files: Option<ClipboardFiles>) {
        self.clipboard_files = files;
        self.sync_clipboard_presence();
    }

    pub(super) fn sync_clipboard_presence(&self) {
        let presence = &self.sender.asks().clipboard;
        presence.text.set(self.clipboard_text.is_some());
        presence.image.set(self.clipboard_image.is_some());
        presence.files.set(self.clipboard_files.is_some());
    }

    fn apply_focus_pressed(&mut self, at: usize) -> bool {
        let style = self.style;
        let laid = &mut self.surfaces[at];
        let mut any = false;
        let touch_inline = laid.fingers.touch_active();
        crate::density::with_style(&style, || {
            for id in std::mem::take(&mut laid.fingers.pressed.opened) {
                any |= if touch_inline {
                    laid.root.open_popover_for_touch(id)
                } else {
                    laid.root.open_popover(id, false)
                };
            }
            for id in std::mem::take(&mut laid.focus.pressed.opened) {
                any |= laid.root.open_popover(id, true);
            }
            for menu in std::mem::take(&mut laid.focus.pressed.context_menus)
                .into_iter()
                .chain(std::mem::take(&mut laid.fingers.pressed.context_menus))
            {
                any |= if menu.builtin_text {
                    laid.root
                        .open_text_context_menu(menu, &laid.text_actions, Some(&style))
                } else {
                    laid.root.open_context_menu(menu)
                };
            }
        });
        for (id, page) in std::mem::take(&mut laid.fingers.pressed.switches)
            .into_iter()
            .chain(std::mem::take(&mut laid.focus.pressed.switches))
        {
            any |= laid.root.switch_stack(id, page);
        }
        for id in std::mem::take(&mut laid.focus.pressed.toggles_reveal) {
            any |= laid.root.toggle_reveal(id);
        }
        for id in std::mem::take(&mut laid.focus.pressed.toggles_expand) {
            any |= laid.root.toggle_expand(id);
        }
        any
    }

    fn relayout(&mut self, at: usize) {
        let laid = &mut self.surfaces[at];
        let (width, height) = laid.size;
        allocate_driver_surface(
            &mut laid.focus,
            &mut laid.root,
            Place {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            &mut self.typesetter,
        );
        unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
        layout_popovers(&mut laid.root, &mut self.typesetter, &mut laid.ids);
        laid.fingers.mark(&mut laid.root);
        let mut focus_told = Vec::new();
        laid.focus.tell(&mut laid.root, &mut focus_told);
        laid.focus.mark(&mut laid.root);
        unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
        let _ =
            laid.focus
                .sync_touch_layout(&mut laid.root, &mut self.typesetter, Some(&self.style));
        sync_popover_focus(laid, &mut focus_told);
        laid.root.tell_laid_out(&mut focus_told);
        self.inbox.borrow_mut().extend(focus_told);
    }

    /// Lays each surface out at `width` by `height`, as a window resized
    /// is, and settles.
    pub fn resize(&mut self, width: f32, height: f32) {
        self.default_size = (width.max(1.0), height.max(1.0));
        for laid in &mut self.surfaces {
            laid.size = self.default_size;
        }
        self.described = false;
        self.settle();
    }

    /// Sets whether the simulated session uses a 24-hour clock format, and
    /// settles.
    pub fn set_clock_24h(&mut self, clock_24h: bool) {
        self.clock_24h = clock_24h;
        self.described = false;
        self.settle();
    }

    #[cfg(test)]
    pub(crate) fn text_loupe(&self) -> Option<(f64, f64, f64)> {
        self.surfaces
            .first()
            .and_then(|laid| laid.focus.text_loupe())
    }

    #[cfg(test)]
    pub(crate) fn touch_handles(&self) -> &[crate::focus::VisibleHandle] {
        self.surfaces
            .first()
            .map_or(&[], |laid| laid.focus.touch_handles())
    }

    #[cfg(test)]
    pub(crate) fn touch_bar(&self) -> Option<&crate::focus::TouchBarLayout> {
        self.surfaces
            .first()
            .and_then(|laid| laid.focus.touch_bar())
    }

    #[cfg(test)]
    pub(crate) fn take_haptics(&mut self) -> Vec<crate::haptics::Haptic> {
        self.surfaces
            .first_mut()
            .map_or_else(Vec::new, |laid| std::mem::take(&mut laid.felt))
    }

    #[cfg(test)]
    pub(crate) fn primary_root(&self) -> &Node<C::Message> {
        &self.surfaces[0].root
    }

    #[cfg(test)]
    pub(crate) fn root_of(&self, key: Key) -> Option<&Node<C::Message>> {
        self.surfaces
            .iter()
            .find(|laid| laid.key == key)
            .map(|laid| &laid.root)
    }

    fn describe(&mut self) {
        self.described = true;
        let choices = self.component.choices(Choices::default());
        self.style = Style::new(choices);
        let cx = Context::of(&self.style)
            .with_unfocused_style(crate::app::unfocused_app_style(choices))
            .with_clock_24h(self.clock_24h);
        let surfaces = crate::density::with_style(&self.style, || self.component.view(&cx));
        let mut laid_out = Vec::with_capacity(surfaces.len());
        for surface in surfaces {
            let crate::app::LaidSurface {
                key,
                size,
                title,
                window_options,
                view,
                app_menu,
                app_menu_open,
            } = surface.laid_out(&self.style);
            let mut laid = if let Some(at) = self.surfaces.iter().position(|laid| laid.key == key) {
                let mut laid = self.surfaces.swap_remove(at);
                laid.title = title;
                laid.window_options = window_options;
                laid.app_menu = app_menu;
                laid.app_menu_open = app_menu_open;
                laid.root.update(view, &mut Vec::new());
                laid
            } else {
                let root = Node::new(view);
                let mut focus = Focus::default();
                focus.keyboard(true);
                Laid {
                    key,
                    size: size.unwrap_or(self.default_size),
                    title,
                    window_options,
                    window_state: crate::surface::WindowState::default(),
                    app_menu,
                    app_menu_open,
                    root,
                    ids: Ids::default(),
                    focus,
                    fingers: Fingers::default(),
                    felt: Vec::new(),
                    popover_focus: None,
                    text_actions: Rc::default(),
                }
            };
            let (width, height) = laid.size;
            laid.focus.set_touch_viewport(meridian_canvas::Rect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            });
            allocate_driver_surface(
                &mut laid.focus,
                &mut laid.root,
                Place {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
                &mut self.typesetter,
            );
            unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
            layout_popovers(&mut laid.root, &mut self.typesetter, &mut laid.ids);
            laid.fingers.mark(&mut laid.root);
            let mut told = Vec::new();
            laid.focus.tell(&mut laid.root, &mut told);
            laid.focus.mark(&mut laid.root);
            unseen(&mut laid.root, &mut self.typesetter, &mut laid.ids);
            laid.root.tell_laid_out(&mut told);
            let _ = laid.focus.sync_touch_layout(
                &mut laid.root,
                &mut self.typesetter,
                Some(&self.style),
            );
            sync_popover_focus(&mut laid, &mut told);
            laid.root.tell_laid_out(&mut told);
            let noop: Rc<dyn Fn()> = Rc::new(|| {});
            let dirty = Rc::clone(&self.handle_dirty);
            let on_widget: Rc<dyn Fn()> = Rc::new(move || dirty.set(true));
            access::bind_handles(&laid.root, &noop, &on_widget);
            self.inbox.borrow_mut().extend(told);
            laid_out.push(laid);
        }
        self.surfaces = laid_out;
        if let Some(locked_key) = self.pointer_locked_surface
            && !self.surfaces.iter().any(|laid| laid.key == locked_key)
        {
            self.pointer_locked_surface = None;
        }
        let listed = self.component.subscriptions(&cx);
        self.subscribed.follow(listed, &self.sender);
        self.drain_commands();
    }

    fn drain_commands(&mut self) -> bool {
        let commands = std::mem::take(&mut *self.sender.asks().commands.borrow_mut());
        let exports = std::mem::take(&mut *self.pending_exports.borrow_mut());
        if commands.is_empty() && exports.is_empty() {
            return false;
        }
        for command in commands {
            match command {
                Command::Focus(key, typing) => {
                    let mut focus_told = Vec::new();
                    for laid in &mut self.surfaces {
                        if laid.root.ask_focus_keyed(key, typing) {
                            laid.focus.tell(&mut laid.root, &mut focus_told);
                            laid.focus.mark(&mut laid.root);
                        }
                    }
                    self.inbox.borrow_mut().extend(focus_told);
                }
                Command::Reveal(key, centered) => {
                    for laid in &mut self.surfaces {
                        laid.root.reveal_keyed(key, centered);
                    }
                }
                Command::Open(uri) => {
                    let not_opened = self.sender.asks().not_opened.borrow().clone();
                    if let Some(not_opened) = not_opened.filter(|_| self.opens_nothing) {
                        not_opened(uri.clone());
                    }
                    self.opened.push(uri);
                }
                Command::OpenIn(app_id, uri) => {
                    let not_opened = self.sender.asks().not_opened.borrow().clone();
                    if let Some(not_opened) = not_opened.filter(|_| self.opens_nothing) {
                        not_opened(uri.clone());
                    }
                    self.opened_in.push((app_id, uri));
                }
                // Nothing is dragged off a driven app's views.
                Command::CarryWindow(_) | Command::Bell => {}
                Command::Activate(token) => self
                    .activations
                    .push((None, (!token.is_empty()).then_some(token))),
                Command::ActivateWindow(key, token) => self
                    .activations
                    .push((Some(key), (!token.is_empty()).then_some(token))),
                Command::Fullscreen(fullscreen) => self.fullscreen = Some(fullscreen),
                Command::Resize(width, height) => {
                    self.apply_driver_resize(None, width, height);
                }
                Command::ResizeWindow(key, width, height) => {
                    self.apply_driver_resize(Some(key), width, height);
                }
                Command::LockPointer(target) => {
                    self.apply_driver_pointer_lock(target);
                }
                Command::UnlockPointer(target) => {
                    self.apply_driver_pointer_unlock(target);
                }
                Command::CopyText(text) => {
                    self.clipboard_text = Some(text);
                    self.sync_clipboard_presence();
                }
                Command::CopyImage(image) => {
                    self.clipboard_image = Some(image);
                    self.sync_clipboard_presence();
                }
                Command::ReadClipboardText(done) => done(self.clipboard_text.clone()),
                Command::ReadClipboardImage(done) => done(self.clipboard_image.clone()),
                Command::ReadClipboardFiles(done) => done(self.clipboard_files.clone()),
            }
        }
        for (target, done) in exports {
            let exported = self.resolve_driver_export(target);
            done(exported);
        }
        true
    }

    fn resolve_driver_export(&mut self, target: Option<Key>) -> Option<Exported> {
        if !self.export_enabled {
            return None;
        }
        let laid = self.surfaces.iter().find(|laid| {
            laid.window_options.is_some() && target.is_none_or(|key| laid.key == key)
        })?;
        let handle = if let Some(custom) = self.export_handles.get(&laid.key) {
            custom.clone()
        } else {
            self.next_export_id += 1;
            format!("headless-export-{}", self.next_export_id)
        };
        Some(Exported::synthetic(handle))
    }

    fn apply_driver_resize(&mut self, target: Option<Key>, width: u32, height: u32) {
        let Some(at) = self.surfaces.iter().position(|laid| {
            laid.window_options.is_some() && target.is_none_or(|key| laid.key == key)
        }) else {
            return;
        };
        let laid = &mut self.surfaces[at];
        if laid.window_state.maximized || laid.window_state.fullscreen || laid.window_state.tiled {
            return;
        }
        let Some(options) = laid.window_options.as_ref() else {
            return;
        };
        let (least, _) = crate::app::limits_with_request(
            options,
            Some((width, height)),
            &mut laid.root,
            &mut self.typesetter,
        );
        let resolved = crate::app::chosen_for_size(
            (width, height),
            options.max_size,
            least,
            &mut laid.root,
            &mut self.typesetter,
        );
        laid.size = (resolved.0 as f32, resolved.1 as f32);
        self.relayout(at);
    }
}

fn allocate_driver_surface<M>(
    focus: &mut Focus,
    root: &mut Node<M>,
    place: Place,
    typesetter: &mut Typesetter,
) {
    let _ = sync_driver_picture_aspect(root);
    focus.allocate(root, place, typesetter);
    for _ in 0..MAX_ASPECT_SYNC_PASSES {
        if !sync_driver_picture_aspect(root) {
            break;
        }
        focus.allocate(root, place, typesetter);
    }
}

fn sync_driver_picture_aspect<M>(root: &mut Node<M>) -> bool {
    if !root.holds.live_aspect {
        return false;
    }
    root.sync_picture_aspect(&mut |path, _, _| read_picture_dimensions(path))
}

fn read_picture_dimensions(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read as _;

    let file = std::fs::File::open(path).ok()?;
    let mut header = Vec::new();
    file.take(PICTURE_HEADER_LIMIT)
        .read_to_end(&mut header)
        .ok()?;
    meridian_picture::dimensions(&header)
}

fn layout_popovers<M>(node: &mut Node<M>, typesetter: &mut Typesetter, ids: &mut Ids) {
    if let Some(popover) = &mut node.popover {
        let _ = sync_driver_picture_aspect(&mut popover.root);
        for pass in 0..=MAX_ASPECT_SYNC_PASSES {
            let width = popover
                .root
                .measure(crate::view::Axis::Across, None, typesetter)
                .1
                .max(1.0);
            let height = popover
                .root
                .measure(crate::view::Axis::Down, Some(width), typesetter)
                .1
                .max(1.0);
            popover.root.allocate_root(
                Place {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
                typesetter,
            );
            if pass == MAX_ASPECT_SYNC_PASSES || !sync_driver_picture_aspect(&mut popover.root) {
                break;
            }
        }
        unseen(&mut popover.root, typesetter, ids);
        layout_popovers(&mut popover.root, typesetter, ids);
    }
    for child in &mut node.children {
        layout_popovers(child, typesetter, ids);
    }
}

fn find_code_editor_gutter_of_key<M>(
    node: &Node<M>,
    frame: crate::input::Frame,
    key: Key,
    in_keyed: bool,
) -> Option<(meridian_canvas::Rect, meridian_canvas::Rect)> {
    let here = frame.of(node);
    let matched = in_keyed || node.key == Some(key);
    if matched
        && let Some(editor) = node.sent.code_editor.as_deref()
        && let Some((fill, rule)) = editor.gutter_rects()
    {
        let translate = |mut rect: meridian_canvas::Rect| {
            rect.x = here.x + rect.x * here.scale;
            rect.y = here.y + rect.y * here.scale;
            rect.width *= here.scale;
            rect.height *= here.scale;
            rect
        };
        return Some((translate(fill), translate(rule)));
    }
    for (index, child) in node.children.iter().enumerate() {
        if !node.shown.shows(child) {
            continue;
        }
        if let Some(found) =
            find_code_editor_gutter_of_key(child, here.within_child(node, index), key, matched)
        {
            return Some(found);
        }
    }
    node.popover.as_ref().and_then(|popover| {
        find_code_editor_gutter_of_key(&popover.root, crate::input::Frame::SURFACE, key, matched)
    })
}

#[cfg(test)]
mod tests;
