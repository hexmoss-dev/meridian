//! What can be asked of a running compositor, over its control socket or
//! from the process embedding it.

mod events;
mod info;
mod notation;
mod socket;
#[cfg(feature = "fuzzing")]
pub mod text;
#[cfg(not(feature = "fuzzing"))]
pub(crate) mod text;

use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use serde::Serialize;

pub(crate) use self::events::Subscriber;
pub use self::events::{EVENT_KINDS, Event, LayerChange, OutputChange, WindowChange};
pub(crate) use self::info::Reply;
pub use self::info::{
    DeviceInfo, Image, LayerInfo, OutputInfo, Place, Prioritized, Rect, RuleInfo, Sandbox,
    ShortcutInfo, WindowInfo, WorkspaceInfo,
};
pub(crate) use self::socket::ControlSocket;
pub use self::text::NEWLINE;
pub use crate::settings::{Action, WorkspaceTarget};
use crate::window::WindowId;

/// The mode an output is made at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlugMode {
    pub width: i32,
    pub height: i32,
    pub millihertz: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Every window, or those a match picks.
    Windows(Option<WindowMatch>),
    Window(WindowId),
    Outputs,
    Focus(WindowId),
    Close(WindowId),
    Kill(WindowId),
    Maximize(WindowId, Switch),
    Minimize(WindowId, Switch),
    Fullscreen(WindowId, Switch),
    /// Keeps a window over those that are not.
    Above(WindowId, Switch),
    /// Shows a window on every workspace.
    Sticky(WindowId, Switch),
    /// Puts the frame's top left corner here.
    Move {
        window: WindowId,
        x: i32,
        y: i32,
    },
    /// The frame's size, titlebar included.
    Resize {
        window: WindowId,
        width: i32,
        height: i32,
    },
    Screenshot(Shot),
    Pointer(PointerAction),
    /// A drawing tablet's pen.
    Pen(PenAction),
    /// A finger on the touchscreen.
    Touch(TouchAction),
    /// A finger as a touchscreen read late tells of it: seen this long
    /// before it is taken, for tests.
    LateTouch(TouchAction, Duration),
    /// Which app is prioritized for CPU time and for graphics memory.
    Priority,
    /// How frames came over the last second, as the performance overlay
    /// shows it.
    Performance,
    /// What the compositor's GPU memory holds, by what it is for.
    GpuMemory,
    /// The GPU drawing the desktop.
    Gpu,
    /// Stops sending a stream's display to whoever is watching it. The
    /// display and what is on it stay, for connecting again.
    StopStream,
    /// A key, found by its keysym in the keymap, with Shift when it is on the
    /// shifted level.
    Key {
        keysym: String,
        action: KeyAction,
    },
    /// Each character as a key tapped.
    Type(String),
    /// Shows or sets the look, the session's settings being kept where they
    /// are read.
    Style(StyleAsk),
    /// Opens or closes the overview, if asked, and answers with where it has
    /// the windows.
    Overview(Option<Switch>),
    /// Shows the workspace of this number, counted from 1, if one is given,
    /// and answers with how many there are and which is shown.
    Workspaces(Option<usize>),
    /// Every display's workspaces.
    WorkspaceList,
    /// Shows a workspace on a display, the one under the pointer unless
    /// named, and answers as [`Request::Workspaces`] does.
    GoToWorkspace {
        output: Option<String>,
        target: WorkspaceTarget,
    },
    /// Takes a window, with its dialogs, to a workspace of its display,
    /// which is shown.
    MoveToWorkspace {
        window: WindowId,
        workspace: WorkspaceTarget,
    },
    /// Answers with the first mapped window, with a size, whose app id or
    /// title contains the pattern.
    WaitWindow {
        pattern: String,
        timeout: Duration,
    },
    /// Answers once clients have stopped committing for a while.
    WaitIdle {
        timeout: Duration,
    },
    /// A new output that is memory or a window, named as asked or numbered,
    /// and of the mode asked or a default one.
    Plug {
        name: Option<String>,
        mode: Option<PlugMode>,
    },
    /// Takes an output away, as unplugging its display does.
    Unplug(String),
    Quit,
    /// Every layer surface: panels, docks, wallpapers and the like.
    Layers,
    /// Switches the keyboard layout, if asked, and answers with the
    /// layouts and the number of the active one.
    KeyboardLayouts(Option<LayoutSwitch>),
    /// Answers with the color of the pixel clicked next.
    PickColor,
    /// What `meridian action` can run.
    Actions,
    /// What a shortcut runs.
    Action(Action),
    /// Every shortcut, and what it runs.
    Shortcuts,
    /// The window rules, and the windows each matches.
    Rules,
    Version,
    /// The input devices.
    Devices,
    /// Where the pointer is.
    PointerPlace,
    /// Starts a program with its arguments, as apps are started.
    Spawn(Vec<String>),
    /// Answers with the window clicked next.
    PickWindow,
    /// Turns a display, or all of them, dark or lit again; any input lights
    /// them.
    OutputPower {
        output: Option<String>,
        on: bool,
    },
    /// Dims every display, as they are before they turn off when idle, or
    /// brings them back; any input brings them back too.
    Dim(bool),
    /// Marks the seat active as input does, waking idle timers and dark or
    /// dimmed displays.
    Activity,
    /// How far up from the bottom of its output the dock's plate reaches at
    /// rest, in logical pixels, headroom for magnified icons left out; 0
    /// when the dock is gone. The overview leaves room for it.
    DockReach(i32),
    /// Goes home, every window shown put aside, as a finger flicked up
    /// from the bottom edge does.
    Home,
    /// Brings the on-screen keyboard up or sends it down, if asked, and
    /// answers whether it is up.
    OnScreenKeyboard(Option<Switch>),
    /// A device as if it were there, for tests.
    Fake(Fake),
    /// What a test's vibration motor was made to feel since asked last.
    Felt,
    /// Registers an autostart app whose initial window starts in background.
    AutostartBackground {
        mode: meridian_desktop::StartupWindowMode,
        app_id: String,
        wm_class: Option<String>,
        pid: Option<u32>,
        scope: Option<String>,
    },
    /// Attaches spawned PID and systemd scope unit to a pending autostart app.
    AutostartAttach {
        app_id: String,
        pid: Option<u32>,
        scope: Option<String>,
    },
    /// Updates the tray icon registry reported by the shell.
    TrayItem(TrayItemUpdate),
    /// Cancels pending background start and reveals a tray-hidden app window.
    AutostartReveal(String),
}

