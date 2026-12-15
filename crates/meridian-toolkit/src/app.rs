//! Runtime state and low-level surface lifecycle for [`App`](crate::App) and
//! [`Component`](crate::surface::Component).
//!
//! Most applications implement [`App`](crate::App) and launch with
//! [`Program`](crate::Program). Implement [`Component`](crate::surface::Component)
//! when managing layer surfaces, session locks, or custom window chrome directly.

mod describe;
mod drawn;
mod runtime;
mod shown;

use std::{
    cell::{Cell, RefCell},
    fmt,
    hash::Hash,
    rc::{Rc, Weak},
    time::Instant,
};

use meridian_canvas::NodeId;
use meridian_motion::Spring;
use meridian_style::{Choices, Session, Style};
use meridian_text::Typesetter;

use wayland_client::protocol::wl_surface::WlSurface;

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
    focus::{Clip, Focus},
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

/// What a component's views are described in.
pub struct Context {
    pub(crate) style: Style,
    pub(crate) window: Option<WindowFacts>,
    pub(crate) size_read: Cell<bool>,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("narrow", &self.narrow())
            .field("scale", &self.scale())
            .field("window_state", &self.window_state())
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct WindowFacts {
    pub(crate) narrow: bool,
    pub(crate) scale: f32,
    pub(crate) size: Option<(f32, f32)>,
    pub(crate) state: WindowState,
    pub(crate) output: Option<Output>,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_floating: bool,
    pub(crate) info_open: bool,
    pub(crate) info_floating: bool,
}

impl Context {
    pub(crate) const fn of(style: &Style) -> Self {
        Self {
            style: *style,
            window: None,
            size_read: Cell::new(false),
        }
    }

    /// The style its surfaces are drawn in.
    pub fn style(&self) -> &Style {
        &self.style
    }

    /// Whether an app's window is too narrow for a panel beside its
    /// page, which then shows one of them at a time; false for a
    /// component.
    pub fn narrow(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.narrow)
    }

    /// How many of its buffers' pixels a logical pixel of an app's window
    /// is, as the compositor last said; 1 before it says.
    pub fn scale(&self) -> f32 {
        self.window.as_ref().map_or(1.0, |window| window.scale)
    }

    /// How wide and tall an app's window was last laid out, once it
    /// has been.
    pub fn size(&self) -> Option<(f32, f32)> {
        self.size_read.set(true);
        self.window.as_ref().and_then(|window| window.size)
    }

    /// The compositor-reported state of an app's window.
    pub fn window_state(&self) -> WindowState {
        self.window
            .as_ref()
            .map(|window| window.state)
            .unwrap_or_default()
    }

    /// The display output the app's window is currently on, if known.
    pub fn output(&self) -> Option<&Output> {
        self.window
            .as_ref()
            .and_then(|window| window.output.as_ref())
    }

    /// Whether the compositor reports the window as suspended (hidden,
    /// minimized, or on another workspace).
    pub fn suspended(&self) -> bool {
        self.window_state().suspended
    }

    /// Whether the window is currently active.
    pub fn active(&self) -> bool {
        self.window_state().active
    }

    /// Whether the window is currently maximized.
    pub fn maximized(&self) -> bool {
        self.window_state().maximized
    }

    /// Whether the window is currently fullscreen.
    pub fn fullscreen(&self) -> bool {
        self.window_state().fullscreen
    }

    /// Whether the leading sidebar is currently visible.
    pub fn sidebar_open(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.sidebar_open)
    }

    /// Whether the leading sidebar overlays the page (false when docked beside it).
    pub fn sidebar_floating(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.sidebar_floating)
    }

    /// Whether the trailing info sidebar is currently visible.
    pub fn info_open(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.info_open)
    }

    /// Whether the trailing info sidebar overlays the page (false when docked beside it).
    pub fn info_floating(&self) -> bool {
        self.window
            .as_ref()
            .is_some_and(|window| window.info_floating)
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
    motion_pace: Cell<f64>,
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
    touch: bool,
    pending_touch: Option<bool>,
    last_compositor_touch: Option<bool>,
}

