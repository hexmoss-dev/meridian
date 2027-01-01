//! What tells a running component messages, and asks the toolkit to act
//! on its views and for it.

use std::{
    cell::{Cell, RefCell},
    fmt,
    hash::Hash,
    os::fd::OwnedFd,
    path::Path,
    rc::{Rc, Weak},
    time::Duration,
};

use rustix::time::TimerfdTimerFlags;

use crate::{
    clipboard::{ClipboardFiles, ClipboardImage},
    display::Display,
    export::Exported,
    launch::LaunchError,
    view::Key,
};

/// Tells a running component messages, from timers, buses and whatever
/// else it follows, and asks the toolkit to act now: focus a view, bring
/// one into sight, open a link.
pub struct Sender<M> {
    deliver: Rc<dyn Fn(M)>,
    asks: Rc<Asks>,
}

impl<M> fmt::Debug for Sender<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

/// Thread-safe handle for sending messages back to a running component's main
/// loop from worker threads, created by [`Sender::remote`].
pub struct RemoteSender<M> {
    tx: async_channel::Sender<M>,
}

impl<M> Clone for RemoteSender<M> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl<M> fmt::Debug for RemoteSender<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteSender")
            .field("closed", &self.tx.is_closed())
            .finish()
    }
}

impl<M> RemoteSender<M> {
    /// Queues `message` for delivery on the main loop. Returns `false` if the
    /// receiving component or loop has stopped.
    pub fn send(&self, message: M) -> bool {
        self.tx.try_send(message).is_ok()
    }
}

impl<M> Clone for Sender<M> {
    fn clone(&self) -> Self {
        Self {
            deliver: Rc::clone(&self.deliver),
            asks: Rc::clone(&self.asks),
        }
    }
}

pub(crate) struct ToastAsk {
    pub(crate) target: Option<Key>,
    pub(crate) text: String,
    pub(crate) action: Option<(String, Rc<dyn Fn()>)>,
    pub(crate) above_modal: bool,
}

pub(crate) enum ToastCommand {
    Show(ToastAsk),
    Clear(Option<Key>),
}

pub(crate) type OnToast = Rc<dyn Fn(ToastCommand)>;
pub(crate) type OnCloseWindow = Rc<dyn Fn(Key)>;
pub(crate) type OnFullscreenWindow = Rc<dyn Fn(Key, bool)>;
pub(crate) type OnExportWindow = Rc<dyn Fn(Option<Key>, Box<dyn FnOnce(Option<Exported>)>)>;

#[derive(Default)]
pub(crate) struct ClipboardPresence {
    pub(crate) text: Cell<bool>,
    pub(crate) image: Cell<bool>,
    pub(crate) files: Cell<bool>,
}

pub(crate) struct Asks {
    pub(crate) commands: RefCell<Vec<Command>>,
    wake: Weak<dyn Wake>,
    pub(crate) close: RefCell<Option<Rc<dyn Fn()>>>,
    pub(crate) close_window: RefCell<Option<OnCloseWindow>>,
    pub(crate) fullscreen_window: RefCell<Option<OnFullscreenWindow>>,
    pub(crate) export_window: RefCell<Option<OnExportWindow>>,
    pub(crate) quit: RefCell<Option<Rc<dyn Fn()>>>,
    pub(crate) not_opened: RefCell<Option<NotOpened>>,
    pub(crate) toast: RefCell<Option<OnToast>>,
    pub(crate) display: RefCell<Option<Display>>,
    pub(crate) clipboard: ClipboardPresence,
    pub(crate) keep_in_background: Cell<Option<bool>>,
}

pub(crate) type NotOpened = Rc<dyn Fn(String)>;

pub(crate) enum Command {
    Focus(Key, bool),
    Reveal(Key, bool),
    Open(String),
    OpenIn(String, String),
    CarryWindow(Key),
    Fullscreen(bool),
    Resize(u32, u32),
    ResizeWindow(Key, u32, u32),
    LockPointer(Option<Key>),
    UnlockPointer(Option<Key>),
    Bell,
    Activate(String),
    ActivateWindow(Key, String),
    CopyText(String),
    CopyImage(ClipboardImage),
    ReadClipboardText(Box<dyn FnOnce(Option<String>)>),
    ReadClipboardImage(Box<dyn FnOnce(Option<ClipboardImage>)>),
    ReadClipboardFiles(Box<dyn FnOnce(Option<ClipboardFiles>)>),
}