/// Tray icon membership update reported by the shell's `StatusNotifierWatcher`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItemUpdate {
    Add {
        key: String,
        pid: Option<u32>,
        app_id: Option<String>,
        scope: Option<String>,
    },
    Remove(String),
    Clear,
}

/// What a test has the compositor take as there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fake {
    Pointer(bool),
    Touchscreen(bool),
    /// A vibration motor, which keeps what it is made to feel.
    Motor(bool),
    /// The session's terminal switched away, nothing drawn shown, or back.
    Away(bool),
}

// Holds Unicode app-id and title expressions while blocking quantifier blowups.
const MAX_PATTERN_SIZE: usize = 256 << 10;
// Bounds lazy DFA cache memory per compiled control-socket window pattern.
const MAX_PATTERN_DFA_SIZE: usize = 256 << 10;
// Keeps recent queries compiled without letting cache memory grow unbounded.
const MAX_CACHED_PATTERNS: usize = 32;

/// A compiled regular expression for matching a window's app ID or title.
#[derive(Debug, Clone)]
pub struct Pattern(regex::Regex);

impl Pattern {
    /// Compiles `pattern` within the control-socket size bounds, reusing a
    /// cached compilation when the same source was compiled recently.
    ///
    /// # Errors
    ///
    /// Returns [`regex::Error`] when `pattern` is invalid or exceeds the size
    /// limit.
    pub fn compile(pattern: &str) -> Result<Self, regex::Error> {
        static CACHE: OnceLock<Mutex<VecDeque<Pattern>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_CACHED_PATTERNS)));
        if let Some(hit) = lookup_cached(cache, pattern) {
            return Ok(hit);
        }
        let compiled = Self(
            regex::RegexBuilder::new(pattern)
                .size_limit(MAX_PATTERN_SIZE)
                .dfa_size_limit(MAX_PATTERN_DFA_SIZE)
                .build()?,
        );
        insert_cached(cache, &compiled);
        Ok(compiled)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }
}

