//! Runtime state and low-level surface lifecycle for [`App`](crate::App) and
//! [`Component`](crate::surface::Component).
//!
//! Most applications implement [`App`](crate::App) and launch with
//! [`Program`](crate::Program). Implement [`Component`](crate::surface::Component)
//! when managing layer surfaces, session locks, or custom window chrome directly.

mod carry;
mod command;
mod context;
mod describe;
mod drawn;
mod glass;
mod runtime;
mod shown;
mod surface;

use std::{
    cell::{Cell, RefCell},
    hash::Hash,
    rc::{Rc, Weak},
    time::Instant,
};

use meridian_canvas::NodeId;
use meridian_style::{Choices, Session, Style};
use meridian_text::Typesetter;

use wayland_client::protocol::wl_surface::WlSurface;

use self::carry::Carrying;
#[cfg(test)]
use self::carry::{TOUCH_DRAG_CLEARANCE, drag_hotspot};
pub use self::context::Context;
pub(crate) use self::context::WindowFacts;
#[cfg(any(test, feature = "testing"))]
pub(crate) use self::describe::{chosen_for_size, limits_with_request};
#[cfg(any(test, feature = "testing"))]
pub(crate) use self::drawn::anchor_of;
#[cfg(test)]
pub(crate) use self::glass::active_glass_bounds;
pub(crate) use self::surface::AppMenuSurface;
#[cfg(any(test, feature = "testing"))]
pub(crate) use self::surface::LaidSurface;
use self::surface::{
    Fading, OnAppMenuActive, OnBehind, OnBounds, OnCopied, OnCovered, OnOutput, OnOutputInfo,
    OnScale, OnState, OnTakenBack, OnTint, Role, SurfaceRuns,
};
pub use self::surface::{Surface, copy, layer, lock_surface, window};
pub(crate) use self::surface::{unfocused_app_style, window_keyed};
use self::{describe::sized, runtime::schedule};
pub use crate::sender::{Sender, Task, Timer};
#[cfg(test)]
use crate::view::{DragPreview, MakesIcon};
use crate::{
    access::{self, Request},
    display::Display,
    draw::Ids,
    export::Exported,
    focus::{Clip, Focus, TextAction},
    haptics::Haptic,
    input::{Fingers, Lift},
    lock::SessionLock,
    outputs::Output,
    picture,
    sender::Wake,
    subscription::{Subscribed, Subscription},
    surface::{
        Bounds, CopySurface, KeyboardInteractivity, LayerOptions, LayerSurface, LockSurface,
        Parent, Placement, PopupSurface, Room, Showing, Tint, WindowOptions, WindowState,
        WindowSurface,
    },
    text_input::TextInput,
    tree::{Node, Place},
    view::Key,
};

/// Low-level multi-surface component for custom shells, panels, overlays, and
/// session locks; regular desktop applications implement [`App`](crate::App).
pub trait Component {
    /// What its views tell it, as they are used.
    type Message: Clone + 'static;

    /// Applies `message` to update the component's state.
    fn update(&mut self, message: Self::Message);

    /// Applies `message` and reports whether [`Self::view`] needs to run again.
    /// Override to return `false` for no-op messages.
    fn update_changed(&mut self, message: Self::Message) -> bool {
        self.update(message);
        true
    }

    /// Its surfaces, each with what it shows. Their views are painted in
    /// the style's paints and parts, which follow the style without being
    /// described again; `cx` tells the style for what else depends on it.
    fn view(&self, cx: &Context) -> Vec<Surface<Self::Message>>;

    /// The work that keeps running for it as it is, such as a clock while
    /// a call lasts: what the toolkit starts, keeps and stops after each
    /// update, by what each is made of.
    fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<Self::Message>> {
        Vec::new()
    }

    /// The choices its style is made of, from the `session`'s: those, but
    /// for one that keeps a look of its own, as a screen always dark.
    fn choices(&self, session: Choices) -> Choices {
        session
    }

    #[doc(hidden)]
    fn poll_internal(&mut self) -> bool {
        false
    }
}

/// A component running on the thread's loop, for as long as this is kept.
#[must_use]
pub struct Running<C: Component>(Rc<Runtime<C>>);