impl<C: Component> State<C> {
    fn follow_density(&mut self, used_by_touch: Option<bool>, active_press: bool) -> bool {
        if let Some(touch) = used_by_touch {
            self.pending_touch = Some(touch);
        }
        if active_press {
            return false;
        }
        let Some(touch) = self.pending_touch.take() else {
            return false;
        };
        std::mem::replace(&mut self.touch, touch) != touch
    }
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
    root: Option<NodeId>,
    fingers: Fingers,
    focus: Focus,
    text_input: TextInput,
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
            Runtime {
                display: display.clone(),
                session_choices: Cell::new(session_choices),
                applied_choices: Cell::new(applied_choices),
                style: Cell::new(Style::new(applied_choices)),
                motion_pace: Cell::new(1.0),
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
                    touch: display.initial_touch(),
                    pending_touch: None,
                    last_compositor_touch: display.compositor_touch(),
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
    used_by_touch: &'a mut Option<bool>,
    touch: bool,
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
mod tests {
    use super::*;

    struct Dummy;

    impl Component for Dummy {
        type Message = ();
        fn update(&mut self, (): ()) {}
        fn view(&self, _cx: &Context) -> Vec<Surface<()>> {
            Vec::new()
        }
    }

    fn dummy_state() -> State<Dummy> {
        State {
            component: Dummy,
            described: false,
            shown: Vec::new(),
            carrying: Vec::new(),
            told: Vec::new(),
            subscribed: Subscribed::new(),
            typesetter: Typesetter::default(),
            touch: false,
            pending_touch: None,
            last_compositor_touch: None,
        }
    }

    #[test]
    fn follow_density_defers_switch_until_active_presses_finish() {
        let mut state = dummy_state();
        assert!(!state.follow_density(Some(true), true));
        assert!(
            !state.touch,
            "density must not rebuild while finger is down"
        );
        assert!(!state.follow_density(None, true));
        assert!(!state.touch);
        assert!(state.follow_density(None, false));
        assert!(state.touch, "deferred density switch applies on release");
        assert!(!state.follow_density(None, false));

        assert!(!state.follow_density(Some(false), true));
        assert!(state.touch);
        assert!(state.follow_density(None, false));
        assert!(!state.touch);
    }

    #[test]
    fn drag_hotspot_offsets_above_finger_for_touch_and_keeps_explicit() {
        assert_eq!(drag_hotspot((80, 40), None, false), (40, 20));
        assert_eq!(
            drag_hotspot((80, 40), None, true),
            (40, (40.0 + TOUCH_DRAG_CLEARANCE) as i32)
        );
        assert_eq!(
            drag_hotspot(
                (80, 40),
                Some(meridian_canvas::Point { x: 10.0, y: 12.0 }),
                true
            ),
            (10, 12)
        );
    }

    #[test]
    fn hotspot_offset_delta_preserves_screen_anchor_across_shrink() {
        use crate::surface::hotspot_offset_delta;

        let first = hotspot_offset_delta((0, 0), (260, 210));
        assert_eq!(first, (-260, -210));
        let shrink = hotspot_offset_delta((260, 210), (64, 64));
        assert_eq!(shrink, (196, 146));
        assert_eq!((first.0 + shrink.0, first.1 + shrink.1), (-64, -64));
    }

    fn write_wl_string(buf: &mut Vec<u8>, text: &str) {
        let len = text.len() + 1;
        let padded = (len + 3) & !3;
        buf.extend_from_slice(&u32::try_from(len).expect("str len").to_ne_bytes());
        buf.extend_from_slice(text.as_bytes());
        buf.resize(buf.len() + (padded - text.len()), 0);
    }

    fn write_wl_global(
        stream: &mut std::os::unix::net::UnixStream,
        registry: u32,
        name: u32,
        interface: &str,
        version: u32,
    ) {
        use std::io::Write;
        let mut payload = Vec::new();
        payload.extend_from_slice(&name.to_ne_bytes());
        write_wl_string(&mut payload, interface);
        payload.extend_from_slice(&version.to_ne_bytes());
        let size = u32::try_from(8 + payload.len()).expect("msg size");
        let mut msg = Vec::with_capacity(size as usize);
        msg.extend_from_slice(&registry.to_ne_bytes());
        msg.extend_from_slice(&(size << 16).to_ne_bytes());
        msg.extend_from_slice(&payload);
        let _ = stream.write_all(&msg);
    }

    type RecordedOffsets = std::sync::Arc<std::sync::Mutex<Vec<(u32, i32, i32)>>>;

    fn spawn_offset_stub_server() -> (
        std::os::unix::net::UnixStream,
        RecordedOffsets,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{Read, Write};
        let offsets: RecordedOffsets = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let offsets_server = std::sync::Arc::clone(&offsets);
        let (client, mut sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let handle = std::thread::spawn(move || {
            let mut header = [0_u8; 8];
            let mut payload = Vec::new();
            let mut reg_id = None;
            while sock.read_exact(&mut header).is_ok() {
                let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
                let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
                let size = (word >> 16) as usize;
                let opcode = word & 0xFFFF;
                if size < 8 {
                    break;
                }
                payload.resize(size - 8, 0);
                if sock.read_exact(&mut payload).is_err() {
                    break;
                }
                if object == 1 && opcode == 1 && payload.len() >= 4 {
                    let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    reg_id = Some(reg);
                    for (id, iface, ver) in [
                        (1, "wl_compositor", 5),
                        (2, "xdg_wm_base", 3),
                        (3, "meridian_canvas_manager_v1", 1),
                        (4, "wl_seat", 5),
                        (5, "wl_data_device_manager", 3),
                    ] {
                        write_wl_global(&mut sock, reg, id, iface, ver);
                    }
                } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                    let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    let mut reply = Vec::with_capacity(24);
                    reply.extend_from_slice(&cb.to_ne_bytes());
                    reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                    reply.extend_from_slice(&0_u32.to_ne_bytes());
                    reply.extend_from_slice(&1_u32.to_ne_bytes());
                    reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                    reply.extend_from_slice(&cb.to_ne_bytes());
                    let _ = sock.write_all(&reply);
                } else if Some(object) != reg_id && opcode == 10 && payload.len() == 8 {
                    let dx = i32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    let dy = i32::from_ne_bytes([payload[4], payload[5], payload[6], payload[7]]);
                    offsets_server
                        .lock()
                        .expect("offsets")
                        .push((object, dx, dy));
                }
            }
        });
        (client, offsets, handle)
    }

    fn shrinking_drag_lift() -> Lift<()> {
        use crate::{
            Widget, WidgetInput, WidgetLayout, WidgetMotion,
            view::{Align, DropData, Insets, empty},
        };
        let icon: MakesIcon<()> = Rc::new(|preview: &DragPreview| {
            let (side_w, side_h, origin_x, origin_y, hx, hy) = if preview.settled {
                (100.0, 100.0, 20.0, 20.0, 50.0, 50.0)
            } else {
                (300.0, 240.0, 150.0, 110.0, 180.0, 140.0)
            };
            let card = empty()
                .min_size(60.0, 60.0)
                .margin(Insets {
                    top: origin_y,
                    left: origin_x,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
                .animate(meridian_motion::Spring::SWIFT)
                .enter_from(-90.0, -60.0, 1)
                .key(1);
            crate::overlay![card]
                .min_size(side_w, side_h)
                .max_width(side_w)
                .max_height(side_h)
                .drag_hotspot(hx, hy)
                .into()
        });
        Lift {
            carried: DropData::Files(vec!["file:///tmp/a".into(), "file:///tmp/b".into()]),
            thrown_away: false,
            icon,
            lifting: DragPreview {
                taken: false,
                action: None,
                settled: false,
                from: (30.0, 30.0),
                size: (60.0, 60.0),
                cell: Some(0),
                fellows: Vec::new(),
                by_touch: false,
            },
            ended: None,
            refused: None,
            detach: None,
            turned_down: Rc::new(Cell::new(false)),
        }
    }

    #[test]
    fn carrying_shrinks_icon_surface_and_shifts_offset_after_arrival_settles() {
        use crate::surface::Shared as SurfaceShared;

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, offsets, server) = spawn_offset_stub_server();
        let display = Display::from_socket(client).expect("display");
        let shared = display.shared();
        let origin = shared
            .globals
            .compositor
            .create_surface(&shared.handle, SurfaceShared::default());
        {
            let mut heard = shared.heard.borrow_mut();
            let seat = heard.seats[0].clone();
            heard.pressed = Some((seat, 1));
        }

        let mut typesetter = Typesetter::default();
        let style = Style::new(meridian_style::Choices::default());
        let mut carrying = Carrying::lift(
            &display,
            shrinking_drag_lift(),
            &origin,
            &mut typesetter,
            false,
        )
        .expect("carrying lift");
        assert_eq!(carrying.size, (300, 240));
        assert_eq!(carrying.hotspot, (180, 140));
        assert!(!carrying.lifting.settled);

        carrying.draw(&display, &mut typesetter, &style);
        display.roundtrip();
        assert!(carrying.drawn.has_pending_arrivals());

        let icon_id = wayland_client::Proxy::id(carrying.surface.wl_surface()).protocol_id();
        let offsets_for_icon = || -> Vec<(i32, i32)> {
            offsets
                .lock()
                .expect("offsets")
                .iter()
                .filter(|&&(id, _, _)| id == icon_id)
                .map(|&(_, x, y)| (x, y))
                .collect()
        };
        assert_eq!(offsets_for_icon(), [(-180, -140)]);

        let pending = carrying.drawn.pending_arrival_cookies();
        carrying.surface.push_settled_for_test(&pending);
        carrying.follow(&mut typesetter);
        assert!(carrying.lifting.settled);
        assert_eq!(carrying.size, (100, 100));
        assert_eq!(carrying.hotspot, (50, 50));
        assert!(carrying.snap_next_draw);

        carrying.draw(&display, &mut typesetter, &style);
        display.roundtrip();
        let all_offsets = offsets_for_icon();
        assert_eq!(all_offsets, [(-180, -140), (130, 90)]);
        let cumulative = all_offsets
            .iter()
            .fold((0, 0), |(ax, ay), &(dx, dy)| (ax + dx, ay + dy));
        assert_eq!(cumulative, (-50, -50));

        let reduced = Carrying::lift(
            &display,
            shrinking_drag_lift(),
            &origin,
            &mut typesetter,
            true,
        )
        .expect("reduced motion lift");
        assert!(reduced.lifting.settled);
        assert_eq!(reduced.size, (100, 100));
        assert_eq!(reduced.hotspot, (50, 50));

        drop(carrying);
        drop(reduced);
        drop(origin);
        drop(display);
        server.join().expect("server thread");
    }

    fn test_drag_lift(icon: MakesIcon<()>) -> Lift<()> {
        Lift {
            carried: crate::view::DropData::Files(vec!["file:///tmp/a".into()]),
            thrown_away: false,
            icon,
            lifting: DragPreview {
                taken: false,
                action: None,
                settled: false,
                from: (30.0, 30.0),
                size: (60.0, 60.0),
                cell: Some(0),
                fellows: Vec::new(),
                by_touch: false,
            },
            ended: None,
            refused: None,
            detach: None,
            turned_down: Rc::new(Cell::new(false)),
        }
    }

    fn shrinking_drag_preview(preview: &DragPreview, content: crate::View<()>) -> crate::View<()> {
        use crate::{WidgetInput, WidgetLayout};

        let (side_w, side_h, hx, hy) = if preview.settled {
            (100.0, 100.0, 50.0, 50.0)
        } else {
            (300.0, 240.0, 180.0, 140.0)
        };
        crate::overlay![content]
            .min_size(side_w, side_h)
            .max_width(side_w)
            .max_height(side_h)
            .drag_hotspot(hx, hy)
            .into()
    }

    fn opacity_replace_drag_icon(phase: Rc<Cell<u8>>) -> MakesIcon<()> {
        use crate::{
            Widget, WidgetLayout, WidgetLook, WidgetMotion,
            view::{Align, Insets, empty},
        };

        Rc::new(move |preview: &DragPreview| {
            let (origin_x, origin_y) = if preview.settled {
                (20.0, 20.0)
            } else {
                (150.0, 110.0)
            };
            let opacity = if phase.get() == 1 { 0.6 } else { 1.0 };
            let content = empty()
                .min_size(60.0, 60.0)
                .margin(Insets {
                    top: origin_y,
                    left: origin_x,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
                .opacity(opacity)
                .animate(meridian_motion::Spring::SWIFT)
                .enter_from(-90.0, -60.0, 1)
                .enter_opacity(0.0, 1)
                .key(1);
            shrinking_drag_preview(preview, content)
        })
    }

    fn unmount_drag_icon(unmounted: Rc<Cell<bool>>) -> MakesIcon<()> {
        use crate::{
            Widget, WidgetLayout, WidgetMotion,
            view::{Align, empty},
        };

        Rc::new(move |preview: &DragPreview| {
            let content = if unmounted.get() {
                empty().min_size(60.0, 60.0).key(2)
            } else {
                empty()
                    .min_size(60.0, 60.0)
                    .align(Align::Start, Align::Start)
                    .enter_from(-90.0, -60.0, 1)
                    .key(1)
            };
            shrinking_drag_preview(preview, content)
        })
    }

    #[test]
    fn carrying_shrinks_when_mid_arrival_rebuild_replaces_or_unmounts_arriving_node() {
        use crate::surface::Shared as SurfaceShared;

        let _loop = meridian_loop::Loop::new().expect("loop");
        let (client, _offsets, server) = spawn_offset_stub_server();
        let display = Display::from_socket(client).expect("display");
        let shared = display.shared();
        let origin = shared
            .globals
            .compositor
            .create_surface(&shared.handle, SurfaceShared::default());
        {
            let mut heard = shared.heard.borrow_mut();
            let seat = heard.seats[0].clone();
            heard.pressed = Some((seat, 1));
        }

        let phase = Rc::new(Cell::new(0u8));
        let mut typesetter = Typesetter::default();
        let style = Style::new(meridian_style::Choices::default());
        let mut carrying = Carrying::lift(
            &display,
            test_drag_lift(opacity_replace_drag_icon(Rc::clone(&phase))),
            &origin,
            &mut typesetter,
            false,
        )
        .expect("carrying lift");
        carrying.draw(&display, &mut typesetter, &style);
        assert_eq!(carrying.drawn.pending_arrival_cookies().len(), 2);

        phase.set(1);
        carrying
            .root
            .update((carrying.icon)(&carrying.lifting), &mut carrying.gone);
        carrying.draw(&display, &mut typesetter, &style);
        assert!(!carrying.lifting.settled);
        let remaining = carrying.drawn.pending_arrival_cookies();
        assert_eq!(remaining.len(), 1);

        carrying.surface.push_settled_for_test(&remaining);
        carrying.follow(&mut typesetter);
        assert!(carrying.lifting.settled);
        assert_eq!(carrying.size, (100, 100));
        assert_eq!(carrying.hotspot, (50, 50));

        let unmounted = Rc::new(Cell::new(false));
        let mut unmounting = Carrying::lift(
            &display,
            test_drag_lift(unmount_drag_icon(Rc::clone(&unmounted))),
            &origin,
            &mut typesetter,
            false,
        )
        .expect("unmounting lift");
        unmounting.draw(&display, &mut typesetter, &style);
        assert_eq!(unmounting.drawn.pending_arrival_cookies().len(), 1);
        unmounted.set(true);
        unmounting
            .root
            .update((unmounting.icon)(&unmounting.lifting), &mut unmounting.gone);
        unmounting.draw(&display, &mut typesetter, &style);
        assert!(unmounting.lifting.settled);
        assert!(!unmounting.drawn.has_pending_arrivals());
        assert_eq!(unmounting.size, (100, 100));
        assert_eq!(unmounting.hotspot, (50, 50));

        drop(unmounting);
        drop(carrying);
        drop(origin);
        drop(display);
        server.join().expect("server thread");
    }

    #[test]
    fn placement_applies_touch_clearance_for_point_menus() {
        let mut typesetter = Typesetter::default();
        let (pdx, pdy) = crate::menu::FROM_POINT;
        let (tdx, tdy) = crate::menu::FROM_POINT_TOUCH;
        let anchor = (100, 100, 1, 1);

        // Even while thread-local touch density is active, an explicit pointer
        // context menu keeps pointer clearance instead of reading thread-local state.
        crate::density::with_touch(true, || {
            let mut pointer_pop = crate::tree::Popover::<()>::context_menu(
                crate::view::empty(),
                (0.0, 0.0),
                false,
                None,
            );
            let pointer_place =
                describe::placement(&mut pointer_pop, anchor, (800, 600), &mut typesetter, false);
            assert_eq!(
                pointer_place.anchor,
                (
                    100 - pdx as i32,
                    100 - pdy as i32,
                    1 + 2 * pdx as i32,
                    1 + 2 * pdy as i32,
                )
            );
        });

        let mut touch_pop = crate::tree::Popover::<()>::context_menu(
            crate::view::empty(),
            (0.0, 0.0),
            false,
            Some(crate::view::Finger::Touch(0)),
        );
        let touch_place =
            describe::placement(&mut touch_pop, anchor, (800, 600), &mut typesetter, true);
        assert_eq!(
            touch_place.anchor,
            (
                100 - tdx as i32,
                100 - tdy as i32,
                1 + 2 * tdx as i32,
                1 + 2 * tdy as i32,
            )
        );
    }

    #[test]
    fn pointer_menu_flips_inward_near_parent_edges() {
        use crate::{
            WidgetLayout,
            view::{Align, Side, empty},
        };

        let mut typesetter = Typesetter::default();
        let make_menu = || {
            let mut pop = crate::tree::Popover::<()>::context_menu(
                empty().min_size(180.0, 140.0),
                (0.0, 0.0),
                false,
                None,
            );
            pop.options.pointer = true;
            pop
        };

        // Plenty of room right and below: stays Start / Bottom.
        let center = describe::placement(
            &mut make_menu(),
            (100, 100, 1, 1),
            (800, 600),
            &mut typesetter,
            false,
        );
        assert_eq!((center.align, center.side), (Align::Start, Side::Bottom));

        // Near right edge of parent window: flips horizontally to Align::End.
        let near_right = describe::placement(
            &mut make_menu(),
            (740, 100, 1, 1),
            (800, 600),
            &mut typesetter,
            false,
        );
        assert_eq!(
            (near_right.align, near_right.side),
            (Align::End, Side::Bottom)
        );

        // Near bottom-right corner: flips both inward.
        let near_bottom_right = describe::placement(
            &mut make_menu(),
            (740, 560, 1, 1),
            (800, 600),
            &mut typesetter,
            false,
        );
        assert_eq!(
            (near_bottom_right.align, near_bottom_right.side),
            (Align::End, Side::Top)
        );

        // Narrow parent where neither side fits inside parent bounds: does not flip off left edge.
        let narrow = describe::placement(
            &mut make_menu(),
            (120, 80, 1, 1),
            (200, 160),
            &mut typesetter,
            false,
        );
        assert_eq!((narrow.align, narrow.side), (Align::Start, Side::Bottom));

        // Explicit End / Top near top-left edge flips back to Start / Bottom.
        let mut reverse_menu = make_menu();
        reverse_menu.options.align = Align::End;
        reverse_menu.side = Side::Top;
        let near_top_left = describe::placement(
            &mut reverse_menu,
            (40, 40, 1, 1),
            (800, 600),
            &mut typesetter,
            false,
        );
        assert_eq!(
            (near_top_left.align, near_top_left.side),
            (Align::Start, Side::Bottom)
        );
    }
}
