//! What the views are to screen readers and other assistive technologies:
//! each surface's views as an AccessKit tree, built from the retained
//! views while one listens, and what it asks for told to the component as
//! the views would tell it.

mod actions;
mod tree;

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Toggled, TreeUpdate,
};

#[cfg(any(test, feature = "testing"))]
pub(crate) use self::actions::view_of;
pub(crate) use self::actions::{Asked, act};
#[cfg(test)]
use self::tree::{Within, access_id, walk};
pub(crate) use self::tree::{bind_handles, focus_of, popup_space, tree};
use crate::view::{Key, Keysym};

/// What a view is to assistive technologies, where its kind does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    Button,
    Switch,
    CheckBox,
    RadioButton,
    /// Radio buttons together.
    RadioGroup,
    Slider,
    /// A row showing which of a few is chosen, a menu of them opening.
    ComboBox,
    TextInput,
    MultilineTextInput,
    SearchInput,
    List,
    ListItem,
    /// Views that go together under a name.
    Group,
    Heading,
    Label,
    Document,
    Image,
    Dialog,
    AlertDialog,
    Menu,
    MenuItem,
    /// One of a menu's items, marked while on.
    MenuItemCheckBox,
    /// One of a menu's items, the one chosen marked.
    MenuItemRadio,
    Window,
    /// A part of the desktop on a surface of its own, as a bar or a dock.
    Pane,
    Tooltip,
    ProgressIndicator,
    Tab,
    TabList,
    /// What scrolls.
    ScrollView,
    Terminal,
}

impl Role {
    pub(crate) fn kind(self) -> accesskit::Role {
        match self {
            Self::Button => accesskit::Role::Button,
            Self::Switch => accesskit::Role::Switch,
            Self::CheckBox => accesskit::Role::CheckBox,
            Self::RadioButton => accesskit::Role::RadioButton,
            Self::RadioGroup => accesskit::Role::RadioGroup,
            Self::Slider => accesskit::Role::Slider,
            Self::ComboBox => accesskit::Role::ComboBox,
            Self::TextInput => accesskit::Role::TextInput,
            Self::MultilineTextInput => accesskit::Role::MultilineTextInput,
            Self::SearchInput => accesskit::Role::SearchInput,
            Self::List => accesskit::Role::List,
            Self::ListItem => accesskit::Role::ListItem,
            Self::Group => accesskit::Role::Group,
            Self::Heading => accesskit::Role::Heading,
            Self::Label => accesskit::Role::Label,
            Self::Document => accesskit::Role::Document,
            Self::Image => accesskit::Role::Image,
            Self::Dialog => accesskit::Role::Dialog,
            Self::AlertDialog => accesskit::Role::AlertDialog,
            Self::Menu => accesskit::Role::Menu,
            Self::MenuItem => accesskit::Role::MenuItem,
            Self::MenuItemCheckBox => accesskit::Role::MenuItemCheckBox,
            Self::MenuItemRadio => accesskit::Role::MenuItemRadio,
            Self::Window => accesskit::Role::Window,
            Self::Pane => accesskit::Role::Pane,
            Self::Tooltip => accesskit::Role::Tooltip,
            Self::ProgressIndicator => accesskit::Role::ProgressIndicator,
            Self::Tab => accesskit::Role::Tab,
            Self::TabList => accesskit::Role::TabList,
            Self::ScrollView => accesskit::Role::ScrollView,
            Self::Terminal => accesskit::Role::Terminal,
        }
    }
}

/// A line or text run reported lazily by a terminal widget to assistive technologies.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AccessibleTextRun {
    pub text: String,
    pub bounds: [f32; 4],
    pub character_lengths: Vec<u8>,
    pub character_positions: Vec<f32>,
    pub character_widths: Vec<f32>,
}

impl AccessibleTextRun {
    #[must_use]
    pub fn new(
        text: impl Into<String>,
        bounds: [f32; 4],
        character_lengths: Vec<u8>,
        character_positions: Vec<f32>,
        character_widths: Vec<f32>,
    ) -> Self {
        Self {
            text: text.into(),
            bounds,
            character_lengths,
            character_positions,
            character_widths,
        }
    }
}

/// A character offset within a specific [`AccessibleTextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessibleTextPosition {
    pub run_index: usize,
    pub character_index: usize,
}

/// Snapshot of a terminal widget's accessible text runs and selection, built lazily.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
#[non_exhaustive]
pub struct AccessibleTerminal {
    pub name: Option<String>,
    pub runs: Vec<AccessibleTextRun>,
    pub selection: Option<(AccessibleTextPosition, AccessibleTextPosition)>,
}

impl AccessibleTerminal {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    pub fn runs(mut self, runs: impl IntoIterator<Item = AccessibleTextRun>) -> Self {
        self.runs = runs.into_iter().collect();
        self
    }

    pub fn selection(
        mut self,
        anchor: AccessibleTextPosition,
        focus: AccessibleTextPosition,
    ) -> Self {
        self.selection = Some((anchor, focus));
        self
    }
}

#[derive(Default)]
struct AccessHandleInner {
    version: Cell<u64>,
    on_notify: RefCell<Option<Rc<dyn Fn()>>>,
}

