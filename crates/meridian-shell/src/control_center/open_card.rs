//! Where the Control Center's card is while it is open, on its display, for
//! the dock to give way to it.

use std::cell::{Cell, RefCell};

use crate::wayland::Rect;

#[derive(Default)]
pub struct OpenCard {
    place: RefCell<Option<(String, Rect)>>,
    center_output: RefCell<Option<String>>,
    bar_menu_open: Cell<bool>,
    followers: RefCell<Vec<Box<dyn Fn()>>>,
}

impl OpenCard {
    /// `follower` is told each time the card moves, grows, opens or closes.
    pub fn follow(&self, follower: impl Fn() + 'static) {
        self.followers.borrow_mut().push(Box::new(follower));
    }

    /// The card is at `place` on the display of that name, or closed.
    pub fn set(&self, place: Option<(String, Rect)>) {
        if *self.place.borrow() == place {
            return;
        }
        self.place.replace(place);
        self.notify();
    }

    /// Marks which output currently hosts an open Control Center popup so the
    /// dock dodges only the visible card bounds and ignores the full-height
    /// dismiss frame.
    pub fn set_center_open(&self, output: Option<String>) {
        if *self.center_output.borrow() == output {
            return;
        }
        self.center_output.replace(output);
        self.notify();
    }

    /// Marks whether any top-bar popover or menu is open so top-edge hover
    /// triggers stay suppressed until it closes.
    pub fn set_bar_menu_open(&self, open: bool) {
        if self.bar_menu_open.replace(open) != open {
            self.notify();
        }
    }

    /// Whether any top-bar popover or menu is currently open.
    pub fn bar_menu_open(&self) -> bool {
        self.bar_menu_open.get()
    }

    /// Whether Control Center currently owns the panel popup on `output`.
    pub fn owned_by_center_on(&self, output: &str) -> bool {
        self.center_output.borrow().as_deref() == Some(output)
    }

    /// Whether the card, open on the display `output`, is over `rect` there.
    pub fn over(&self, output: &str, rect: &Rect) -> bool {
        self.place
            .borrow()
            .as_ref()
            .is_some_and(|(on, place)| on == output && place.intersects(rect))
    }

    fn notify(&self) {
        for follower in self.followers.borrow().iter() {
            follower();
        }
    }
}
