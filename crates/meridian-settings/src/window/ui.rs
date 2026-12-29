//! Transient UI state shared across Settings pages (open combo popover,
//! draft fields, active slider drags, expanded rows, hardware probes, and
//! availability) plus bottom-of-window toast notifications.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use meridian_modem::Modem;
use meridian_pages::Availability;
use meridian_toolkit::{Display, surface::Output};

use super::Message;

const DIALOG_HEADER: f32 = 47.0;
const DIALOG_CLEAR: f32 = 20.0;
const DIALOG_CLEAR_FROM: f32 = 680.0;
const DIALOG_CLEAR_GROWTH: f32 = 25.0 / 220.0;

/// What is shown for a moment over the pages, which only one at a time
/// is: a combo row's menu, by the row's id.
pub struct Ui {
    pub(super) open: Option<String>,
    pub(super) drafts: HashMap<String, String>,
    pub(super) editing: Option<String>,
    pub(super) sliding: Option<(&'static str, f64)>,
    pub(super) expanded: HashSet<String>,
    pub(super) outputs: Rc<[Output]>,
    pub(super) modems: Rc<[Modem]>,
    pub(super) height: Cell<f32>,
    pub(super) display: Option<Display>,
    pub(super) motor: bool,
    pub(super) availability: Availability,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            open: None,
            drafts: HashMap::new(),
            editing: None,
            sliding: None,
            expanded: HashSet::new(),
            outputs: Rc::from([]),
            modems: Rc::from([]),
            height: Cell::new(0.0),
            display: None,
            motor: false,
            availability: Availability::all(),
        }
    }
}

impl Ui {
    pub fn availability(&self) -> Availability {
        self.availability
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.as_deref() == Some(id)
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    /// How tall a dialog's content grows at most, filling the window
    /// but for room around it.
    pub fn dialog_room(&self) -> f32 {
        let height = self.height.get();
        let clear = DIALOG_CLEAR + (height - DIALOG_CLEAR_FROM).max(0.0) * DIALOG_CLEAR_GROWTH;
        (height - DIALOG_HEADER - 2.0 * clear).max(DIALOG_HEADER)
    }

    /// The connection images are handed to the compositor on.
    pub fn display(&self) -> Option<&Display> {
        self.display.as_ref()
    }

    /// The displays there are.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Whether the device has a vibration motor.
    pub fn motor(&self) -> bool {
        self.motor
    }

    /// The mobile modems `ModemManager` tells of.
    pub fn modems(&self) -> &[Modem] {
        &self.modems
    }

    pub fn draft(&self, id: &str) -> Option<&str> {
        self.drafts.get(id).map(String::as_str)
    }

    /// Where the slider over the number `key` is held, while it is.
    pub fn sliding(&self, key: &str) -> Option<f64> {
        (self.sliding).and_then(|(held, value)| (held == key).then_some(value))
    }

    #[cfg(test)]
    pub(crate) fn set_sliding(&mut self, key: &'static str, value: Option<f64>) {
        self.sliding = value.map(|value| (key, value));
    }

    #[cfg(test)]
    pub(crate) fn set_availability(&mut self, availability: Availability) {
        self.availability = availability;
    }
}

/// Something done, told for a moment along the bottom of the window.
pub struct Toast {
    pub text: String,
    /// The label of its button, and what pressing it tells.
    pub action: Option<(String, Message)>,
    /// Told once it goes without its button pressed.
    pub gone: Option<Message>,
}

impl Ui {
    pub(super) fn apply_transient(&mut self, message: Message) -> Option<Message> {
        match message {
            Message::Expand(id, true) => {
                self.expanded.insert(id);
            }
            Message::Expand(id, false) => {
                self.expanded.remove(&id);
            }
            Message::Draft(id, text) => {
                self.drafts.insert(id, text);
            }
            Message::Undraft(id) => {
                self.drafts.remove(&id);
            }
            Message::Editing(id, true) => self.editing = Some(id),
            Message::Editing(id, false) => {
                self.editing.take_if(|cur| cur == &id);
            }
            Message::Open(id) => self.open = Some(id),
            Message::Dismiss => self.open = None,
            other => return Some(other),
        }
        None
    }
}