pub(crate) trait Wake {
    fn wake(self: Rc<Self>);
}

impl<M: 'static> Sender<M> {
    pub(crate) fn new(inbox: Rc<RefCell<Vec<M>>>, wake: Weak<dyn Wake>) -> Self {
        let woken = Weak::clone(&wake);
        let deliver = Rc::new(move |message| {
            inbox.borrow_mut().push(message);
            if let Some(wake) = woken.upgrade() {
                wake.wake();
            }
        });
        Self {
            deliver,
            asks: Rc::new(Asks {
                commands: RefCell::default(),
                wake,
                close: RefCell::default(),
                close_window: RefCell::default(),
                fullscreen_window: RefCell::default(),
                export_window: RefCell::default(),
                quit: RefCell::default(),
                not_opened: RefCell::default(),
                toast: RefCell::default(),
                display: RefCell::default(),
                clipboard: ClipboardPresence::default(),
                keep_in_background: Cell::new(None),
            }),
        }
    }

    /// Creates a `Send + Sync` [`RemoteSender`] that delivers messages from
    /// background threads onto this component's main loop.
    #[must_use]
    pub fn remote(&self) -> RemoteSender<M>
    where
        M: Send,
    {
        let (tx, rx) = async_channel::unbounded();
        let sender = self.clone();
        meridian_loop::Task::start(async move {
            while let Ok(message) = rx.recv().await {
                sender.send(message);
            }
        })
        .detach();
        RemoteSender { tx }
    }

    /// What tells this component, as `told` makes them, the messages of a
    /// part of it that tells messages of its own.
    pub fn map<N: 'static>(&self, told: impl Fn(N) -> M + 'static) -> Sender<N> {
        let deliver = Rc::clone(&self.deliver);
        Sender {
            deliver: Rc::new(move |message| deliver(told(message))),
            asks: Rc::clone(&self.asks),
        }
    }
}

impl<M> Sender<M> {
    /// Tells the component `message`, then draws what it changed; nothing
    /// once it is no longer running.
    pub fn send(&self, message: M) {
        (self.deliver)(message);
    }

    /// Gives the keyboard's focus to the view keyed `key`, or to the first
    /// view in it that takes the focus, once the views are next described:
    /// an update can show a form and focus its first field. The first view
    /// keyed so on any of its surfaces takes it.
    pub fn focus(&self, key: impl Hash) {
        self.ask(Command::Focus(Key::of(key), false));
    }

    /// Gives the keyboard's focus to the field keyed `key` as
    /// [`Sender::focus`] does, placing the caret at the end without
    /// selecting existing text: for a field that takes on text typed while
    /// it did not have the focus, as a search field shown by typing.
    pub fn focus_typing(&self, key: impl Hash) {
        self.ask(Command::Focus(Key::of(key), true));
    }

    /// Has the window keyed `key`, shown since a view's drag told it was
    /// carried off the program's surfaces, go along with the drag under
    /// the pointer until it is let go of, where it stays
    /// ([`crate::WidgetInput::detaches`]). The drag's icon is hidden while
    /// it goes along.
    pub fn carry_window(&self, key: impl Hash) {
        self.ask(Command::CarryWindow(Key::of(key)));
    }

    /// Moves the scroll view the view keyed `key` is in to show that view
    /// from its start, once the views are next described.
    pub fn reveal(&self, key: impl Hash) {
        self.ask(Command::Reveal(Key::of(key), false));
    }

    /// Moves the scroll view the view keyed `key` is in to center that view
    /// inside its visible viewport, once the views are next described.
    pub fn reveal_centered(&self, key: impl Hash) {
        self.ask(Command::Reveal(Key::of(key), true));
    }

    /// Opens `uri` in the app that opens it by default, which is handed a
    /// token to come forward with by the input that asked for it. When
    /// nothing opens it, an app's main window tells so in a toast.
    pub fn open(&self, uri: impl Into<String>) {
        self.ask(Command::Open(uri.into()));
    }

    /// Opens `uri` in the app whose id is `app_id`, handed a token to come
    /// forward with as [`Sender::open`] hands one. When it is not there or
    /// does not start, an app's main window tells so in a toast.
    pub fn open_in(&self, app_id: impl Into<String>, uri: impl Into<String>) {
        self.ask(Command::OpenIn(app_id.into(), uri.into()));
    }