struct Runtime<C: Component> {
    display: Display,
    session: Session,
    session_choices: Cell<meridian_style::Choices>,
    applied_choices: Cell<meridian_style::Choices>,
    style: Cell<Style>,
    clock_24h: Cell<bool>,
    motion_pace: Cell<crate::draw::Pace>,
    /// Whether the session's choices changed since the style was made.
    restyled: Cell<bool>,
    scheduled: Cell<bool>,
    rendering: Rc<Cell<bool>>,
    inbox: Rc<RefCell<Vec<C::Message>>>,
    sender: Sender<C::Message>,
    asked: async_channel::Sender<(Key, Request)>,
    presenting: RefCell<Option<Present>>,
    showing: Cell<bool>,
    on_showing: RefCell<Option<OnShowing>>,
    next_wake: RefCell<runtime::WakeSlot>,
    state: RefCell<State<C>>,
}

struct Present {
    token: Option<String>,
}

type OnShowing = Box<dyn Fn(bool)>;

impl<C: Component + 'static> Wake for Runtime<C> {
    fn wake(self: Rc<Self>) {
        schedule(&self);
    }
}

struct State<C: Component> {
    component: C,
    described: bool,
    shown: Vec<Shown<C::Message>>,
    carrying: Vec<Carrying<C::Message>>,
    told: Vec<C::Message>,
    subscribed: Subscribed,
    typesetter: Typesetter,
}

struct Shown<M> {
    key: Key,
    root: Node<M>,
    gone: Vec<Node<M>>,
    fading: Option<Fading>,
    told_shown: Option<M>,
    drawn_once: bool,
    frame_ready: bool,
    told_gone: Option<M>,
    told_output: Option<OnOutput<M>>,
    output: Option<String>,
    told_output_info: Option<OnOutputInfo<M>>,
    active_output: Option<Output>,
    told_scale: Option<OnScale<M>>,
    scale: Option<f32>,
    told_covered: Option<OnCovered<M>>,
    covered: bool,
    /// Told how light what is behind a layer is, what it was told last,
    /// and the size measured.
    told_behind: Option<OnBehind<M>>,
    behind: Option<u32>,
    told_tint: Option<(u32, OnTint<M>)>,
    tint: Option<Tint>,
    tinting: Option<(u32, u32, u32)>,
    gauged: Option<(u32, u32)>,
    glass_polarity: meridian_style::BackdropPolarity,
    glass_gauged: Option<glass::GaugeRect>,
    glass_snap: bool,
    glass_probe: glass::GlassProbe,
    style_override: Option<Rc<Style>>,
    told_close: Option<M>,
    told_state: Option<OnState<M>>,
    state: Option<WindowState>,
    told_bounds: Option<OnBounds<M>>,
    bounds: Option<(u32, u32)>,
    told_shortcuts: Option<OnTakenBack<M>>,
    app_menu: Option<AppMenuSurface<M>>,
    told_app_menu_active: Option<OnAppMenuActive<M>>,
    app_menu_active: Option<bool>,
    app_menu_open: Option<Rc<Cell<Option<u32>>>>,
    runs: SurfaceRuns,
    access: Option<access::Window>,
    access_keyboard: Option<bool>,
    access_stale: bool,
    access_pushed: Rc<std::cell::Cell<bool>>,
    handle_pushed: Rc<std::cell::Cell<bool>>,
    access_told: Option<(Option<accesskit::NodeId>, access::Origins)>,
    leaving: Option<u32>,
    fading_out: bool,
    faded_in: bool,
    left: bool,
    hidden: bool,
    // Before the surface, for the popups open from it.
    drawn: Drawn,
    surface: Shell<M>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RequestedWindowSize {
    pub(crate) size: (u32, u32),
    pub(crate) over_serial: Option<u32>,
    pub(crate) resolved: Option<(u32, u32)>,
}

enum Shell<M> {
    Layer {
        options: LayerOptions,
        sent: LayerOptions,
        surface: LayerSurface,
    },
    Lock {
        lock: SessionLock,
        output: String,
        surface: LockSurface,
    },
    Copy {
        surface: CopySurface,
        copied: Option<OnCopied<M>>,
    },
    Window {
        options: WindowOptions,
        sent: WindowOptions,
        chosen: Option<(u32, u32)>,
        requested: Option<RequestedWindowSize>,
        limits: Option<((u32, u32), (u32, u32))>,
        surface: Box<WindowSurface>,
    },
}

impl<M> Shell<M> {
    fn make(
        display: &Display,
        role: Role,
        copied: Option<OnCopied<M>>,
        root: &mut Node<M>,
        typesetter: &mut Typesetter,
        hidden: bool,
        parent_toplevel: Option<&wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel>,
    ) -> Option<Self> {
        Some(match role {
            Role::Layer(mut options) => {
                if hidden {
                    options.keyboard = KeyboardInteractivity::None;
                }
                let sent = sized(&options, root, typesetter);
                let surface = LayerSurface::new(display, &sent);
                if hidden {
                    surface.let_go();
                }
                Shell::Layer {
                    surface,
                    options,
                    sent,
                }
            }
            Role::Lock(lock, output) => {
                let surface = LockSurface::new(display, &lock, &output)?;
                Shell::Lock {
                    lock,
                    output,
                    surface,
                }
            }
            Role::Copy(size, scale) => Shell::Copy {
                surface: CopySurface::new(display, size, scale),
                copied,
            },
            Role::Window(options) => {
                let (least, most) = describe::limits(&options, root, typesetter);
                Shell::Window {
                    surface: Box::new(WindowSurface::new(
                        display,
                        &options,
                        least,
                        most,
                        parent_toplevel,
                    )),
                    sent: options.clone(),
                    options,
                    chosen: None,
                    requested: None,
                    limits: Some((least, most)),
                }
            }
        })
    }