fn lookup_cached(cache: &Mutex<VecDeque<Pattern>>, pattern: &str) -> Option<Pattern> {
    let mut entries = cache.lock().expect("pattern cache");
    let index = entries.iter().position(|entry| entry.as_str() == pattern)?;
    let hit = entries.remove(index)?;
    entries.push_back(hit.clone());
    Some(hit)
}

fn insert_cached(cache: &Mutex<VecDeque<Pattern>>, pattern: &Pattern) {
    let mut entries = cache.lock().expect("pattern cache");
    if entries
        .iter()
        .any(|entry| entry.as_str() == pattern.as_str())
    {
        return;
    }
    if entries.len() >= MAX_CACHED_PATTERNS {
        entries.pop_front();
    }
    entries.push_back(pattern.clone());
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Pattern {}

/// Which windows a request is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowMatch {
    Focused,
    Id(WindowId),
    /// A regular expression the app ID has a match of.
    App(Pattern),
    Title(Pattern),
    Pid(i32),
    Identifier(String),
}

/// Which keyboard layout to switch to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutSwitch {
    Next,
    Previous,
    /// Counted from 1.
    Number(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    pub fn apply(self, current: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !current,
        }
    }
}

/// What `meridian style` picks among.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKind {
    Gtk,
    Icon,
    Cursor,
    Accent,
    Wallpaper,
    Sound,
}

impl StyleKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Gtk => "gtk",
            Self::Icon => "icon",
            Self::Cursor => "cursor",
            Self::Accent => "accent",
            Self::Wallpaper => "wallpaper",
            Self::Sound => "sound",
        }
    }
}

/// The light or the dark style alone, where each has a choice of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleSide {
    Light,
    Dark,
}

/// What `meridian style` is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleAsk {
    /// Everything in use.
    InUse,
    /// The dark style for on.
    Go(Switch),
    Choices(StyleKind),
    Pick(StyleKind, String),
    Cursor {
        name: Option<String>,
        side: Option<StyleSide>,
        size: Option<i32>,
    },
    Wallpaper {
        name: String,
        side: Option<StyleSide>,
    },
}

/// The look in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StyleInUse {
    pub style: &'static str,
    pub accent: String,
    pub gtk: String,
    pub icon: String,
    pub cursor: StyleCursor,
    pub wallpaper: StylePictures,
    pub sound: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StyleCursor {
    pub light: String,
    pub dark: String,
    pub size: i32,
}

/// The URIs of each style's picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StylePictures {
    pub light: String,
    pub dark: String,
}

/// Something to pick, and what shows it now: "in use", or the styles that do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StyleChoice {
    pub id: String,
    pub name: String,
    pub uses: Vec<&'static str>,
}

