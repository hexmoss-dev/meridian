use serde::Serialize;

use super::{LayerInfo, OutputInfo, WindowInfo, WorkspaceInfo};

/// Something that happened, told to whoever subscribed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    Window {
        change: WindowChange,
        window: Box<WindowInfo>,
    },
    /// The workspaces of a display: how many, or which is shown.
    Workspace {
        workspace: WorkspaceInfo,
    },
    Output {
        change: OutputChange,
        output: Box<OutputInfo>,
    },
    /// The keyboard's layouts, or the one in use, changed; the active one
    /// is counted from 1.
    KeyboardLayout {
        layouts: Vec<String>,
        short: Vec<String>,
        active: usize,
    },
    Overview {
        open: bool,
    },
    Lock {
        locked: bool,
    },
    Layer {
        change: LayerChange,
        layer: LayerInfo,
    },
    /// Whether the keys are up, whether there are keys to bring up, and the
    /// display and height they take from the bottom of while docked.
    /// `floating` while keys pulled in from a side edge show, floating
    /// whatever their mode, until they are gone. `placed` carries `(left, bottom)`
    /// margins when keys pulled from a side edge are dropped on-screen.
    OnScreenKeyboard {
        shown: bool,
        available: bool,
        output: Option<String>,
        height: i32,
        floating: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        placed: Option<(i32, i32)>,
    },
    /// Home was gone to, whether or not anything was in the way.
    Home,
}

impl Event {
    /// Its kind, and its change where it has kinds of change.
    pub fn kind(&self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Window { change, .. } => ("window", Some(change.name())),
            Self::Workspace { .. } => ("workspace", None),
            Self::Output { change, .. } => ("output", Some(change.name())),
            Self::KeyboardLayout { .. } => ("keyboard-layout", None),
            Self::Overview { .. } => ("overview", None),
            Self::Lock { .. } => ("lock", None),
            Self::Layer { change, .. } => ("layer", Some(change.name())),
            Self::OnScreenKeyboard { .. } => ("on-screen-keyboard", None),
            Self::Home => ("home", None),
        }
    }

    /// Whether it is of one of `kinds`, each a kind or a kind and change
    /// such as `window:focus`; all are with none named.
    pub fn is_any(&self, kinds: &[String]) -> bool {
        let (kind, change) = self.kind();
        kinds.is_empty()
            || kinds.iter().any(|wanted| match wanted.split_once(':') {
                Some((wanted, wanted_change)) => wanted == kind && Some(wanted_change) == change,
                None => wanted == kind,
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowChange {
    Open,
    Close,
    Focus,
    Title,
    /// Maximized, minimized, fullscreen, above, sticky or wanting attention.
    State,
    /// Taken to another workspace.
    Workspace,
    /// Moved or resized, told once it settles.
    Frame,
}

impl WindowChange {
    pub const ALL: [Self; 7] = [
        Self::Open,
        Self::Close,
        Self::Focus,
        Self::Title,
        Self::State,
        Self::Workspace,
        Self::Frame,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
            Self::Focus => "focus",
            Self::Title => "title",
            Self::State => "state",
            Self::Workspace => "workspace",
            Self::Frame => "frame",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputChange {
    Added,
    Removed,
    Changed,
}

impl OutputChange {
    pub fn name(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerChange {
    Mapped,
    Unmapped,
}

impl LayerChange {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mapped => "mapped",
            Self::Unmapped => "unmapped",
        }
    }
}

/// The kinds of event, as subscribers name them.
pub const EVENT_KINDS: [&str; 9] = [
    "window",
    "workspace",
    "output",
    "keyboard-layout",
    "overview",
    "lock",
    "layer",
    "on-screen-keyboard",
    "home",
];

pub(crate) struct Subscriber {
    kinds: Vec<String>,
    open: Box<dyn Fn() -> bool>,
    tell: Box<dyn FnMut(&Event) -> bool>,
}

impl Subscriber {
    pub fn new(kinds: Vec<String>, tell: impl FnMut(&Event) -> bool + 'static) -> Self {
        Self::with_open(kinds, || true, tell)
    }

    pub fn with_open(
        kinds: Vec<String>,
        open: impl Fn() -> bool + 'static,
        tell: impl FnMut(&Event) -> bool + 'static,
    ) -> Self {
        Self {
            kinds,
            open: Box::new(open),
            tell: Box::new(tell),
        }
    }

    pub fn is_open(&self) -> bool {
        (self.open)()
    }

    pub fn tell(&mut self, event: &Event) -> bool {
        !event.is_any(&self.kinds) || (self.tell)(event)
    }

    /// Whether it hears any events of `kind`.
    pub fn wants(&self, kind: &str) -> bool {
        self.kinds.is_empty()
            || self
                .kinds
                .iter()
                .any(|wanted| wanted.split(':').next() == Some(kind))
    }
}