    /// Opens the file at `path` in the app that opens files of its kind.
    pub fn open_file(&self, path: impl AsRef<Path>) {
        self.open(meridian_desktop::exec::uri_of_path(path.as_ref()));
    }

    /// Closes an app's main window, which ends the program unless it keeps
    /// running: for an app that asked with [`Body::on_close`](crate::Body::on_close)
    /// to be told first. A component closes its surfaces by describing them
    /// no more.
    pub fn close(&self) {
        let close = self.asks.close.borrow().clone();
        if let Some(close) = close {
            close();
        } else {
            tracing::warn!("a component has no main window to close");
        }
    }

    /// Closes the secondary window keyed `key` (or the main window when
    /// `key` matches `"main"`).
    pub fn close_window(&self, key: impl Hash) {
        let close = self.asks.close_window.borrow().clone();
        if let Some(close) = close {
            close(Key::of(key));
        } else {
            tracing::warn!("a component has no app window to close");
        }
    }

    /// Exits the program cleanly, even when [`Program::keeps_running`](crate::Program::keeps_running)
    /// keeps the loop alive after windows close.
    pub fn quit(&self) {
        let quit = self.asks.quit.borrow().clone();
        if let Some(quit) = quit {
            quit();
        } else {
            meridian_loop::quit();
        }
    }

    /// Has the component's first window, an app's main window, cover its
    /// screen with nothing of the desktop's over it, or no longer. Whether
    /// it does is told as the window's state, which the compositor or the
    /// person may change again.
    pub fn fullscreen(&self, fullscreen: bool) {
        self.ask(Command::Fullscreen(fullscreen));
    }

    /// Sets fullscreen state on the window keyed `key`.
    pub fn fullscreen_window(&self, key: impl Hash, fullscreen: bool) {
        let handler = self.asks.fullscreen_window.borrow().clone();
        if let Some(handler) = handler {
            handler(Key::of(key), fullscreen);
        } else {
            tracing::warn!("a component has no window to make fullscreen");
        }
    }

