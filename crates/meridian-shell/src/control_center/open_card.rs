//! Where the Control Center's card is while it is open, on its display, for
//! the dock to give way to it.

use std::cell::{Cell, RefCell};

use crate::wayland::Rect;

#[derive(Default)]
pub struct OpenCard {
    place: RefCell<Option<(String, Rect)>>,
    center_output: RefCell<Option<String>>,
    /// The last popup rect reported while Control Center or Notification Center
    /// owned the top-bar popup. Retained across `close_bar_card` until the
    /// compositor unmaps or replaces that popup so the dock does not dodge the
    /// closing card's transparent dismiss frame during the Wayland roundtrip.
    retiring_popup: RefCell<Option<(String, Rect)>>,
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
        if output.is_some() {
            self.retiring_popup.replace(None);
        }
        self.center_output.replace(output);
        self.notify();
    }

    /// Closes an open top-bar menu or center card in one notification, keeping
    /// the center's active popup rect deferred until the compositor clears or
    /// replaces it.
    pub fn close_bar_card(&self, active_popup: Option<Rect>) {
        let mut changed = false;
        let closed_center = self.center_output.borrow_mut().take();
        if let Some(output) = closed_center {
            changed = true;
            self.retiring_popup
                .replace(active_popup.map(|rect| (output, rect)));
        }
        if self.place.borrow_mut().take().is_some() {
            changed = true;
        }
        if self.bar_menu_open.replace(false) {
            changed = true;
        }
        if changed {
            self.notify();
        }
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

    /// Whether `popup` on `output` belongs to an open or still-unmapping
    /// Control Center / Notification Center frame and should defer to card
    /// bounds instead of triggering popup dodge.
    pub fn defers_popup_on(&self, output: &str, popup: Option<Rect>) -> bool {
        if self.owned_by_center_on(output) {
            return true;
        }
        let mut retiring = self.retiring_popup.borrow_mut();
        if let Some((retiring_output, retiring_rect)) = retiring.as_ref()
            && retiring_output == output
        {
            if popup == Some(*retiring_rect) {
                return true;
            }
            *retiring = None;
        }
        false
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