    fn named(&self) -> (access::Role, String) {
        match self {
            Self::Layer { options, .. } => (access::Role::Pane, options.namespace.clone()),
            Self::Window { options, .. } => (access::Role::Window, options.title.clone()),
            Self::Lock { .. } | Self::Copy { .. } => (access::Role::Window, String::new()),
        }
    }

    fn showing(&self) -> &dyn Showing {
        match self {
            Self::Layer { surface, .. } => surface,
            Self::Lock { surface, .. } => surface,
            Self::Copy { surface, .. } => surface,
            Self::Window { surface, .. } => &**surface,
        }
    }

    fn closed(&self) -> bool {
        match self {
            Self::Layer { surface, .. } => surface.closed(),
            Self::Lock { lock, surface, .. } => lock.object().is_none() || surface.closed(),
            Self::Copy { .. } | Self::Window { .. } => false,
        }
    }

    fn keeps(&self, role: &Role) -> bool {
        // A layer surface keeps its namespace and output, and its layer
        // where the compositor moves none between layers.
        let kept = match (self, role) {
            (
                Self::Layer {
                    options, surface, ..
                },
                Role::Layer(described),
            ) => {
                (options.layer == described.layer || surface.moves_between_layers())
                    && options.namespace == described.namespace
                    && options.output == described.output
            }
            (Self::Lock { lock, output, .. }, Role::Lock(described, on)) => {
                lock.same(described) && output == on
            }
            (Self::Copy { surface, .. }, Role::Copy(size, scale)) => {
                surface.sized() == (*size, *scale)
            }
            (Self::Window { options, .. }, Role::Window(described)) => {
                options.app_id == described.app_id
                    && options.tag == described.tag
                    && options.parent == described.parent
                    && options.parent_window == described.parent_window
                    && options.modal == described.modal
            }
            _ => false,
        };
        kept && !self.closed()
    }
}

#[derive(Default)]
struct Drawn {
    ids: Ids,
    size: Option<(u32, u32)>,
    window_shape: Option<(bool, bool, bool)>,
    root: Option<NodeId>,
    pending_probe_destroy: Option<NodeId>,
    fingers: Fingers,
    focus: Focus,
    text_input: TextInput,
    text_actions: Rc<RefCell<Vec<(NodeId, TextAction)>>>,
    pasting: Option<NodeId>,
    pictures: picture::Shown,
    popups: Vec<Popup>,
    closing_popups: Vec<ClosingPopup>,
    closed_by_press: bool,
    hovered_open: Option<NodeId>,
    sent: bool,
    style: Option<Style>,
    keys: KeysHeld,
    picked: bool,
    escaped: bool,
    content_origin: (f32, f32),
    submenu_hover: SubmenuHover,
    blinks_until: Option<Instant>,
    touch_overlay: crate::draw::TouchOverlay,
}

#[derive(Default)]
struct SubmenuHover {
    pending_open: Option<(NodeId, Instant)>,
    pending_close: Option<(NodeId, Instant)>,
    last_pointer: Option<(f32, f32)>,
}

/// Keys put back for a view the focus may go to that came since the
/// surface was drawn.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum KeysHeld {
    #[default]
    No,
    ForDrawing,
    Drawn,
}