/// Handle allowing a custom widget to notify assistive technologies of content
/// changes without rebuilding the component's view tree.
#[derive(Clone, Default)]
pub struct AccessHandle(Rc<AccessHandleInner>);

impl fmt::Debug for AccessHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessHandle")
            .field("version", &self.0.version.get())
            .finish()
    }
}

impl AccessHandle {
    /// Creates an unbound [`AccessHandle`] for signaling out-of-band accessibility updates.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Notifies assistive technologies that the widget's accessible text or state changed.
    pub fn notify_changed(&self) {
        self.0.version.set(self.0.version.get().wrapping_add(1));
        if let Some(notify) = self.0.on_notify.borrow().as_ref() {
            notify();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        *self.0.on_notify.borrow_mut() = Some(notify);
    }
}

pub(crate) struct Access<M> {
    pub(crate) role: Option<Role>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) hidden: bool,
    pub(crate) shows: Option<String>,
    pub(crate) toggled: Option<Toggled>,
    pub(crate) expanded: Option<bool>,
    pub(crate) selected: Option<bool>,
    pub(crate) value: Option<Value<M>>,
    pub(crate) measured: Option<(f64, f64, f64)>,
    pub(crate) terminal: Option<(AccessHandle, Rc<dyn Fn() -> AccessibleTerminal>)>,
    pub(crate) activate: Option<Rc<dyn Fn()>>,
}

impl<M> Default for Access<M> {
    fn default() -> Self {
        Self {
            role: None,
            name: None,
            description: None,
            hidden: false,
            shows: None,
            toggled: None,
            expanded: None,
            selected: None,
            value: None,
            measured: None,
            terminal: None,
            activate: None,
        }
    }
}

pub(crate) struct Value<M> {
    pub(crate) now: f64,
    pub(crate) lower: f64,
    pub(crate) upper: f64,
    pub(crate) step: f64,
    pub(crate) set: Rc<dyn Fn(f64) -> M>,
}

impl<M> Value<M> {
    pub(crate) fn set(&self, value: f64) -> M {
        let lower = if self.lower.is_finite() {
            self.lower
        } else {
            0.0
        };
        let upper = if self.upper.is_finite() {
            self.upper
        } else {
            lower
        };
        let (lo, hi) = (lower.min(upper), lower.max(upper));
        let clamped = if value.is_finite() {
            value.clamp(lo, hi)
        } else if self.now.is_finite() {
            self.now.clamp(lo, hi)
        } else {
            lo
        };
        (self.set)(clamped)
    }

    pub(crate) fn stepped(&self, steps: f64) -> M {
        self.set(self.now + steps * self.step)
    }

    pub(crate) fn keyed(&self, key: Keysym) -> Option<M> {
        let page = ((self.upper - self.lower).abs() / 10.0).max(self.step);
        Some(match key {
            Keysym::Right | Keysym::Up | Keysym::KP_Right | Keysym::KP_Up => self.stepped(1.0),
            Keysym::Left | Keysym::Down | Keysym::KP_Left | Keysym::KP_Down => self.stepped(-1.0),
            Keysym::Page_Up | Keysym::KP_Page_Up => self.set(self.now + page),
            Keysym::Page_Down | Keysym::KP_Page_Down => self.set(self.now - page),
            Keysym::Home | Keysym::KP_Home => self.set(self.lower),
            Keysym::End | Keysym::KP_End => self.set(self.upper),
            _ => return None,
        })
    }
}

pub(crate) type Origins = Vec<(u32, (f32, f32))>;

#[derive(Debug)]
pub(crate) enum Request {
    Tree,
    Act(ActionRequest),
}

pub(crate) struct Window {
    adapter: accesskit_unix::Adapter,
    active: Arc<AtomicBool>,
}

impl Window {
    pub(crate) fn new(key: Key, asked: &async_channel::Sender<(Key, Request)>) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let adapter = accesskit_unix::Adapter::new(
            Asking {
                key,
                asked: asked.clone(),
                active: Arc::clone(&active),
            },
            Asking {
                key,
                asked: asked.clone(),
                active: Arc::clone(&active),
            },
            Unasked(Arc::clone(&active)),
        );
        Self { adapter, active }
    }

    pub(crate) fn active(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }

    pub(crate) fn update(&mut self, build: impl FnOnce() -> TreeUpdate) {
        self.adapter.update_if_active(build);
    }

    pub(crate) fn focused(&mut self, on: bool) {
        self.adapter.update_window_focus_state(on);
    }
}

struct Asking {
    key: Key,
    asked: async_channel::Sender<(Key, Request)>,
    active: Arc<AtomicBool>,
}

impl ActivationHandler for Asking {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.active.store(true, Ordering::Release);
        // The tree is the loop's to build; it goes to the adapter as the
        // surface is drawn next.
        let _ = self.asked.try_send((self.key, Request::Tree));
        None
    }
}

impl ActionHandler for Asking {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self.asked.try_send((self.key, Request::Act(request)));
    }
}

struct Unasked(Arc<AtomicBool>);

impl DeactivationHandler for Unasked {
    fn deactivate_accessibility(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