    /// Exports the component's first visible window (an app's main window)
    /// via `xdg-foreign` and delivers what `on_export` makes of the
    /// [`Exported`] handle, or `None` when no window is open or the
    /// compositor does not support `xdg-foreign`.
    ///
    /// Keep the returned [`Exported`] alive while an external dialog or
    /// portal request uses its handle (XDG portals expect
    /// `format!("wayland:{}", exported.handle())`); dropping the last clone
    /// destroys the export.
    pub fn export_window(&self, on_export: impl FnOnce(Option<Exported>) -> M + 'static)
    where
        M: 'static,
    {
        self.request_export_window(None, on_export);
    }

    /// Exports the window keyed `key` (or `"main"` for an app's main window)
    /// via `xdg-foreign` and delivers what `on_export` makes of the
    /// [`Exported`] handle, or `None` when no matching window is open or the
    /// compositor does not support `xdg-foreign`.
    pub fn export_window_on(
        &self,
        key: impl Hash,
        on_export: impl FnOnce(Option<Exported>) -> M + 'static,
    ) where
        M: 'static,
    {
        self.request_export_window(Some(Key::of(key)), on_export);
    }

    fn request_export_window(
        &self,
        target: Option<Key>,
        on_export: impl FnOnce(Option<Exported>) -> M + 'static,
    ) where
        M: 'static,
    {
        let deliver = Rc::clone(&self.deliver);
        let handler = self.asks.export_window.borrow().clone();
        if let Some(handler) = handler {
            handler(
                target,
                Box::new(move |exported| deliver(on_export(exported))),
            );
        } else {
            deliver(on_export(None));
        }
    }

    /// Resizes the component's first window (an app's main window) to
    /// `width` by `height` logical pixels, clamped to its min and max
    /// constraints. Passing `0` on an axis fits that axis to the view's
    /// natural size. Ignored while maximized, fullscreen, tiled, or being
    /// interactively resized.
    pub fn resize(&self, width: u32, height: u32) {
        self.ask(Command::Resize(width, height));
    }

    /// Resizes the window keyed `key` to `width` by `height` logical pixels,
    /// clamped to its min and max constraints. Passing `0` on an axis fits
    /// that axis to the view's natural size. Ignored while maximized,
    /// fullscreen, tiled, or being interactively resized.
    pub fn resize_window(&self, key: impl Hash, width: u32, height: u32) {
        self.ask(Command::ResizeWindow(Key::of(key), width, height));
    }

    /// Updates whether secondary launches or `org.freedesktop.Application::Open`
    /// requests that forward files or URIs keep the running program in the
    /// background instead of presenting its window.
    pub fn set_keep_in_background(&self, keep: bool) {
        self.asks.keep_in_background.set(Some(keep));
    }

    /// Requests a pointer lock and relative pointer motion on the component's
    /// first visible window (an app's main window).
    ///
    /// Lock activation (`true`) and release (`false`) are delivered to widgets
    /// listening with [`WidgetInput::on_pointer_lock`](crate::WidgetInput::on_pointer_lock),
    /// and relative deltas to [`WidgetInput::on_relative_pointer_direct`](crate::WidgetInput::on_relative_pointer_direct)
    /// and [`WidgetInput::on_relative_pointer`](crate::WidgetInput::on_relative_pointer).
    /// Ignored when the compositor lacks pointer constraints or no pointer
    /// exists.
    pub fn lock_pointer(&self) {
        self.ask(Command::LockPointer(None));
    }

    /// Releases an active or pending pointer lock on the component's first
    /// visible window (an app's main window).
    pub fn unlock_pointer(&self) {
        self.ask(Command::UnlockPointer(None));
    }

    /// Requests a pointer lock and relative pointer motion on the window keyed
    /// `key` (or `"main"` for an app's main window).
    pub fn lock_pointer_on(&self, key: impl Hash) {
        self.ask(Command::LockPointer(Some(Key::of(key))));
    }

    /// Releases an active or pending pointer lock on the window keyed `key`
    /// (or `"main"` for an app's main window).
    pub fn unlock_pointer_on(&self, key: impl Hash) {
        self.ask(Command::UnlockPointer(Some(Key::of(key))));
    }

    /// Rings the compositor's system bell for the component's first visible window.
    pub fn bell(&self) {
        self.ask(Command::Bell);
    }

    /// Requests focus/activation for the component's first visible window using
    /// an `xdg_activation_v1` token.
    pub fn activate(&self, token: impl Into<String>) {
        self.ask(Command::Activate(token.into()));
    }

    /// Requests focus/activation for the window keyed `key` using an
    /// `xdg_activation_v1` token.
    pub fn activate_window(&self, key: impl Hash, token: impl Into<String>) {
        self.ask(Command::ActivateWindow(Key::of(key), token.into()));
    }

    /// Requests that the compositor raise and focus the component's first
    /// visible window without an external `xdg_activation_v1` token (for
    /// example in response to an MPRIS2 `Raise` call). Compositors grant focus
    /// when a recent shell interaction authorizes it and otherwise mark the
    /// window as needing attention.
    pub fn raise(&self) {
        self.ask(Command::Activate(String::new()));
    }

    /// Requests that the compositor raise and focus the window keyed `key`
    /// without an external `xdg_activation_v1` token.
    pub fn raise_window(&self, key: impl Hash) {
        self.ask(Command::ActivateWindow(Key::of(key), String::new()));
    }

    /// Copies `text` to the session clipboard.
    pub fn copy_text(&self, text: impl Into<String>) {
        self.ask(Command::CopyText(text.into()));
    }

    /// Copies encoded image `bytes` with MIME type `mime` (such as `"image/png"`)
    /// to the session clipboard.
    pub fn copy_image(&self, mime: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.ask(Command::CopyImage(ClipboardImage {
            mime: mime.into(),
            bytes: bytes.into(),
        }));
    }

    /// Copies file `uris` to the session clipboard, marked as `cut` or copied.
    pub fn copy_files(&self, uris: impl IntoIterator<Item = impl Into<String>>, cut: bool) {
        let display = self.asks.display.borrow().clone();
        if let Some(display) = display {
            display.copy_files(uris, cut);
        }
    }

    /// Creates a live [`FrameSink`](crate::FrameSink) bound to the running
    /// display (or a headless sink under `AppDriver`).
    /// Call [`FrameSink::pusher`](crate::FrameSink::pusher) to obtain a `Send`
    /// handle for pushing frames from background threads without rebuilding views.
    #[must_use]
    pub fn frame_sink(&self) -> crate::image::FrameSink {
        if let Some(display) = self.asks.display.borrow().as_ref() {
            display.frame_sink()
        } else {
            crate::image::FrameSink::headless()
        }
    }

    /// Whether the session clipboard currently offers plain text.
    #[must_use]
    pub fn has_clipboard_text(&self) -> bool {
        if let Some(display) = self.asks.display.borrow().as_ref() {
            display.has_clipboard_text()
        } else {
            self.asks.clipboard.text.get()
        }
    }

    /// Whether the session clipboard currently offers file URIs.
    #[must_use]
    pub fn has_clipboard_files(&self) -> bool {
        if let Some(display) = self.asks.display.borrow().as_ref() {
            display.has_clipboard_files()
        } else {
            self.asks.clipboard.files.get()
        }
    }

    /// Whether the session clipboard currently holds an image and no files, as
    /// a copied screenshot does.
    #[must_use]
    pub fn has_clipboard_image(&self) -> bool {
        if let Some(display) = self.asks.display.borrow().as_ref() {
            display.has_clipboard_image()
        } else {
            self.asks.clipboard.image.get() && !self.asks.clipboard.files.get()
        }
    }

    /// Reads plain text from the session clipboard and delivers what `on_read`
    /// makes of it.
    pub fn read_clipboard_text(&self, on_read: impl FnOnce(Option<String>) -> M + 'static)
    where
        M: 'static,
    {
        let deliver = Rc::clone(&self.deliver);
        self.ask(Command::ReadClipboardText(Box::new(move |text| {
            deliver(on_read(text));
        })));
    }

    /// Reads an image from the session clipboard and delivers what `on_read`
    /// makes of it.
    pub fn read_clipboard_image(&self, on_read: impl FnOnce(Option<ClipboardImage>) -> M + 'static)
    where
        M: 'static,
    {
        let deliver = Rc::clone(&self.deliver);
        self.ask(Command::ReadClipboardImage(Box::new(move |image| {
            deliver(on_read(image));
        })));
    }

    /// Reads file URIs from the session clipboard and delivers what `on_read`
    /// makes of it.
    pub fn read_clipboard_files(&self, on_read: impl FnOnce(Option<ClipboardFiles>) -> M + 'static)
    where
        M: 'static,
    {
        let deliver = Rc::clone(&self.deliver);
        self.ask(Command::ReadClipboardFiles(Box::new(move |files| {
            deliver(on_read(files));
        })));
    }

    /// Shows a brief toast over an app's window for four seconds (paused
    /// while hovered or suspended), replacing any toast currently shown.
    pub fn toast(&self, text: impl Into<String>) {
        self.push_plain_toast(None, text.into(), false);
    }

    /// Shows a brief toast over the secondary window keyed `key` (or the main
    /// window when `key` matches `"main"`).
    pub fn toast_on(&self, key: impl Hash, text: impl Into<String>) {
        self.push_plain_toast(Some(Key::of(key)), text.into(), false);
    }

    /// Shows a brief toast layered above app `.modal()` overlays (such as a
    /// media lightbox or modal call view), while staying beneath built-in
    /// About and Shortcuts dialogs.
    pub fn toast_above_modal(&self, text: impl Into<String>) {
        self.push_plain_toast(None, text.into(), true);
    }

    /// Shows a brief above-modal toast over the secondary window keyed `key`
    /// (or the main window when `key` matches `"main"`).
    pub fn toast_above_modal_on(&self, key: impl Hash, text: impl Into<String>) {
        self.push_plain_toast(Some(Key::of(key)), text.into(), true);
    }

    /// Shows a toast with a single action button for eight seconds (paused
    /// while hovered or suspended); pressing the action sends `message`.
    pub fn toast_action(&self, text: impl Into<String>, label: impl Into<String>, message: M)
    where
        M: Clone + 'static,
    {
        self.push_action_toast(None, text.into(), label.into(), message, false);
    }

    /// Shows an action toast over the secondary window keyed `key` (or the
    /// main window when `key` matches `"main"`).
    pub fn toast_action_on(
        &self,
        key: impl Hash,
        text: impl Into<String>,
        label: impl Into<String>,
        message: M,
    ) where
        M: Clone + 'static,
    {
        self.push_action_toast(
            Some(Key::of(key)),
            text.into(),
            label.into(),
            message,
            false,
        );
    }

    /// Shows an action toast layered above app `.modal()` overlays (such as a
    /// media lightbox or modal call view), while staying beneath built-in
    /// About and Shortcuts dialogs.
    pub fn toast_action_above_modal(
        &self,
        text: impl Into<String>,
        label: impl Into<String>,
        message: M,
    ) where
        M: Clone + 'static,
    {
        self.push_action_toast(None, text.into(), label.into(), message, true);
    }

    /// Shows an above-modal action toast over the secondary window keyed `key`
    /// (or the main window when `key` matches `"main"`).
    pub fn toast_action_above_modal_on(
        &self,
        key: impl Hash,
        text: impl Into<String>,
        label: impl Into<String>,
        message: M,
    ) where
        M: Clone + 'static,
    {
        self.push_action_toast(Some(Key::of(key)), text.into(), label.into(), message, true);
    }

    /// Dismisses any active toast on the main window immediately (for example
    /// on session transitions such as sign-out).
    pub fn clear_toast(&self) {
        self.send_toast(ToastCommand::Clear(None));
    }

    /// Dismisses any active toast on the secondary window keyed `key` (or the
    /// main window when `key` matches `"main"`).
    pub fn clear_toast_on(&self, key: impl Hash) {
        self.send_toast(ToastCommand::Clear(Some(Key::of(key))));
    }

    fn push_plain_toast(&self, target: Option<Key>, text: String, above_modal: bool) {
        self.send_toast(ToastCommand::Show(ToastAsk {
            target,
            text,
            action: None,
            above_modal,
        }));
    }

    fn push_action_toast(
        &self,
        target: Option<Key>,
        text: String,
        label: String,
        message: M,
        above_modal: bool,
    ) where
        M: Clone + 'static,
    {
        let deliver = Rc::clone(&self.deliver);
        let action: Rc<dyn Fn()> = Rc::new(move || deliver(message.clone()));
        self.send_toast(ToastCommand::Show(ToastAsk {
            target,
            text,
            action: Some((label, action)),
            above_modal,
        }));
    }

    fn send_toast(&self, command: ToastCommand) {
        let handler = self.asks.toast.borrow().clone();
        if let Some(handler) = handler {
            handler(command);
        } else {
            tracing::warn!("a component has no app window to show a toast on");
        }
    }

    pub(crate) fn wake(&self) {
        if let Some(wake) = self.asks.wake.upgrade() {
            wake.wake();
        }
    }

    pub(crate) fn asks(&self) -> &Asks {
        &self.asks
    }

    fn ask(&self, command: Command) {
        self.asks.commands.borrow_mut().push(command);
        if let Some(wake) = self.asks.wake.upgrade() {
            wake.wake();
        }
    }
}

impl Command {
    pub(crate) fn open(display: &Display, uri: &str, not_opened: Option<NotOpened>) {
        Self::told(display.open_uri(uri), uri, not_opened);
    }

    pub(crate) fn open_in(
        display: &Display,
        app_id: &str,
        uri: &str,
        not_opened: Option<NotOpened>,
    ) {
        Self::told(display.open_uri_in(app_id, uri), uri, not_opened);
    }

    fn told(
        opening: impl Future<Output = Result<(), LaunchError>> + 'static,
        uri: &str,
        not_opened: Option<NotOpened>,
    ) {
        let uri = uri.to_owned();
        meridian_loop::spawn(async move {
            if let Err(error) = opening.await {
                tracing::warn!("{uri} is not opened: {error}");
                if let Some(not_opened) = not_opened {
                    not_opened(uri);
                }
            }
        });
    }
}

impl<M: 'static> Sender<M> {
    /// Tells the component `message` after `delay`, unless the timer is
    /// dropped first.
    pub fn after(&self, delay: Duration, message: M) -> Timer {
        let sender = self.clone();
        Timer(TimerInner::One(meridian_loop::after(delay, move || {
            sender.send(message);
        })))
    }

    /// Tells the component `message` each time the wall clock turns a
    /// whole minute, and whenever the clock is set, until the timer is
    /// dropped. It keeps to the wall clock across a suspend, which a timer
    /// of [`Self::every`] does not count.
    pub fn each_minute(&self, message: M) -> Timer
    where
        M: Clone,
    {
        let clock = rustix::time::timerfd_create(
            rustix::time::TimerfdClockId::Realtime,
            rustix::time::TimerfdFlags::CLOEXEC | rustix::time::TimerfdFlags::NONBLOCK,
        )
        .and_then(|clock| arm_for_next_minute(&clock).map(|()| clock));
        let clock = match clock {
            Ok(clock) => clock,
            Err(error) => {
                tracing::warn!("no clock to wait for the minute on: {error}");
                return self.fallback_each_minute(message);
            }
        };
        let waited = match clock.try_clone() {
            Ok(waited) => waited,
            Err(error) => {
                tracing::warn!("no clock to wait for the minute on: {error}");
                return self.fallback_each_minute(message);
            }
        };
        let (sender, ticked) = (self.clone(), message.clone());
        let source = meridian_loop::readable(waited, move || {
            // Fails with ECANCELED when the clock was set instead.
            let _ = rustix::io::read(&clock, &mut [0; 8]);
            if let Err(error) = arm_for_next_minute(&clock) {
                tracing::warn!("the clock stops: {error}");
                return false;
            }
            sender.send(ticked.clone());
            true
        });
        match source {
            Ok(source) => Timer(TimerInner::One(source)),
            Err(error) => {
                tracing::warn!("no clock to wait for the minute on: {error}");
                self.fallback_each_minute(message)
            }
        }
    }

    fn fallback_each_minute(&self, message: M) -> Timer
    where
        M: Clone,
    {
        let slot: Rc<RefCell<Option<meridian_loop::Source>>> = Rc::default();
        schedule_minute_fallback(self.clone(), message, &slot);
        Timer(TimerInner::Slot(slot))
    }

    /// Tells the component `message` every `period`, until the timer is
    /// dropped.
    pub fn every(&self, period: Duration, message: M) -> Timer
    where
        M: Clone,
    {
        let sender = self.clone();
        Timer(TimerInner::One(meridian_loop::every(period, move || {
            sender.send(message.clone());
        })))
    }
}

impl<M: 'static> Sender<M> {
    /// Runs `work` on the thread's loop and tells the component what it
    /// comes to, unless the task is dropped first.
    pub fn spawn(&self, work: impl Future<Output = M> + 'static) -> Task {
        let sender = self.clone();
        meridian_loop::Task::start(async move {
            sender.send(work.await);
        })
    }

    /// Runs `work`, which blocks, on a thread of the pool and tells the
    /// component what it comes to, unless the task is dropped first: work
    /// a thread has started still runs to its end. A panic in `work` is
    /// logged and does not bring down the main loop.
    pub fn spawn_blocking(&self, work: impl FnOnce() -> M + Send + 'static) -> Task
    where
        M: Send,
    {
        let sender = self.clone();
        meridian_loop::Task::start(async move {
            if let Ok(message) = meridian_loop::off_thread(work).await {
                sender.send(message);
            }
        })
    }
}

/// Work telling its component what it comes to, stopped once dropped
/// unless let go of with [`Task::detach`].
pub use meridian_loop::Task;

fn arm_for_next_minute(clock: &OwnedFd) -> rustix::io::Result<()> {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Realtime);
    let next = rustix::time::Timespec {
        tv_sec: (now.tv_sec.div_euclid(60) + 1) * 60,
        tv_nsec: 0,
    };
    let at = rustix::time::Itimerspec {
        it_interval: rustix::time::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: next,
    };
    rustix::time::timerfd_settime(
        clock,
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        &at,
    )
    .map(drop)
}

fn delay_to_next_minute() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Realtime);
    let secs_into_minute = now.tv_sec.rem_euclid(60) as u64;
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0).min(999_999_999);
    let remaining_nanos = (60 - secs_into_minute) * 1_000_000_000 - nanos;
    Duration::from_nanos(remaining_nanos.max(1_000_000))
}

fn schedule_minute_fallback<M: Clone + 'static>(
    sender: Sender<M>,
    message: M,
    slot: &Rc<RefCell<Option<meridian_loop::Source>>>,
) {
    let weak = Rc::downgrade(slot);
    let source = meridian_loop::after(delay_to_next_minute(), move || {
        sender.send(message.clone());
        if let Some(slot) = weak.upgrade() {
            schedule_minute_fallback(sender, message, &slot);
        }
    });
    slot.replace(Some(source));
}

enum TimerInner {
    One(#[expect(dead_code, reason = "held for its drop")] meridian_loop::Source),
    Slot(
        #[expect(dead_code, reason = "held for its drop")]
        Rc<RefCell<Option<meridian_loop::Source>>>,
    ),
}

/// A message to tell later, or again and again, for as long as this is
/// kept.
#[must_use = "dropped, the timer is stopped"]
pub struct Timer(#[expect(dead_code, reason = "held for its drop")] TimerInner);

impl fmt::Debug for Timer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Timer").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
