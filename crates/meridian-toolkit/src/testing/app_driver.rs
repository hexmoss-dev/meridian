use std::{
    ops::{Deref, DerefMut},
    time::Instant,
};

use super::{Driver, PATIENCE, ROOM};
use crate::{
    about::About,
    app_window::AppWindowMessage,
    sender::Sender,
    surface::WindowOptions,
    windowed::{App, Made, Windowed},
};

/// An app run inside a test in its main window, as [`Driver`] runs a
/// component: what it finds, presses and types into are in the window,
/// with the toolkit's own buttons and menu.
pub struct AppDriver<A: App>(pub(super) Driver<Windowed<A>>);

impl<A: App> AppDriver<A> {
    /// Runs the app `build` makes, given what tells it messages, in a
    /// main window 800 by 600.
    pub fn new(build: impl FnOnce(Sender<A::Message>) -> A) -> Self {
        Self::with_size(ROOM.0, ROOM.1, build)
    }

    /// Runs the app `build` makes in a main window sized `width` by `height`
    /// logical pixels.
    pub fn with_size(width: f32, height: f32, build: impl FnOnce(Sender<A::Message>) -> A) -> Self {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let made = Made {
            options: WindowOptions::default().size(width.round() as u32, height.round() as u32),
            about: About::default(),
            shortcuts: Vec::new(),
            keeps_running: false,
        };
        Self(Driver::with_size(width, height, |sender| {
            Windowed::new(&sender, None, made, build)
        }))
    }

    /// What `read` makes of the app as it is.
    pub fn with<R>(&self, read: impl FnOnce(&A) -> R) -> R {
        self.0.with(|windowed| read(windowed.app()))
    }

    /// Waits on the loop until `done`, settling as things come, as
    /// [`Driver::run_until`] does.
    ///
    /// # Panics
    ///
    /// Five seconds go by first.
    pub fn run_until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let until = Instant::now() + PATIENCE;
        loop {
            self.0.settle();
            if done(self) {
                return;
            }
            assert!(Instant::now() < until, "timed out waiting for {what}");
            self.0.wait();
        }
    }

    /// Tells the app `message`, and settles.
    pub fn send(&mut self, message: A::Message) {
        self.0.send(message);
    }

    /// Whether the app last asked for its main window to cover the screen,
    /// or to no longer; none when it never asked.
    pub fn fullscreen_asked(&self) -> Option<bool> {
        self.0.fullscreen_asked()
    }

    /// The links and files the app asked to open in an app it chose, each
    /// with that app's id, in order.
    pub fn opened_in(&self) -> &[(String, String)] {
        self.0.opened_in()
    }

    /// Tells the app's window that its compositor state changed, and settles.
    pub fn set_window_state(&mut self, state: crate::WindowState) {
        if let Some(laid) = self.0.surfaces.first_mut() {
            laid.window_state = state;
        }
        self.0
            .component
            .send_window_message(AppWindowMessage::State(state));
        self.0.settle();
    }

    /// Updates the main window's reported display scale factor and settles pending updates.
    pub fn set_scale(&mut self, scale: f32) {
        self.0
            .component
            .send_window_message(AppWindowMessage::Scale(scale));
        self.0.settle();
    }

    /// How many windows the app currently shows.
    pub fn window_count(&self) -> usize {
        self.0.surfaces.len()
    }

    /// Whether the app called [`Sender::quit`].
    pub fn quit_requested(&self) -> bool {
        self.0.quit_requested.get()
    }

    /// Title of the main window, if open.
    pub fn window_title(&self) -> Option<&str> {
        self.0
            .surfaces
            .first()
            .and_then(|surface| surface.title.as_deref())
    }

    /// Logical size of the main window, if open.
    pub fn window_size(&self) -> Option<(f32, f32)> {
        self.0.surfaces.first().map(|surface| surface.size)
    }

    /// Whether the app closed its window.
    pub fn closed(&self) -> bool {
        self.0.surfaces.is_empty()
    }
}

impl<A: App> Deref for AppDriver<A> {
    type Target = Driver<Windowed<A>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<A: App> DerefMut for AppDriver<A> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