struct Popup {
    anchor: NodeId,
    anchor_key: Option<describe::PopupAnchorKey>,
    pin: Option<describe::PopupPin>,
    placement: Placement,
    shaped: Option<(Room, (u32, u32), bool)>,
    told: Option<Bounds>,
    dismissed: bool,
    grabs: bool,
    interactive: bool,
    deferred_touch: Option<crate::view::Finger>,
    touch_placed: bool,
    own_drawn: bool,
    glass_polarity: meridian_style::BackdropPolarity,
    glass_gauged: Option<glass::GaugeRect>,
    glass_snap: bool,
    glass_probe: glass::GlassProbe,
    faded_in: bool,
    motion: drawn::PopupMotion,
    // Before the surface: the popups open from it, in here, are destroyed
    // first, as xdg-shell asks.
    drawn: Drawn,
    surface: PopupSurface,
}

struct ClosingPopup {
    cookie: u32,
    _children: Vec<ClosingPopup>,
    surface: PopupSurface,
}

fn find_window<C: Component>(state: &State<C>, key: Key) -> Option<&WindowSurface> {
    state.shown.iter().find_map(|shown| match &shown.surface {
        Shell::Window { surface, .. } if shown.leaving.is_none() && shown.key == key => {
            Some(surface.as_ref())
        }
        _ => None,
    })
}

fn install_fullscreen_handler<C: Component + 'static>(
    sender: &Sender<C::Message>,
    weak: &Weak<Runtime<C>>,
    display: &Display,
) {
    let weak_fs = Weak::clone(weak);
    let display_fs = display.clone();
    sender
        .asks()
        .fullscreen_window
        .replace(Some(Rc::new(move |key, fullscreen| {
            let Some(runtime) = weak_fs.upgrade() else {
                return;
            };
            if let Ok(state) = runtime.state.try_borrow()
                && let Some(window) = find_window(&state, key)
            {
                window.set_fullscreen(fullscreen);
                display_fs.flush();
                return;
            }
            let weak_idle = Weak::clone(&weak_fs);
            let display_idle = display_fs.clone();
            meridian_loop::idle(move || {
                let Some(runtime) = weak_idle.upgrade() else {
                    return;
                };
                let state = runtime.state.borrow();
                if let Some(window) = find_window(&state, key) {
                    window.set_fullscreen(fullscreen);
                    display_idle.flush();
                } else {
                    tracing::warn!("no window keyed {key:?} to make fullscreen");
                }
            });
        })));
}

fn find_export_surface<C: Component>(state: &State<C>, target: Option<Key>) -> Option<WlSurface> {
    state.shown.iter().find_map(|shown| match &shown.surface {
        Shell::Window { surface, .. }
            if shown.leaving.is_none()
                && !shown.hidden
                && target.is_none_or(|key| shown.key == key) =>
        {
            Some(surface.wl_surface().clone())
        }
        _ => None,
    })
}

fn export_on_idle<C: Component + 'static>(
    weak: Weak<Runtime<C>>,
    display: Display,
    target: Option<Key>,
    done: Box<dyn FnOnce(Option<Exported>)>,
    retry_if_undescribed: bool,
) {
    meridian_loop::idle(move || {
        let Some(runtime) = weak.upgrade() else {
            return;
        };
        let (described, surface) = {
            let state = runtime.state.borrow();
            (state.described, find_export_surface(&state, target))
        };
        if !described && retry_if_undescribed {
            schedule(&runtime);
            export_on_idle(weak, display, target, done, false);
            return;
        }
        let exported = surface.as_ref().and_then(|surface| display.export(surface));
        done(exported);
    });
}

fn install_export_window_handler<C: Component + 'static>(
    sender: &Sender<C::Message>,
    weak: &Weak<Runtime<C>>,
    display: &Display,
) {
    let weak_export = Weak::clone(weak);
    let display_export = display.clone();
    sender
        .asks()
        .export_window
        .replace(Some(Rc::new(move |target, done| {
            if let Some(runtime) = weak_export.upgrade()
                && let Ok(state) = runtime.state.try_borrow()
                && state.described
                && !runtime.scheduled.get()
            {
                let surface = find_export_surface(&state, target);
                drop(state);
                let exported = surface
                    .as_ref()
                    .and_then(|surface| display_export.export(surface));
                done(exported);
                return;
            }
            export_on_idle(
                Weak::clone(&weak_export),
                display_export.clone(),
                target,
                done,
                true,
            );
        })));
}

