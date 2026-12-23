//! Runtime state and low-level surface lifecycle for [`App`](crate::App) and
//! [`Component`](crate::surface::Component).
//!
//! Most applications implement [`App`](crate::App) and launch with
//! [`Program`](crate::Program). Implement [`Component`](crate::surface::Component)
//! when managing layer surfaces, session locks, or custom window chrome directly.

mod context;
mod describe;
mod drawn;
mod runtime;
mod shown;

use std::{
    cell::{Cell, RefCell},
    hash::Hash,
    rc::{Rc, Weak},
    time::Instant,
};

use meridian_canvas::NodeId;
use meridian_motion::Spring;
use meridian_style::{Choices, Session, Style};
use meridian_text::Typesetter;

use wayland_client::protocol::wl_surface::WlSurface;

pub use self::context::Context;
pub(crate) use self::context::WindowFacts;
#[cfg(any(test, feature = "testing"))]
pub(crate) use self::drawn::anchor_of;
use self::{
    describe::{sized, whole},
    runtime::schedule,
};
pub use crate::sender::{Sender, Task, Timer};
use crate::{
    IntoView,
    access::{self, Request},
    carry::Lifted,
    display::Display,
    draw::Ids,
    focus::{Clip, Focus, TextAction},
    haptics::Haptic,
    image::Pixels,
    input::{Fingers, Lift},
    lock::SessionLock,
    outputs::Output,
    picture,
    sender::Wake,
    subscription::{Subscribed, Subscription},
    surface::{
        Bounds, CopyError, CopySurface, IconSurface, KeyboardInteractivity, LayerOptions,
        LayerSurface, LockSurface, Parent, Placement, PopupSurface, Room, Showing, Tint,
        WindowOptions, WindowState, WindowSurface,
    },
    text_input::TextInput,
    tree::{Node, Place},
    view::{Axis, DragPreview, Key, MakesIcon, Modifiers, View},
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

#[derive(Default)]
struct SurfaceRuns {
    close: Option<Rc<dyn Fn()>>,
    state: Option<Rc<dyn Fn(WindowState)>>,
    scale: Option<Rc<dyn Fn(f32)>>,
    output_info: Option<Rc<dyn Fn(Option<Output>)>>,
    made: Option<Box<dyn Fn(WlSurface)>>,
}

/// A surface showing `root`.
#[must_use]
pub struct Surface<M> {
    key: Key,
    role: Role,
    root: View<M>,
    fading: Option<Fading>,
    shown: Option<M>,
    gone: Option<M>,
    output: Option<OnOutput<M>>,
    output_info: Option<OnOutputInfo<M>>,
    scale: Option<OnScale<M>>,
    covered: Option<OnCovered<M>>,
    behind: Option<OnBehind<M>>,
    tint: Option<(u32, OnTint<M>)>,
    made: Option<OnMade<M>>,
    copied: Option<OnCopied<M>>,
    close: Option<M>,
    state: Option<OnState<M>>,
    shortcuts: Option<OnTakenBack<M>>,
    runs: SurfaceRuns,
    hidden: bool,
    style_override: Option<Rc<Style>>,
}

type OnState<M> = Rc<dyn Fn(WindowState) -> M>;

type OnTakenBack<M> = Rc<dyn Fn(Modifiers) -> M>;

type OnCopied<M> = Rc<dyn Fn(Result<Pixels, CopyError>) -> M>;

type OnOutput<M> = Rc<dyn Fn(String) -> M>;
type OnOutputInfo<M> = Rc<dyn Fn(Option<Output>) -> M>;
type OnScale<M> = Rc<dyn Fn(f32) -> M>;
type OnCovered<M> = Rc<dyn Fn(bool) -> M>;
type OnBehind<M> = Rc<dyn Fn(f32) -> M>;
type OnTint<M> = Rc<dyn Fn(Option<meridian_style::Color>) -> M>;

type OnMade<M> = Box<dyn Fn(WlSurface) -> M>;

#[derive(Debug, Clone, Copy)]
struct Fading {
    spring: Spring,
    coming: bool,
    zoom: Option<f32>,
}

impl<M> Surface<M> {
    #[cfg(test)]
    pub(crate) fn into_root(self) -> View<M> {
        self.root
    }
    /// Fading in on `spring` as it first shows. A layer surface no longer
    /// described lets go of the keyboard, the pointer and fingers at once,
    /// and fades out on `spring` before it goes.
    pub fn fading(mut self, spring: Spring) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: true,
            zoom: None,
        });
        self
    }

    /// Fading in on `spring` as it first shows, from `zoom` times its size,
    /// and out to it once no longer described, as [`Surface::fading`].
    pub fn zooming(mut self, spring: Spring, zoom: f32) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: true,
            zoom: Some(zoom),
        });
        self
    }

    /// There at once as it first shows, and going as [`Surface::fading`]
    /// goes.
    pub fn fading_out(mut self, spring: Spring) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: false,
            zoom: None,
        });
        self
    }

    /// Kept while `hidden`, showing nothing and taking no input, with its
    /// view drawn and what it shows asked for all the same: shown again,
    /// it is there complete at once. As it hides, a fading one fades out,
    /// and is told gone once out; it fades in again as it shows.
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Has the component told `message` once it is first drawn, for what
    /// is to change on it from how it first showed.
    pub fn on_shown(mut self, message: M) -> Self {
        self.shown = Some(message);
        self
    }

    /// Has the component told `message` once it is gone, no longer
    /// described: when it fades, after it faded out, by when the compositor
    /// has given the keyboard back to what had it.
    pub fn on_gone(mut self, message: M) -> Self {
        self.gone = Some(message);
        self
    }

    /// Has the component told what `made` makes of its Wayland surface,
    /// each time one is made for it: for what the compositor is told of
    /// a surface by protocols of its own.
    pub fn on_made(mut self, made: impl Fn(WlSurface) -> M + 'static) -> Self {
        self.made = Some(Box::new(made));
        self
    }

    /// Has the component told what `went` makes of the name of the
    /// output a layer surface shows on, each time it goes on another.
    pub fn on_output(mut self, went: impl Fn(String) -> M + 'static) -> Self {
        self.output = Some(Rc::new(went));
        self
    }

    /// Has the component told what `changed` makes of the window's active
    /// [`Output`], whenever it enters another output or that output changes.
    pub fn on_output_info(mut self, changed: impl Fn(Option<Output>) -> M + 'static) -> Self {
        self.output_info = Some(Rc::new(changed));
        self
    }

    /// Has the component told how many of its buffers' pixels a logical
    /// pixel of the surface is, once it shows and each time that changes.
    pub fn on_scale(mut self, changed: impl Fn(f32) -> M + 'static) -> Self {
        self.scale = Some(Rc::new(changed));
        self
    }

    /// Has the component told `message` when a window is asked to close,
    /// by the compositor or as the window it is a dialog of goes: it
    /// closes once no longer described.
    pub fn on_close(mut self, message: M) -> Self {
        self.close = Some(message);
        self
    }

    /// Has a window take every key, the compositor's shortcuts too, and its
    /// component told what `taken_back` makes of the modifiers held as the
    /// compositor takes them back, which it does on a shortcut of its own
    /// until the window is focused again.
    pub fn keeps_shortcuts(mut self, taken_back: impl Fn(Modifiers) -> M + 'static) -> Self {
        self.shortcuts = Some(Rc::new(taken_back));
        self
    }

    /// Has the component told what `changed` makes of how a window is,
    /// each time that changes.
    pub fn on_window_state(mut self, changed: impl Fn(WindowState) -> M + 'static) -> Self {
        self.state = Some(Rc::new(changed));
        self
    }

    pub(crate) fn on_close_run(mut self, run: Rc<dyn Fn()>) -> Self {
        self.runs.close = Some(run);
        self
    }

    pub(crate) fn on_window_state_run(mut self, run: impl Fn(WindowState) + 'static) -> Self {
        self.runs.state = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_scale_run(mut self, run: impl Fn(f32) + 'static) -> Self {
        self.runs.scale = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_output_info_run(mut self, run: impl Fn(Option<Output>) + 'static) -> Self {
        self.runs.output_info = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_made_run(mut self, run: impl Fn(WlSurface) + 'static) -> Self {
        self.runs.made = Some(Box::new(run));
        self
    }

    pub(crate) fn with_style_override(mut self, style: Rc<Style>) -> Self {
        self.style_override = Some(style);
        self
    }
}

pub(crate) fn unfocused_app_style(choices: Choices) -> Option<Rc<Style>> {
    (choices.app && choices.glass_apps && choices.glass_apps_active_only).then(|| {
        Rc::new(Style::new(Choices {
            glass_apps: false,
            ..choices
        }))
    })
}

enum Role {
    Layer(LayerOptions),
    Lock(SessionLock, String),
    Copy((u32, u32), u32),
    Window(WindowOptions),
}

/// A layer surface placed as `options` say, known among the component's
/// others by `key`. A size of 0 along an axis it is not stretched along
/// takes the room its view takes.
pub fn layer<M>(key: impl Hash, options: LayerOptions, root: impl IntoView<M>) -> Surface<M> {
    let root = root.into();
    Surface {
        key: Key::of(key),
        role: Role::Layer(options),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        shortcuts: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

/// A surface never shown, drawing `root` at `size` in logical pixels and
/// copied once at `scale` into what the component is told by `copied`:
/// pixels, or why there are none. It is copied once it is drawn with the
/// pictures it shows read, and once only for as long as it is described
/// at that size and scale.
pub fn copy<M>(
    key: impl Hash,
    size: (u32, u32),
    scale: f64,
    root: impl IntoView<M>,
    copied: impl Fn(Result<Pixels, CopyError>) -> M + 'static,
) -> Surface<M> {
    let root = root.into();
    let scale = (scale * 120.0).round().max(1.0) as u32;
    Surface {
        key: Key::of(key),
        role: Role::Copy(size, scale),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: Some(Rc::new(copied)),
        close: None,
        state: None,
        shortcuts: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

#[cfg(any(test, feature = "testing"))]
pub(crate) struct LaidSurface<M> {
    pub(crate) key: Key,
    pub(crate) size: Option<(f32, f32)>,
    pub(crate) title: Option<String>,
    pub(crate) view: View<M>,
}

impl<M: 'static> Surface<M> {
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn laid_out(mut self, style: &Style) -> LaidSurface<M> {
        self.in_style(style);
        let (size, title) = match &self.role {
            Role::Layer(options) => (options.size, None),
            Role::Window(options) => (options.size, Some(options.title.clone())),
            Role::Copy(size, _) => (*size, None),
            Role::Lock(..) => ((0, 0), None),
        };
        let size = (size.0 > 0 && size.1 > 0).then_some((size.0 as f32, size.1 as f32));
        LaidSurface {
            key: self.key,
            size,
            title,
            view: self.root,
        }
    }

    fn in_style(&mut self, style: &Style) {
        let style = self.style_override.as_deref().unwrap_or(style);
        self.root.in_style(style);
        if let Role::Window(_) = self.role {
            let look = self.root.look_mut();
            if look.fill.is_none() && look.glass.is_none() {
                look.fill = Some(style.dialog.background.into());
            }
            look.foreground
                .get_or_insert(style.dialog.foreground.into());
        }
    }
}

/// A window as `options` say, known among the component's others by
/// `key`. Meridian frames it, draws its shadow and rounds its corners; its
/// view draws the rest. Dragged where nothing in its view takes the press,
/// nor a text field is, it moves. It is filled in the window's color
/// unless its view has a fill or glass of its own.
pub fn window<M>(key: impl Hash, options: WindowOptions, root: impl IntoView<M>) -> Surface<M> {
    window_keyed(Key::of(key), options, root)
}

pub(crate) fn window_keyed<M>(
    key: Key,
    options: WindowOptions,
    root: impl IntoView<M>,
) -> Surface<M> {
    let mut root = root.into();
    root.handlers_mut().backdrop = true;
    Surface {
        key,
        role: Role::Window(options),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        shortcuts: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

/// The surface of `lock` on the output named `output`, covering it: shown
/// once the lock holds, and gone once it is let go of. Views on it show no
/// popovers, as nothing can be shown over a lock.
pub fn lock_surface<M>(
    lock: &SessionLock,
    output: impl Into<String>,
    root: impl IntoView<M>,
) -> Surface<M> {
    let root = root.into();
    let output = output.into();
    Surface {
        key: Key::of(&output),
        role: Role::Lock(lock.clone(), output),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        shortcuts: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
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

struct Carrying<M> {
    lifted: Lifted,
    ended: Option<M>,
    refused: Option<M>,
    detach: Option<M>,
    detached: bool,
    carried_window: Option<Key>,
    turned_down: Rc<Cell<bool>>,
    icon: MakesIcon<M>,
    lifting: DragPreview,
    root: Node<M>,
    gone: Vec<Node<M>>,
    /// What it measured as it was last laid out.
    size: (u32, u32),
    /// Current drag hotspot in logical pixels from the surface's top-left corner.
    hotspot: (i32, i32),
    drawn_once: bool,
    snap_next_draw: bool,
    // Before the surface, as the popups of the others.
    drawn: Drawn,
    surface: IconSurface,
}

fn measure_icon<M>(root: &mut Node<M>, typesetter: &mut Typesetter) -> (u32, u32) {
    let width = whole(root.measure(Axis::Across, None, typesetter).1);
    let height = whole(root.measure(Axis::Down, Some(width as f32), typesetter).1);
    (width, height)
}

const TOUCH_DRAG_CLEARANCE: f32 = 24.0;

fn drag_hotspot(
    (width, height): (u32, u32),
    explicit: Option<meridian_canvas::Point>,
    by_touch: bool,
) -> (i32, i32) {
    let half = |side: u32| (side / 2) as f32;
    let held = explicit.map_or_else(
        || {
            let y = if by_touch {
                height as f32 + TOUCH_DRAG_CLEARANCE
            } else {
                half(height)
            };
            (half(width), y)
        },
        |held| (held.x, held.y),
    );
    (held.0.round() as i32, held.1.round() as i32)
}

impl<M: 'static> Carrying<M> {
    /// Drags `lift` off `origin`, its icon held by its middle unless it
    /// says otherwise: what to tell at once when the drag cannot begin.
    fn lift(
        display: &Display,
        mut lift: Lift<M>,
        origin: &WlSurface,
        typesetter: &mut Typesetter,
        reduced_motion: bool,
    ) -> Result<Self, Option<M>> {
        let surface = IconSurface::new(display);
        let Some(lifted) = display.lift(
            lift.by,
            lift.carried,
            lift.thrown_away,
            lift.detach.is_some(),
            origin,
            surface.wl_surface(),
        ) else {
            return Err(lift.ended);
        };
        lift.lifting.settled = reduced_motion;
        let mut root = Node::new((lift.icon)(&lift.lifting));
        let size = measure_icon(&mut root, typesetter);
        let hotspot = drag_hotspot(size, root.look.held, lift.lifting.by_touch);
        surface.hold_by(hotspot);
        Ok(Self {
            lifted,
            ended: lift.ended,
            refused: lift.refused,
            detach: lift.detach,
            detached: false,
            carried_window: None,
            turned_down: lift.turned_down,
            icon: lift.icon,
            lifting: lift.lifting,
            root,
            gone: Vec::new(),
            size,
            hotspot,
            drawn_once: false,
            snap_next_draw: false,
            drawn: Drawn::default(),
            surface,
        })
    }

    fn follow(&mut self, typesetter: &mut Typesetter) {
        let settled_cookies = self.surface.take_settled();
        if !settled_cookies.is_empty() {
            self.drawn.settle_arrivals(&settled_cookies);
            for &cookie in &settled_cookies {
                self.root.settle_departing(cookie, &mut self.gone);
            }
        }
        let taken = self.lifted.taken();
        let action = self.lifted.action();
        let settled =
            self.lifting.settled || (self.drawn_once && !self.drawn.has_pending_arrivals());
        if taken == self.lifting.taken
            && action == self.lifting.action
            && settled == self.lifting.settled
        {
            return;
        }
        self.lifting.taken = taken;
        self.lifting.action = action;
        self.lifting.settled = settled;
        self.root.update((self.icon)(&self.lifting), &mut self.gone);
        let new_size = measure_icon(&mut self.root, typesetter);
        let new_hotspot = drag_hotspot(new_size, self.root.look.held, self.lifting.by_touch);
        if new_hotspot != self.hotspot {
            self.hotspot = new_hotspot;
            self.surface.hold_by(new_hotspot);
            self.snap_next_draw = true;
        }
        self.size = new_size;
    }

    fn draw_once(&mut self, display: &Display, typesetter: &mut Typesetter, style: &Style) {
        let (width, height) = self.size;
        let on = On {
            surface: &self.surface,
            parent: None,
            size: self.size,
            content: Place {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
            },
            solid: None,
            shows: self.carried_window.is_none(),
            track_arrivals: !self.lifting.settled,
            snap_layout: std::mem::take(&mut self.snap_next_draw),
            snap_on_resize: true,
        };
        self.drawn.draw(
            on,
            &mut self.root,
            &mut self.gone,
            None,
            display,
            typesetter,
            style,
        );
        self.drawn_once = true;
    }

    fn draw(&mut self, display: &Display, typesetter: &mut Typesetter, style: &Style) {
        self.draw_once(display, typesetter, style);
        // `meridian_canvas_v1` omits `settled` for animations replaced, snapped,
        // or destroyed before finishing. If this draw cleared the last pending
        // arrival (or started none), shrink the icon surface immediately.
        if !self.lifting.settled && !self.drawn.has_pending_arrivals() {
            self.follow(typesetter);
            if self.lifting.settled {
                self.draw_once(display, typesetter, style);
            }
        }
    }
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
    told_close: Option<M>,
    told_state: Option<OnState<M>>,
    state: Option<WindowState>,
    told_shortcuts: Option<OnTakenBack<M>>,
    runs: SurfaceRuns,
    access: Option<access::Window>,
    access_keyboard: Option<bool>,
    access_stale: bool,
    access_pushed: Rc<std::cell::Cell<bool>>,
    handle_pushed: Rc<std::cell::Cell<bool>>,
    access_told: Option<(Option<accesskit::NodeId>, access::Origins)>,
    leaving: Option<u32>,
    fading_out: bool,
    left: bool,
    hidden: bool,
    // Before the surface, for the popups open from it.
    drawn: Drawn,
    surface: Shell<M>,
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
    placement: Placement,
    shaped: Option<(Room, (u32, u32), bool)>,
    told: Option<Bounds>,
    dismissed: bool,
    grabs: bool,
    interactive: bool,
    deferred_touch: Option<crate::view::Finger>,
    touch_placed: bool,
    own_drawn: bool,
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
}

impl<M> crate::meridian::LayerEvents<M> for Surface<M> {
    fn on_covered(mut self, covered: impl Fn(bool) -> M + 'static) -> Self {
        self.covered = Some(Rc::new(covered));
        self
    }

    fn on_behind(mut self, behind: impl Fn(f32) -> M + 'static) -> Self {
        self.behind = Some(Rc::new(behind));
        self
    }

    fn on_tint(
        mut self,
        below: u32,
        tint: impl Fn(Option<meridian_style::Color>) -> M + 'static,
    ) -> Self {
        self.tint = Some((below, Rc::new(tint)));
        self
    }
}

#[cfg(test)]
mod tests;