/// What a screenshot shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shot {
    /// The first output.
    Screen,
    Output(String),
    /// The window's frame on the output under its middle.
    Window(WindowId),
    /// The window at a point of the layout, alone, with its shadow, on
    /// nothing.
    WindowAt(i32, i32),
    /// That window, whole, by its ID, whatever is over it or off the output.
    WindowAlone(WindowId),
    /// What the output named holds as drawn frame by frame (without
    /// redrawing): only of outputs that are memory.
    Drawn(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Release,
    /// Pressed and released.
    Tap,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PenAction {
    /// Brought near the tablet, over this point.
    Near {
        x: f64,
        y: f64,
    },
    MoveTo {
        x: f64,
        y: f64,
        pressure: f64,
    },
    /// Its tip down on the tablet, or lifted.
    Tip(bool),
    Button {
        button: u32,
        pressed: bool,
    },
    /// Taken away from the tablet.
    Away,
}

/// A finger, numbered to tell it from others down at once, on the
/// touchscreen at a point of the layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchAction {
    Down { finger: u32, x: f64, y: f64 },
    Move { finger: u32, x: f64, y: f64 },
    Up { finger: u32 },
    Cancel { finger: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerAction {
    MoveTo {
        x: f64,
        y: f64,
    },
    /// As a mouse moves it: kept within the outputs, pushing on where it
    /// cannot go.
    MoveBy {
        dx: f64,
        dy: f64,
    },
    Press(u32),
    Release(u32),
    Scroll {
        dx: f64,
        dy: f64,
    },
    /// A whole swipe on a touchpad, the fingers moving together by this
    /// much.
    Swipe {
        fingers: u32,
        dx: f64,
        dy: f64,
    },
    /// Fingers on a touchpad taking hold of a swipe, moving it, and letting
    /// go of it, as they do apart.
    SwipeBegin {
        fingers: u32,
    },
    SwipeBy {
        dx: f64,
        dy: f64,
    },
    SwipeEnd {
        cancelled: bool,
    },
    /// Two fingers on a touchpad scrolling by this much, and lifted again.
    ScrollFingers {
        dx: f64,
        dy: f64,
    },
    ScrollLifted,
    /// A whole pinch on a touchpad, spreading the fingers to `scale` and
    /// turning them by `rotation` degrees clockwise.
    Pinch {
        fingers: u32,
        scale: f64,
        rotation: f64,
    },
}

/// The frames that changed the picture over the last second: how many, how
/// long drawing them took on the CPU and on the GPU, and input waited to show,
/// on average and at most, how many a display showed late, how much later
/// than they could have been they were shown, summed, and how many refreshes
/// went by without them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameNumbers {
    pub frames: usize,
    pub drawing: (std::time::Duration, std::time::Duration),
    /// None where the renderer does not say.
    pub gpu: Option<(std::time::Duration, std::time::Duration)>,
    /// From input to the frame answering it on the screen; none without
    /// input.
    pub input: Option<(std::time::Duration, std::time::Duration)>,
    pub late: usize,
    pub hitch: std::time::Duration,
    pub skipped: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Done,
    Windows(Vec<WindowInfo>),
    Window(WindowInfo),
    Outputs(Vec<OutputInfo>),
    Output(OutputInfo),
    /// A picture, and where a window's frame is in it, in its pixels.
    Screenshot {
        image: Image,
        frame: Option<[i32; 4]>,
    },
    StyleIs {
        dark: bool,
    },
    StyleInUse(Box<StyleInUse>),
    StyleChoices(Vec<StyleChoice>),
    Overview {
        active: bool,
        selected: Option<WindowId>,
        /// Where each window is laid out, without the selected one's lift.
        places: Vec<Place>,
    },
    Priority {
        cpu: Prioritized,
        vram: Prioritized,
    },
    Performance(FrameNumbers),
    /// The textures alive, by what each is for, most bytes first, and the
    /// bytes kept for reuse.
    GpuMemory {
        held: Vec<meridian_vulkan::Holding>,
        spare: u64,
    },
    /// The name its driver gives the GPU.
    Gpu(String),
    /// How many workspaces there are, and the number of the one shown.
    Workspaces {
        count: usize,
        active: usize,
    },
    WorkspaceList(Vec<WorkspaceInfo>),
    Layers(Vec<LayerInfo>),
    /// The layouts' names, each short too, and the number of the active
    /// one.
    KeyboardLayouts {
        names: Vec<String>,
        short: Vec<String>,
        active: usize,
    },
    /// Red, green and blue.
    Color([u8; 3]),
    Actions(Vec<String>),
    Shortcuts(Vec<ShortcutInfo>),
    Rules(Vec<RuleInfo>),
    Version(String),
    Devices(Vec<DeviceInfo>),
    PointerPlace {
        x: f64,
        y: f64,
        output: Option<String>,
    },
    OnScreenKeyboard {
        shown: bool,
    },
    /// What a test's vibration motor was made to feel, in order.
    Felt(Vec<String>),
    /// Whether an autostart-hidden window was revealed.
    Revealed(bool),
    Error(String),
}

impl Response {
    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self::Error(message.into())
    }
}

#[cfg(test)]
mod tests;