impl<C: Component + 'static> Running<C> {
    /// Shows the component `build` makes, given what tells it messages,
    /// once the thread-default main context runs.
    pub fn new(display: &Display, build: impl FnOnce(Sender<C::Message>) -> C) -> Self {
        let running = Rc::new_cyclic(|weak: &Weak<Runtime<C>>| {
            let inbox = Rc::default();
            let wake: Weak<dyn Wake> = weak.clone();
            let sender = Sender::new(Rc::clone(&inbox), wake);
            // An app drawing itself may be sandboxed, or under another
            // desktop: the portal tells it the session's look asynchronously.
            let session = if display.draws_itself() {
                Session::portal_session()
            } else {
                Session::open()
            };
            sender.asks().display.replace(Some(display.clone()));
            install_fullscreen_handler(&sender, weak, display);
            install_export_window_handler(&sender, weak, display);
            let component = build(sender.clone());
            let (asked, heard) = async_channel::unbounded();
            let weak = weak.clone();
            meridian_loop::spawn(async move {
                while let Ok((key, request)) = heard.recv().await {
                    let Some(running) = weak.upgrade() else {
                        break;
                    };
                    running.accessed(key, request);
                }
            });
            let session_choices = session.choices();
            let applied_choices = component.choices(session_choices);
            let clock_24h = session.clock_24h();
            Runtime {
                display: display.clone(),
                session_choices: Cell::new(session_choices),
                applied_choices: Cell::new(applied_choices),
                style: Cell::new(Style::new(applied_choices)),
                clock_24h: Cell::new(clock_24h),
                motion_pace: Cell::new(crate::draw::Pace::default()),
                // The session's fonts are taken as it first draws.
                restyled: Cell::new(true),
                session,
                scheduled: Cell::new(false),
                rendering: Rc::new(Cell::new(false)),
                inbox,
                asked,
                presenting: RefCell::default(),
                showing: Cell::new(false),
                on_showing: RefCell::default(),
                next_wake: RefCell::default(),
                state: RefCell::new(State {
                    component,
                    described: false,
                    shown: Vec::new(),
                    carrying: Vec::new(),
                    told: Vec::new(),
                    subscribed: Subscribed::new(),
                    typesetter: Typesetter::default(),
                }),
                sender,
            }
        });
        let weak = Rc::downgrade(&running);
        display.on_change(move || {
            if let Some(running) = weak.upgrade() {
                schedule(&running);
            }
        });
        let weak = Rc::downgrade(&running);
        // A component can change a choice as it is updated, which the
        // session tells of at once, so the style is made again as it draws.
        running.session.connect_changed(move || {
            if let Some(running) = weak.upgrade() {
                running.restyled.set(true);
                schedule(&running);
            }
        });
        schedule(&running);
        Self(running)
    }

    /// What tells the component messages.
    pub fn sender(&self) -> Sender<C::Message> {
        self.0.sender.clone()
    }

    /// What `read` makes of the component as it is.
    pub fn with<R>(&self, read: impl FnOnce(&C) -> R) -> R {
        read(&self.0.state.borrow().component)
    }

    /// The Wayland surface of the layer shown as `key`, while it is: for
    /// what the compositor is told of a surface by protocols of its own.
    pub fn wl_surface(&self, key: impl Hash) -> Option<WlSurface> {
        let key = Key::of(key);
        self.0
            .state
            .borrow()
            .shown
            .iter()
            .find(|shown| shown.key == key && shown.leaving.is_none())
            .map(|shown| shown.surface.showing().wl_surface().clone())
    }

    /// Brings its first window forward once it is drawn, with `token`, the
    /// one the program was started with.
    pub fn present(&self, token: Option<String>) {
        self.0.presenting.replace(Some(Present { token }));
        schedule(&self.0);
    }

    pub(crate) fn on_showing(&self, changed: impl Fn(bool) + 'static) {
        self.0.on_showing.replace(Some(Box::new(changed)));
    }
}

struct Heard<'a, M> {
    now: Instant,
    typesetter: &'a mut Typesetter,
    told: &'a mut Vec<M>,
    wakes: &'a mut Vec<Instant>,
    clips: &'a mut Vec<Clip>,
    lifts: &'a mut Vec<(Lift<M>, WlSurface)>,
    taking: &'a mut Option<crate::input::Taken>,
    more: &'a mut bool,
    felt: &'a mut Vec<Haptic>,
}

#[derive(Clone, Copy)]
struct On<'a> {
    surface: &'a dyn Showing,
    parent: Option<Parent<'a>>,
    size: (u32, u32),
    content: Place,
    solid: Option<&'a LayerSurface>,
    shows: bool,
    track_arrivals: bool,
    snap_layout: bool,
    snap_on_resize: bool,
    snap_glass_ink: bool,
}

#[cfg(test)]
mod tests;
