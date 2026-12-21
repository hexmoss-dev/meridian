use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context;
use calloop::{
    EventLoop, Interest, LoopHandle, Mode, PostAction, channel,
    generic::Generic,
    ping,
    timer::{TimeoutAction, Timer},
};
use wayland_protocols::xdg::toplevel_drag::v1::server::xdg_toplevel_drag_v1::XdgToplevelDragV1;
use wayland_server::{
    Client, Display, DisplayHandle, ListeningSocket,
    backend::{ClientData, ClientId, DisconnectReason},
    protocol::wl_surface::WlSurface,
};

use crate::{
    animation::{Animated, Kind, Motion, Pose, Spring},
    backend::{
        Backend,
        flip_log::FlipLog,
        gpu::{LossAction, Recovery},
        headless::Headless,
        nested::Nested,
        tty::Tty,
    },
    capture::Captures,
    clock,
    config::{BackendKind, Config, SettingsSource},
    control::{ControlSocket, Reply, Subscriber},
    cursor::{Cursor, CursorImage},
    curtain::Curtain,
    eis::Eis,
    geometry::{Logical, Point},
    glass::Glass,
    global_shortcuts::GlobalShortcuts,
    hdr::{self, Hdr},
    idle::Idle,
    input_capture::InputCapture,
    keyboard::SuperTap,
    layers::LayerSurface,
    lock::Locked,
    night_light::{self, Warmth},
    outputs::{
        Head, Output, gamma::GammaControls, management::OutputManagement, power::PowerManagement,
    },
    overview::Overview,
    performance::Performance,
    pointer::HotCorner,
    priority::Priority,
    render::snapshot::Snapshot,
    scratchpad::Scratchpad,
    screen_time::{self, ScreenTime},
    seat::{
        Seat,
        keyboard::{Keycode, XkbConfig},
        serials::Serials,
        tablet::Tablets,
    },
    session::{self, DesktopSession, ShellActions},
    settings::{Desktop, Input, KeyboardLayout, Wallpaper, Watcher, WindowButton},
    snap_layouts::SnapLayouts,
    spawner::{self, Spawner},
    switcher::Switcher,
    tablet::Pen,
    text_input::{self, TextInput},
    theme_fade::ThemeFade,
    tiling::Snapping,
    toplevels::{Dock, Toplevels},
    touch::Finger,
    wallpaper::{self, Picture},
    window::{Window, WindowId},
    window_sizes::WindowSizes,
    workspaces::{WorkspaceList, Workspaces},
    x11::{X11Display, Xwayland},
};

mod frame;
mod settings;
mod spawn;

/// The frame clock's tick while no output has a refresh rate.
pub(crate) const FRAME: Duration = Duration::from_micros(16_667);
/// How long a window fitted above the on-screen keyboard shows as it was,
/// at most, waiting for its client to draw at the new size.
const UNTIL_DRAWN: Duration = Duration::from_secs(1);

/// Everything Meridian knows, handed to every callback of its event loop.
pub struct State {
    pub display: DisplayHandle,
    pub(crate) killed_clients: channel::Sender<ClientId>,
    stopped: Cell<bool>,
    startup_status: Cell<u8>,
    pub loop_handle: LoopHandle<'static, State>,
    pub started: Instant,
    /// The Wayland clients connected, Xwayland's own aside.
    pub clients: Arc<AtomicUsize>,
    last_frame: Instant,
    next_frame: Option<Instant>,
    frame_asked: Option<Instant>,
    pub(crate) hidden_told: Instant,
    pub(crate) timed: Vec<crate::pacing::Timed>,
    pub(crate) timed_wake: Option<Instant>,
    pub(crate) fifo_surfaces: usize,
    pub(crate) unfinished: Vec<Client>,
    pointer_drawn: Point<f64, Logical>,
    pub(crate) trail: crate::trail::Trail,
    pointer_told: Point<f64, Logical>,
    pc_pointer_told: Option<Point<f64, Logical>>,
    early_frame: bool,
    pub backend: Backend,
    gpu_recovery: Recovery,
    idle_warming: frame::IdleWarming,
    pub(crate) dmabuf_imports: crate::dmabuf::Preimported,
    icon_wake: meridian_renderer::icon::Wake,
    pub shell: Shell,
    pub seat: Seat,
    /// The titlebar button the pointer went down on.
    pub pressed_button: Option<(WindowId, WindowButton)>,
    /// The titlebar last clicked, and when, for telling a double click.
    pub last_titlebar_click: Option<(WindowId, Instant)>,
    pub hot_corner: HotCorner,
    /// Scrolled with Super held towards the next workspace, or back, in
    /// workspaces, short of one.
    pub workspace_scroll: f64,
    pub(crate) swipe: Option<crate::gestures::Swipe>,
    pub(crate) pinch: Option<crate::gestures::Pinch>,
    /// Toplevel drags clients made, and the one whose drag is on.
    pub toplevel_drags: Vec<XdgToplevelDragV1>,
    pub carried: Option<XdgToplevelDragV1>,
    pub socket_name: Option<OsString>,
    /// Set for everything Meridian runs.
    pub environment: Vec<(OsString, OsString)>,
    pub fonts: crate::fonts::Fonts,
    /// Kept over the wallpaper the settings ask for.
    pub own_wallpaper: Option<Wallpaper>,
    /// Kept over the keyboard layouts the settings ask for.
    pub own_keyboard_layout: Option<KeyboardLayout>,
    /// The shortcuts the settings name run, unless the config says none do.
    pub shortcuts: bool,
    /// Displays are held at the color depth the settings say, unless the
    /// config says to keep the one found.
    pub sets_depth: bool,
    /// Keys whose press a shortcut took, so their release is kept too.
    pub taken_keys: HashSet<Keycode>,
    pub waking: crate::waking::Waking,
    pub super_tap: SuperTap,
    pub shell_actions: ShellActions,
    /// The power button, while Meridian holds it from logind.
    pub power_key: Option<crate::power_key::PowerKey>,
    pub(crate) power_held: Option<crate::power_key::PowerHeld>,
    pub(crate) lid: crate::lid::Lid,
    pub control: Option<ControlSocket>,
    /// Being the desktop session, when it is.
    pub session: Option<DesktopSession>,
    /// Whether the session's start and end are heard.
    pub sounds: bool,
    /// Xwayland, while it runs.
    pub x11: Option<Xwayland>,
    /// The X11 display held for the session, Xwayland running on it or not.
    pub x11_display: Option<X11Display>,
    /// Following the session's settings, unless they are fixed.
    pub settings: Option<Watcher>,
    style_replies: VecDeque<Reply>,
    /// The windows the last frame had out of sight, drawing at a crawl.
    pub out_of_sight: Vec<WindowId>,
    pub waits: Waits,
    pub subscribers: Vec<Subscriber>,
    pub(crate) told: crate::events::Told,
    /// The keyboard's layouts and the one in use, as subscribers were last
    /// told.
    pub told_layout: Option<(Vec<String>, usize)>,
    /// The layer surface last pressed on, which has the keyboard while it
    /// takes it and no window is focused since.
    pub layer_focus: Option<LayerSurface>,
    /// Fingers down, by the seat's touch ID.
    pub touches: HashMap<u32, Finger>,
    /// Touchscreens there are, which the seat has touch for.
    pub touchscreens: usize,
    pub(crate) sensors: crate::sensors::Sensors,
    pub(crate) display_pens: HashSet<String>,
    pub(crate) finger_places: HashMap<u32, Point<f64, Logical>>,
    pub(crate) pending_touch_frame: Vec<crate::touch::PendingTouchEvent>,
    pub(crate) touch_pending_gen: u64,
    pub(crate) dark_taps: crate::dark_taps::DarkTaps,
    pub(crate) pointer_away: bool,
    pub(crate) pointer_home: Option<Point<f64, Logical>>,
    pub(crate) touch_gesture: Option<crate::touch_gestures::TouchGesture>,
    pub(crate) devices: Vec<(String, crate::control::DeviceInfo)>,
    pub pen: Pen,
    /// CPU time and graphics memory prioritized for the focused app, where
    /// the system lets them be.
    pub priority: Option<Priority>,
    /// Starts what Meridian runs, once the loop runs at realtime priority.
    pub spawner: Option<Spawner>,
    /// Where pictures are handed back once loaded.
    pub pictures: channel::Sender<(String, Option<Arc<Picture>>)>,
    /// What the wallpaper's pictures were last read for.
    pub wallpaper_asked: wallpaper::Asked,
    /// Where they are kept scaled to the displays, if anywhere.
    pub wallpaper_copies: Option<std::path::PathBuf>,
    /// Where large buffers in memory are read as they are committed; none
    /// where they are read as frames are drawn.
    pub shm_reader: Option<crate::shm::Reader>,

    pub shortcut_inhibitors: crate::seat::shortcuts_inhibit::ShortcutInhibitors,
    pub frame_takers:
        Vec<crate::protocols::frames::meridian_output_frames_v1::MeridianOutputFramesV1>,
    pub stream_session: Option<crate::stream_session::StreamSession>,
    pub pointer_held_told: bool,
    pub tablets: Tablets,
    pub selections: crate::selection::Selections,
    pub activation: crate::activation::Tokens,
    pub(crate) autostart: crate::autostart::Autostart,
    pub exports: crate::foreign::Exports,
    /// Every display the backend drives, in the layout or not.
    pub heads: Vec<Head>,
    pub output_management: OutputManagement,
    pub power: PowerManagement,
    pub gamma: GammaControls,
    pub idle: Idle,
    pub eis: Eis,
    pub global_shortcuts: GlobalShortcuts,
    pub haptics: crate::haptics::Haptics,
    pub input_capture: InputCapture,
    pub hdr: Hdr,
    pub color_followers: crate::color::management::Followers,
    pub captures: Captures,
    pub toplevels: Toplevels,
    pub dock: Dock,
    pub workspace_list: WorkspaceList,
    /// The button whose press only closed the menus, and whose release goes
    /// nowhere either.
    pub closing_press: Option<u32>,
    #[cfg(test)]
    pub(crate) refresh_policy_checks: usize,
}

/// The windows and outputs, apart from the rest so that rendering can borrow
/// them while the backend is borrowed too.
#[derive(Debug, Default)]
pub struct Shell {
    /// Bottom to top.
    pub windows: Vec<Window>,
    /// Windows gone, still fading out, bottom to top.
    pub closing: Vec<Closing>,
    /// Menus and icons of drags gone, fading out, bottom to top.
    pub leaving: Vec<Leaving>,
    /// Mapped windows, most recently focused first; minimized ones at the
    /// back.
    pub focus_order: Vec<WindowId>,
    /// Left to right.
    pub outputs: Vec<Output>,
    /// Outputs in the layout turned dark.
    pub unlit: Vec<Output>,
    /// Layer surfaces kept on the primary display, while no display is on.
    pub unplaced_layers: Vec<LayerSurface>,
    /// While a locker holds the session, nothing else is shown or reached.
    pub locked: Option<Locked>,
    /// The display a stream shows the session on, the only one that shows it
    /// while there is one.
    pub stream_display: Option<Output>,
    /// Other machines' displays streamed here, each on a workspace of its own.
    pub streams: crate::stream_workspaces::Streams,
    /// Where the pointer is, in the layout.
    pub pointer: Point<f64, Logical>,
    /// Pointer shown on lit physical monitors while a stream holds the session.
    pub pc_pointer: Option<PcPointer>,
    /// What a client drags, drawn at the pointer, or at the finger carrying
    /// the drag while one does.
    pub drag_icon: Option<DragIcon>,
    pub drag_finger: Option<(u32, Point<f64, Logical>)>,
    /// X11 menus and tooltips shown, bottom to top, drawn over the windows
    /// where they put themselves.
    pub x11_menus: Vec<crate::xwayland::X11Window>,
    /// Apps' text fields and the input method typing into them.
    pub text_input: TextInput,
    /// The wallpaper as drawn, and the URI of the picture wanted, which
    /// takes its place once decoded.
    pub wallpaper: wallpaper::Shown,
    pub picture_uri: Option<String>,
    /// The wallpaper as it was, fading into the one it changed to.
    pub wallpaper_fade: Option<wallpaper::Fade>,
    pub desktop: Desktop,
    /// Whether any active window rule sets a per-app refresh-rate cap.
    pub has_refresh_cap_rules: bool,
    pub workspaces: Workspaces,
    pub scratchpad: Scratchpad,
    /// The windows spread out to pick one from, and while they go back.
    pub overview: Option<Overview>,
    /// The button turning the display held by the rotation lock once.
    pub rotate_button: crate::sensors::rotation::RotateButton,
    /// How far the dock's plate at rest reaches up from the bottom of its
    /// output, as the dock tells: none while it is not there.
    pub dock_reach: i32,
    /// When a gauge measuring what is behind a canvas wants a frame.
    pub gauge_due: Option<Instant>,
    /// Surfaces with glass, whether or not any of them is glass now.
    pub glazed: Vec<WlSurface>,
    /// Surfaces given a canvas, whether or not they still have it.
    pub canvases: Vec<WlSurface>,
    /// Commits of canvases that show held back until their icons are drawn.
    pub unready_canvases: Vec<crate::canvas::Unready>,
    pub cursor: Cursor,
    /// A window held against an output's edge, and where it goes dropped.
    pub snapping: Option<Snapping>,
    /// The pointer on a maximize button, and the layouts under it; and
    /// those let go of, fading out.
    pub snap_layouts: Option<SnapLayouts>,
    pub snap_layouts_leaving: Option<SnapLayouts>,
    /// Alt+Tab's row of windows, while its modifiers are held; and the one
    /// let go of, fading out.
    pub switcher: Option<Switcher>,
    pub switcher_leaving: Option<Switcher>,
    pub on_screen_keyboard: crate::on_screen_keyboard::OnScreenKeyboard,
    /// The bar brought in over a fullscreen window, while it shows.
    pub bar_reveal: Option<crate::bar_reveal::BarReveal>,
    pub text_loupe: crate::text_loupe::TextLoupe,
    pub color_loupe: crate::render::CardIds,
    pub screen_loupe: crate::screen_loupe::ScreenLoupe,
    /// The arrow a finger going back from a side draws.
    /// The outputs as they were before the look changed, fading away.
    pub theme_fade: Option<ThemeFade>,
    /// Live spring for `desktop.look.corner_scale` across corner-size changes.
    pub corner_scale: Option<Animated>,
    /// Clients that did not draw during the last change of style, until
    /// they draw during one.
    pub style_silent: Vec<ClientId>,
    /// Black over everything, as the session starts, comes back or ends.
    pub curtain: Option<Curtain>,
    /// The displays dimmed before they turn off when idle.
    pub idle_dim: Option<crate::idle_dim::IdleDim>,
    pub performance: Performance,
    /// Sets the text of Meridian's own titles and cards.
    pub typesetter: crate::typeset::Typesetter,
    pub screen_time: ScreenTime,
    pub window_sizes: WindowSizes,
    pub disk: crate::disk::Disk,
    pub warmth: Warmth,
    /// Where a game that locked the pointer wants it once it lets go, in
    /// the layout.
    pub pointer_hint: Option<(WlSurface, Point<f64, Logical>)>,
    /// What is being picked, and who asked for it.
    pub pick: Option<(crate::picking::Pick, Option<Reply>)>,
    next_window: u32,
}

#[derive(Debug, Clone)]
pub struct PcPointer {
    pub location: Point<f64, Logical>,
    pub image: crate::cursor::CursorImage,
}

#[derive(Debug)]
pub struct DragIcon {
    pub surface: WlSurface,
    /// From the pointer to the surface, moved as the client attaches its
    /// buffers with an offset.
    pub offset: Point<i32, Logical>,
    /// Where the pointer took it from, which it goes back to when nothing
    /// takes the drag; nowhere when what nothing takes is thrown away.
    pub home: Option<Point<f64, Logical>>,
}

/// A surface that is gone, a menu or the icon of a drag, as it showed last.
#[derive(Debug)]
pub struct Leaving {
    pub snapshot: Snapshot,
    pub motion: Motion,
    /// Its surface's glass, which fades with it, and where the surface is
    /// in the snapshot.
    pub glass: Option<(Glass, Point<i32, Logical>)>,
    /// The window it was a menu of, which it stays right over; over
    /// everything otherwise.
    pub over: Option<WindowId>,
    /// The surface it was a menu from: another menu from there showing
    /// takes its place at once, as a menu bar's do.
    pub menu_of: Option<WlSurface>,
}

/// A window that is gone, as it showed last.
#[derive(Debug)]
pub struct Closing {
    pub snapshot: Snapshot,
    pub motion: Motion,
    /// The window it stays under; on top of all when none, or once that
    /// one is gone too.
    pub under: Option<WindowId>,
    /// Of a window kept out of captures, which leave it out.
    pub kept_out: bool,
}

impl Shell {
    pub fn new(desktop: Desktop) -> Self {
        let mut workspaces = Workspaces::default();
        workspaces.tidy(desktop.workspaces, |_| false);
        let mut cursor = Cursor::default();
        cursor.set_theme(&desktop.look.cursor_theme, desktop.look.cursor_size);
        let has_refresh_cap_rules = desktop
            .window_rules
            .iter()
            .any(|rule| rule.refresh_cap.is_some());
        Self {
            wallpaper: wallpaper::Shown {
                look: desktop.look.wallpaper.clone(),
                ..wallpaper::Shown::default()
            },
            desktop,
            has_refresh_cap_rules,
            workspaces,
            scratchpad: Scratchpad::default(),
            cursor,
            ..Self::default()
        }
    }

    /// A motion starting now, when animations are on.
    pub fn motion(&self, kind: Kind, from: Pose, to: Option<Pose>) -> Option<Motion> {
        self.desktop.animations.enabled.then(|| {
            Motion::new(
                kind,
                from,
                to,
                Instant::now(),
                self.desktop.animations.speed,
            )
            .calmed(self.desktop.animations.reduced)
        })
    }

    /// Live animated corner scale while a corner-size spring is in flight.
    pub fn live_corner_scale(&self, now: Instant) -> Option<f32> {
        self.corner_scale
            .filter(|scale| !scale.done(now))
            .map(|scale| scale.value(now).max(0.0) as f32)
    }

    /// Current corner scale, smoothly animated across appearance changes.
    pub fn corner_scale(&self, now: Instant) -> f32 {
        self.live_corner_scale(now)
            .unwrap_or(self.desktop.look.corner_scale)
    }

    /// Whether anything is still on its way.
    pub fn animating(&self) -> bool {
        self.moving(Self::canvases_animating)
    }

    /// Earliest wakeup for overlays waiting out a delayed-show threshold.
    pub fn next_show_at(&self, now: Instant) -> Option<Instant> {
        let switcher = self
            .switcher
            .as_ref()
            .and_then(|switcher| switcher.shows_at(now));
        let layouts = self
            .snap_layouts
            .as_ref()
            .and_then(|layouts| layouts.shows_at(now));
        match (switcher, layouts) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Whether anything is still on its way to rest; not what goes on
    /// until its client ends it, as a caret blinks or a spinner turns.
    pub fn settling(&self) -> bool {
        self.moving(Self::canvases_settling)
    }

    fn moving(&self, canvases: fn(&Self) -> bool) -> bool {
        !self.closing.is_empty()
            || !self.leaving.is_empty()
            || self.workspaces.sliding()
            || self
                .overview
                .as_ref()
                .is_some_and(|overview| overview.animating(Instant::now()))
            || self.windows.iter().any(|window| {
                let now = Instant::now();
                window.motion.is_some()
                    || window.until_drawn.is_some()
                    || window.reshape_from.is_some()
                    || !window.in_use.done(now)
                    || !window.dimmed.done(now)
                    || window.buttons.iter().any(|button| !button.done(now))
            })
            || self
                .snapping
                .as_ref()
                .is_some_and(|snapping| !snapping.settled(Instant::now()))
            || [&self.switcher, &self.switcher_leaving]
                .into_iter()
                .flatten()
                .any(|switcher| switcher.animating(Instant::now()))
            || [&self.snap_layouts, &self.snap_layouts_leaving]
                .into_iter()
                .flatten()
                .any(|layouts| layouts.animating(Instant::now()))
            || self.on_screen_keyboard.animating(Instant::now())
            || self.bar_moving(Instant::now())
            || self.text_loupe.animating(Instant::now())
            || self.screen_loupe.animating(Instant::now())
            || canvases(self)
            || self.theme_fade.is_some()
            || self
                .corner_scale
                .is_some_and(|scale| !scale.done(Instant::now()))
            || self.curtain.is_some()
            || self
                .idle_dim
                .as_ref()
                .is_some_and(|dim| dim.moving(Instant::now()))
            || self.wallpaper_fade.is_some()
            || self
                .locked
                .as_ref()
                .is_some_and(|locked| locked.coming(Instant::now()))
    }

    /// Draws the wallpaper as set, with the picture at `uri`, fading into
    /// it when it is drawn otherwise than before.
    pub fn show_wallpaper(&mut self, uri: Option<String>, picture: Option<Arc<Picture>>) {
        let shown = wallpaper::Shown {
            look: self.desktop.look.wallpaper.clone(),
            uri,
            picture,
        };
        // Under a picture of the outputs held for it, it changes at once and
        // fades in with the rest as the picture does.
        let held = self
            .theme_fade
            .as_ref()
            .is_some_and(|fade| fade.holding(Instant::now()));
        if !shown.draws_as(&self.wallpaper) && !held {
            self.wallpaper_fade = wallpaper::Fade::new(Instant::now(), self.desktop.animations);
        }
        self.wallpaper = shown;
    }

    /// Whether the picture wanted is still being decoded.
    pub fn decoding_wallpaper(&self) -> bool {
        self.picture_uri != self.wallpaper.uri
    }

    /// Dims the windows a modal dialog blocks, and clears those none does
    /// any more.
    pub fn dim_blocked(&mut self, now: Instant) {
        let spring = self.desktop.animations.spring(Spring::QUICK);
        let blocked: Vec<bool> = self
            .windows
            .iter()
            .map(|window| self.modal_child(window.id).is_some())
            .collect();
        for (window, blocked) in self.windows.iter_mut().zip(blocked) {
            let dimmed = f64::from(u8::from(blocked));
            if (window.dimmed.target() - dimmed).abs() > f64::EPSILON {
                window.dimmed = window.dimmed.toward(dimmed, spring, now);
            }
        }
    }

    pub(crate) fn keep_silent(&mut self, fade: Option<ThemeFade>) {
        self.style_silent
            .extend(fade.into_iter().flat_map(ThemeFade::silent));
    }

    /// Drops every cached GPU texture, snapshot, and staging buffer held by the
    /// shell so the old Vulkan device can be released before recovery.
    pub(crate) fn drop_gpu_caches(&mut self) {
        self.closing.clear();
        self.leaving.clear();
        let fade = self.theme_fade.take();
        self.keep_silent(fade);
        self.cursor.drop_gpu_caches();
        if let CursorImage::Surface(surface) = &self.cursor.status {
            crate::scene::drop_gpu_caches(surface);
        }
        if let Some(picture) = &self.wallpaper.picture {
            let _ = picture.staged();
        }
        if let Some(overview) = &mut self.overview {
            overview.drop_gpu_caches();
        }
        if let Some(switcher) = &mut self.switcher {
            switcher.drop_gpu_caches();
        }
        if let Some(switcher) = &mut self.switcher_leaving {
            switcher.drop_gpu_caches();
        }
        self.drop_surface_caches();
    }

    fn drop_surface_caches(&mut self) {
        for window in &mut self.windows {
            window.lamp = None;
            window.reshaped = None;
            drop_surface_and_popups(window.wl_surface());
        }
        for output in self
            .outputs
            .iter()
            .chain(&self.unlit)
            .chain(&self.stream_display)
        {
            crate::render::wallpaper::forget(output);
            for layer in crate::layers::map_of(output).layers() {
                drop_surface_and_popups(layer.wl_surface());
            }
        }
        for layer in &self.unplaced_layers {
            drop_surface_and_popups(layer.wl_surface());
        }
        if let Some(locked) = &self.locked {
            for surface in locked.surfaces() {
                drop_surface_and_popups(surface);
            }
        }
        if let Some(icon) = &self.drag_icon {
            drop_surface_and_popups(&icon.surface);
        }
        for menu in &self.x11_menus {
            if let Some(surface) = menu.wl_surface() {
                drop_surface_and_popups(&surface);
            }
        }
        for popup in self.text_input.popups() {
            drop_surface_and_popups(&popup.surface);
        }
        for surface in self.canvases.iter().chain(&self.glazed) {
            crate::scene::drop_gpu_caches(surface);
        }
    }

    /// Lets go of what has played to its end.
    pub fn finish_animations(&mut self, now: Instant) {
        self.closing.retain(|closing| !closing.motion.done(now));
        self.leaving.retain(|leaving| !leaving.motion.done(now));
        self.overview.take_if(|overview| overview.over(now));
        if self
            .theme_fade
            .as_ref()
            .is_some_and(|fade| fade.alpha(now).is_none())
        {
            let gone = self.theme_fade.take();
            self.keep_silent(gone);
        }
        self.curtain.take_if(|curtain| curtain.gone(now));
        self.idle_dim.take_if(|dim| dim.gone(now));
        self.on_screen_keyboard.finish(now);
        self.wallpaper_fade
            .take_if(|fade| fade.alpha(now).is_none());
        self.switcher_leaving
            .take_if(|switcher| !switcher.animating(now));
        self.snap_layouts_leaving
            .take_if(|layouts| !layouts.animating(now));
        self.snap_layouts.take_if(|layouts| {
            !self
                .windows
                .iter()
                .any(|window| window.id == layouts.window)
        });
        let mut held = Vec::new();
        for window in &mut self.windows {
            window.motion.take_if(|motion| motion.done(now));
            // A client that never draws at the size asked shows as it is.
            window
                .until_drawn
                .take_if(|(_, since)| now.duration_since(*since) > UNTIL_DRAWN);
            // Asked no new size, or never drawing at it, it reshapes as it is.
            if window.reshape_from.is_some_and(|(_, since)| {
                window.drawn_as_asked() || now.duration_since(since) > UNTIL_DRAWN
            }) {
                held.push(window.id);
            }
            if window.reshape_from.is_none()
                && window
                    .motion
                    .is_none_or(|motion| motion.reshaping(now).is_none())
            {
                window.reshaped = None;
            }
            if window
                .motion
                .is_none_or(|motion| motion.bent(now).is_none())
            {
                window.lamp = None;
            }
        }
        for id in held {
            self.play_held_reshape(id);
        }
    }

    /// Plays the reshape a window was held for, from where it showed.
    pub fn play_held_reshape(&mut self, id: WindowId) {
        let Some((from, _)) = self
            .window_mut(id)
            .and_then(|window| window.reshape_from.take())
        else {
            return;
        };
        let motion = self.motion(Kind::Reshape, from, None);
        if let Some(window) = self.window_mut(id) {
            window.motion = motion;
        }
    }

    pub fn next_window_id(&mut self) -> WindowId {
        self.next_window += 1;
        WindowId(self.next_window)
    }

    /// Whether a window is on screen and takes input: shown, on the
    /// workspace its display shows.
    pub fn shows(&self, window: &Window) -> bool {
        window.shown() && self.workspaces.shows(window)
    }

    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.iter().find(|window| window.id == id)
    }

    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut Window> {
        self.windows.iter_mut().find(|window| window.id == id)
    }

    /// The mapped modal dialog blocking a window, if any.
    pub fn modal_child(&self, id: WindowId) -> Option<WindowId> {
        let parent = self.window(id)?.wl_surface();
        self.windows
            .iter()
            .find(|window| {
                window.mapped && window.modal() && window.parent().as_ref() == Some(parent)
            })
            .map(|window| window.id)
    }

    pub fn window_by_surface(&self, surface: &WlSurface) -> Option<&Window> {
        self.windows
            .iter()
            .find(|window| window.wl_surface() == surface)
    }
}

/// Requests waiting for something to happen.
#[derive(Debug, Default)]
pub struct Waits {
    pub windows: Vec<(String, Instant, Reply)>,
    /// When each was asked, and until when it waits.
    pub idle: Vec<(Instant, Instant, Reply)>,
    pub last_commit: Option<Instant>,
}

#[derive(Default)]
pub struct ClientState {
    pub compositor: crate::compositor::ClientCompositor,
    /// The sandbox it connected from, through a security context.
    pub sandbox: Option<crate::control::Sandbox>,
    #[expect(dead_code, reason = "held for its drop, which counts the client out")]
    pub counted: Option<Counted>,
    /// The client is Xwayland, Meridian's own.
    pub xwayland: bool,
    pub serials: Serials,
}

/// Counts a client among those connected for as long as its data lives.
pub struct Counted(Arc<AtomicUsize>);

impl Counted {
    pub fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(count))
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            tracing::warn!("client dropped: {error}");
        }
    }
}

type WallpaperSender = channel::Sender<(String, Option<Arc<Picture>>)>;

fn attach_wallpaper_channel(
    handle: &LoopHandle<'static, State>,
) -> anyhow::Result<WallpaperSender> {
    let (pictures, loaded) = channel::channel();
    handle
        .insert_source(loaded, |event, (), state: &mut State| {
            if let channel::Event::Msg((uri, picture)) = event
                && state.shell.picture_uri.as_ref() == Some(&uri)
            {
                state.shell.show_wallpaper(Some(uri), picture);
                state.theme_fade_wallpaper_shown();
                state.idle_warming.arm(Instant::now());
            }
        })
        .map_err(|error| anyhow::anyhow!("listening for wallpapers: {error}"))?;
    Ok(pictures)
}

fn register_core_globals(dh: &DisplayHandle) {
    crate::selection::create_globals(dh);
    crate::canvas::create_global(dh);
    hdr::create_global(dh);
    crate::color::management::create_global(dh);
    crate::seat::cursor_shape::create_global(dh);
    crate::seat::create_global(dh);
    crate::seat::constraints::create_global(dh);
    crate::seat::relative_pointer::create_global(dh);
    crate::seat::timestamps::create_global(dh);
    crate::seat::warp::create_global(dh);
    text_input::create_globals(dh);
    crate::seat::shortcuts_inhibit::create_global(dh);
    crate::stream_workspaces::create_global(dh);
    crate::toplevel_tag::create_global(dh);
    crate::seat::gestures::create_global(dh);
    crate::pacing::fifo::create_global(dh);
    crate::alpha_modifier::create_global(dh);
    crate::color::representation::create_global(dh);
    crate::bell::create_global(dh);
    crate::background_effect::create_global(dh);
    crate::pacing::commit_timing::create_global(dh);
    crate::content_type::create_global(dh);
    crate::seat::tablet::create_global(dh);
    crate::security::create_global(dh);
    crate::activation::create_global(dh);
    crate::foreign::create_globals(dh);
    crate::lock::create_global(dh);
    crate::layers::create_global(dh);
    crate::compositor::create_globals(dh);
    crate::xdg::create_globals(dh);
    crate::outputs::create_global(dh);
    crate::xwayland::shell::create_global(dh);
}

fn build_backend(
    config: &Config,
    handle: &LoopHandle<'static, State>,
    dh: &DisplayHandle,
) -> anyhow::Result<Backend> {
    let pacing_log = || config.pacing_log.as_deref().and_then(FlipLog::open);
    Ok(match config.backend {
        BackendKind::Headless { .. } => Backend::Headless(Box::new(Headless::new(pacing_log())?)),
        BackendKind::Nested { .. } => Backend::Nested(Box::new(Nested::new(handle)?)),
        BackendKind::Tty => Backend::Tty(Box::new(Tty::new(handle, dh, pacing_log())?)),
    })
}

fn start_priority(config: &Config) -> Option<Priority> {
    config.cgroups.clone().map(|places| {
        let bus = session::bus_address(&config.environment, session::BusType::Session);
        let system = session::bus_address(&config.environment, session::BusType::System);
        Priority::start(places, bus, system)
    })
}

#[expect(
    unsafe_code,
    reason = "adopts spawner fd inherited across exec from the launcher"
)]
fn start_spawner(config: &Config) -> Option<Spawner> {
    config
        .spawner_fd
        .and_then(|fd| {
            // SAFETY: `--spawner-fd` is exclusively owned by this process after exec.
            unsafe { Spawner::from_inherited_fd(fd) }
                .inspect_err(|error| tracing::warn!("no inherited spawner: {error}"))
                .ok()
        })
        .or_else(|| {
            config.spawner.as_deref().and_then(|program| {
                Spawner::start(program)
                    .inspect_err(|error| tracing::warn!("no spawner: {error}"))
                    .ok()
            })
        })
}

impl State {
    #[expect(clippy::too_many_lines, reason = "initializes every field of State")]
    pub fn new(
        config: &Config,
        event_loop: &mut EventLoop<'static, State>,
        listen: bool,
    ) -> anyhow::Result<Self> {
        let display: Display<State> = Display::new().context("creating the Wayland display")?;
        let dh = display.handle();
        let handle = event_loop.handle();

        let (socket_name, killed_clients) = serve(display, &handle, listen)?;
        let seat = new_seat(&config.desktop.input)?;
        let pictures = attach_wallpaper_channel(&handle)?;

        register_core_globals(&dh);
        let backend = build_backend(config, &handle, &dh)?;
        crate::buffers::create_globals(&dh, backend.gpu(), backend.syncobj_device());
        let (decoded, icons) = ping::make_ping()?;
        let icon_wake: meridian_renderer::icon::Wake = Arc::new(move || decoded.ping());
        let shell = Shell {
            screen_time: ScreenTime::load(config.screen_time.clone()),
            window_sizes: WindowSizes::load(config.window_sizes.clone()),
            ..Shell::new(config.desktop.clone())
        };
        let fonts = crate::fonts::Fonts::new(
            &handle,
            &crate::fonts::session_directories(&config.environment),
        )
        .map_err(|error| anyhow::anyhow!("listening for fonts read: {error}"))?;
        let priority = start_priority(config);
        let shortcut_inhibitors = crate::seat::shortcuts_inhibit::ShortcutInhibitors::new(&handle);
        let shm_reader = crate::shm::Reader::start(&handle);
        let idle_warming = frame::IdleWarming::new(backend.warms_on_idle(), Instant::now());
        let mut state = Self {
            backend,
            gpu_recovery: Recovery::default(),
            idle_warming,
            icon_wake,
            selections: crate::selection::Selections::default(),
            toplevels: Toplevels::new(&dh),
            dock: Dock::new(&dh),
            workspace_list: WorkspaceList::new(&dh),
            activation: crate::activation::Tokens::default(),
            autostart: crate::autostart::Autostart::new(config.tray_grace),
            exports: crate::foreign::Exports::default(),
            heads: Vec::new(),
            output_management: OutputManagement::new(&dh),
            power: PowerManagement::new(&dh),
            gamma: GammaControls::new(&dh),
            idle: Idle::new(&dh),
            eis: Eis::new(&dh),
            global_shortcuts: GlobalShortcuts::new(&dh),
            haptics: crate::haptics::Haptics::new(&dh),
            input_capture: InputCapture::new(&dh),
            hdr: Hdr::default(),
            color_followers: crate::color::management::Followers::default(),
            captures: Captures::new(&dh),
            shortcut_inhibitors,
            frame_takers: Vec::new(),
            stream_session: None,
            pointer_held_told: false,
            tablets: Tablets::default(),
            closing_press: None,
            #[cfg(test)]
            refresh_policy_checks: 0,
            seat,
            display: dh,
            killed_clients,
            stopped: Cell::new(false),
            startup_status: Cell::new(0),
            loop_handle: handle,
            started: Instant::now(),
            clients: Arc::default(),
            last_frame: Instant::now(),
            next_frame: Some(Instant::now()),
            frame_asked: None,
            hidden_told: Instant::now(),
            timed: Vec::new(),
            timed_wake: None,
            unfinished: Vec::new(),
            pointer_drawn: Point::default(),
            trail: crate::trail::Trail::default(),
            pointer_told: Point::default(),
            pc_pointer_told: None,
            fifo_surfaces: 0,
            early_frame: false,
            shell,
            pressed_button: None,
            last_titlebar_click: None,
            hot_corner: HotCorner::default(),
            workspace_scroll: 0.0,
            swipe: None,
            pinch: None,
            toplevel_drags: Vec::new(),
            carried: None,
            socket_name,
            environment: config.environment.clone(),
            fonts,
            own_wallpaper: config.wallpaper.clone(),
            own_keyboard_layout: config.keyboard_layout.clone(),
            shortcuts: config.shortcuts,
            sets_depth: config.sets_depth,
            taken_keys: HashSet::new(),
            waking: crate::waking::Waking::default(),
            super_tap: SuperTap::Up,
            shell_actions: ShellActions::new(&config.environment),
            power_key: None,
            power_held: None,
            lid: crate::lid::Lid::default(),
            control: None,
            session: None,
            sounds: config.sounds,
            x11: None,
            x11_display: None,
            settings: None,
            style_replies: VecDeque::new(),
            out_of_sight: Vec::new(),
            waits: Waits::default(),
            subscribers: Vec::new(),
            told: crate::events::Told::default(),
            told_layout: None,
            layer_focus: None,
            touches: HashMap::new(),
            touchscreens: 0,
            sensors: crate::sensors::Sensors::default(),
            display_pens: HashSet::new(),
            finger_places: HashMap::new(),
            pending_touch_frame: Vec::new(),
            touch_pending_gen: 0,
            dark_taps: crate::dark_taps::DarkTaps::default(),
            pointer_away: false,
            pointer_home: None,
            touch_gesture: None,
            devices: Vec::new(),
            pen: Pen::default(),
            spawner: None,
            priority,
            pictures,
            wallpaper_asked: wallpaper::Asked::default(),
            wallpaper_copies: config.wallpaper_copies.clone(),
            shm_reader,
            dmabuf_imports: crate::dmabuf::Preimported::default(),
        };
        state.finish_startup(config, icons)?;
        Ok(state)
    }

    fn finish_startup(&mut self, config: &Config, icons: ping::PingSource) -> anyhow::Result<()> {
        // Before the time limit realtime priority comes with, which what the
        // spawner starts is to be without.
        self.spawner = start_spawner(config);
        spawner::raise_open_files();
        let system_bus = session::bus_address(&config.environment, session::BusType::System);
        if config.power_key {
            self.power_key =
                crate::power_key::PowerKey::start(&self.loop_handle, system_bus.clone());
        }
        if config.realtime {
            // Priority 2 preempts streaming (1) while remaining below audio (20).
            meridian_realtime::start(system_bus.as_deref(), 2);
        }

        if self.backend.logs_pacing() {
            self.backend.gpu_mut().renderer.time_passes(true);
        }
        self.load_wallpaper();
        self.attach_icon_watcher(icons)?;
        crate::frames::create_global(&self.display);
        crate::tearing::create_global(&self.display);
        crate::toplevel_drag::create_global(&self.display);
        crate::virtual_pointer::create_global(&self.display);
        crate::seat::virtual_keyboard::create_global(&self.display);
        self.start_outputs_and_watchers(config, system_bus)?;
        self.install_periodic_timers()?;
        self.watch_memory_pressure();
        if config.fade_in {
            self.draw_curtain();
        }
        // Under a curtain it is heard as that lifts.
        if self.sounds && self.shell.curtain.is_none() {
            drop(crate::sounds::play(&self.environment, "desktop-login"));
        }
        Ok(())
    }

    fn attach_icon_watcher(&mut self, icons: ping::PingSource) -> anyhow::Result<()> {
        self.loop_handle
            .insert_source(icons, |(), (), state| {
                let started = Instant::now();
                let gpu = state.backend.gpu_mut();
                let before = gpu.assets.theme_icons.changes();
                let (taken, painted) = gpu
                    .assets
                    .theme_icons
                    .take_up(&mut gpu.renderer, &mut gpu.assets.raster.borrow_mut());
                let changed = gpu.assets.theme_icons.changes() != before;
                if taken > 0 || changed {
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    state.backend.log_event(
                        "taken",
                        format_args!("icons={taken} painted={painted} ms={ms:.2}"),
                    );
                }
                let unblocked = state.show_canvases_drawn();
                if taken > 0 || changed || unblocked {
                    state.queue_frame();
                }
            })
            .map_err(|error| anyhow::anyhow!("watching icons decoded: {}", error.error))?;
        let icon_wake = Arc::clone(&self.icon_wake);
        self.backend
            .gpu_mut()
            .assets
            .theme_icons
            .wake_with(icon_wake);
        Ok(())
    }

    fn start_outputs_and_watchers(
        &mut self,
        config: &Config,
        system_bus: Option<String>,
    ) -> anyhow::Result<()> {
        match config.backend {
            BackendKind::Headless { outputs } | BackendKind::Nested { outputs } => {
                for _ in 0..outputs {
                    self.add_output(config.output_size, None, None)?;
                }
            }
            BackendKind::Tty => self.tty_scan(),
        }
        self.restore_layout();

        if config.settings != SettingsSource::Fixed {
            self.follow_settings(config.settings.clone())?;
        }
        if matches!(config.backend, BackendKind::Tty) {
            // Drain initial devices queued by udev_assign_seat after settings
            // load so libinput configures them once and seat capabilities are
            // ready before clients connect.
            self.read_input_now();
        }
        // After the settings, which tell whether automatic brightness and the
        // rotation lock are on, so sensors are not claimed only to be released.
        if (config.accelerometer
            || matches!(config.backend, BackendKind::Tty)
            || system_bus.is_some())
            && let Some(asked) = crate::sensors::watch(
                &self.loop_handle,
                system_bus,
                session::bus_address(&config.environment, session::BusType::Session),
            )
        {
            self.follow_sensors(asked);
        }
        Ok(())
    }

    fn install_periodic_timers(&self) -> anyhow::Result<()> {
        self.loop_handle
            .insert_source(
                Timer::from_duration(screen_time::SAVE_EVERY),
                |_, (), state| {
                    state.keep_screen_time();
                    TimeoutAction::ToDuration(screen_time::SAVE_EVERY)
                },
            )
            .map_err(|error| anyhow::anyhow!("starting the screen time clock: {error}"))?;
        self.loop_handle
            .insert_source(Timer::immediate(), |_, (), state| {
                state.follow_night_light();
                TimeoutAction::ToDuration(night_light::EVERY)
            })
            .map_err(|error| anyhow::anyhow!("starting night light: {error}"))?;
        Ok(())
    }

    pub fn add_client(&mut self, stream: UnixStream) {
        if let Err(error) = self.display.insert_client(
            stream,
            Arc::new(ClientState {
                counted: Some(Counted::new(&self.clients)),
                ..ClientState::default()
            }),
        ) {
            tracing::warn!("client refused: {error}");
        }
    }

    /// Runs the event loop until it is stopped.
    ///
    /// # Errors
    /// When waiting for events fails.
    pub fn run(&mut self, event_loop: &mut EventLoop<'static, State>) -> anyhow::Result<()> {
        while !self.stopped.get() {
            self.turn(event_loop, None)?;
        }
        Ok(())
    }

    /// Ends the event loop after the turn at hand.
    pub fn stop(&self) {
        self.stopped.set(true);
    }

    /// Drops every cached GPU texture, snapshot, and backdrop across shell,
    /// captures, and backend so the old Vulkan logical device can be freed.
    fn drop_gpu_caches(&mut self) {
        self.shell.drop_gpu_caches();
        self.captures.drop_gpu_caches();
        self.dmabuf_imports.drop_all();
        self.backend.drop_gpu_caches();
    }

    pub(crate) fn recover_gpu(&mut self) -> bool {
        if !self.backend.gpu().renderer.device_lost() {
            return true;
        }
        let now = Instant::now();
        let already_software = self.backend.gpu().node().is_none();
        match self.gpu_recovery.on_loss(now, already_software) {
            LossAction::WaitUntil(at) => {
                if self.gpu_recovery.take_log_once() {
                    tracing::warn!(
                        wait_ms = at.saturating_duration_since(now).as_millis(),
                        "Vulkan device lost; waiting before recreating GPU renderer"
                    );
                }
                false
            }
            LossAction::RecoverNow {
                attempt,
                software_only,
            } => {
                tracing::warn!(
                    attempt,
                    software = software_only,
                    "Vulkan device lost; recreating GPU renderer"
                );
                self.try_recreate_gpu(software_only, now)
            }
            LossAction::FallbackSoftware => {
                tracing::warn!(
                    "Vulkan device stayed lost after repeated resets; falling back to software rendering"
                );
                self.try_recreate_gpu(true, now)
            }
            LossAction::Stop => {
                tracing::error!("Vulkan device permanently lost; stopping compositor");
                self.drop_gpu_caches();
                self.stop();
                false
            }
        }
    }

    fn try_recreate_gpu(&mut self, software_only: bool, now: Instant) -> bool {
        self.drop_gpu_caches();
        match self.backend.recover_gpu(software_only) {
            Ok(()) => {
                let accent = self.shell.desktop.look.accent;
                let gpu = self.backend.gpu_mut();
                gpu.assets
                    .theme_icons
                    .wake_with(Arc::clone(&self.icon_wake));
                gpu.assets.theme_icons.set_accent(accent);
                self.backend.forget_contents();
                self.tell_buffer_preferences();
                self.backend.take_hdr_changed();
                self.hdr_refresh();
                self.tell_colors();
                self.captures.refresh_constraints(self.backend.gpu());
                self.gpu_recovery.on_recovered();
                self.idle_warming.arm(now);
                self.queue_frame();
                tracing::info!(renderer = %self.backend.gpu().describe(), "GPU renderer recovered");
                true
            }
            Err(error) => {
                tracing::warn!("GPU recovery failed: {error:#}");
                if software_only {
                    tracing::error!("software Vulkan fallback failed; stopping compositor");
                    self.stop();
                } else {
                    self.gpu_recovery.on_failure(now);
                }
                false
            }
        }
    }

    /// One turn of the event loop: waits for something to happen, or for
    /// the next frame, `most` at most, and draws the frame once it is due.
    /// Whatever happened asks for a frame, so that nothing changed goes
    /// undrawn, while with nothing happening and nothing moving the loop
    /// sleeps.
    ///
    /// # Errors
    /// When waiting for events fails.
    pub fn turn(
        &mut self,
        event_loop: &mut EventLoop<'static, State>,
        most: Option<Duration>,
    ) -> anyhow::Result<()> {
        let now = Instant::now();
        meridian_realtime::keep();
        // While every display is about to show a frame, the next waits for
        // one to say it has; the deadline after that is only there in case
        // none ever does.
        let due = self.next_frame.map(|due| {
            if self.backend.takes_frame(self.shell.performance.draws(now)) {
                due
            } else {
                self.frame_due(now).unwrap_or(now + self.refresh())
            }
        });
        let kept = [
            self.backend.kept_until(),
            self.shell.canvas_pictures_until(),
            self.timed_wake,
            self.shell.gauge_due,
            self.gpu_recovery.retry_at(),
            self.warm_due(),
        ];
        let deadline = [due, most.map(|most| now + most)]
            .into_iter()
            .chain(kept)
            .flatten()
            .min();
        // A frame or commit-timing deadline is slept to in two steps, the last
        // short enough not to oversleep.
        let paced = [due, self.timed_wake].into_iter().flatten().min();
        let early = paced
            .filter(|&at| deadline == Some(at))
            .and_then(|at| at.checked_sub(clock::WAKE_EARLY))
            .filter(|&early| early > now);
        event_loop
            .dispatch(
                early
                    .or(deadline)
                    .map(|wake| wake.saturating_duration_since(now)),
                self,
            )
            .context("running the event loop")?;
        self.waking.look();
        if self
            .shell
            .gauge_due
            .take_if(|due| *due <= Instant::now())
            .is_some()
        {
            self.queue_frame();
        }
        let pc_pointer = self.shell.pc_pointer.as_ref().map(|pc| pc.location);
        if self.shell.pointer != self.pointer_told || pc_pointer != self.pc_pointer_told {
            self.pointer_told = self.shell.pointer;
            self.pc_pointer_told = pc_pointer;
            let leads = self.cursor_leads();
            self.backend.pointer_moved(&self.shell, leads);
        }
        let now = Instant::now();
        if self.timed_wake.is_some_and(|at| at <= now) {
            self.timed_wake = None;
            let release = self.release_timed_updates(now);
            self.set_timed_wake(release.wake);
            if release.queues_frame(!self.unfinished.is_empty()) {
                if !release.applied {
                    self.backend.update_let_through();
                }
                self.queue_frame();
            }
        }
        self.backend.let_go_of_kept(now);
        self.shell.let_go_of_canvas_pictures(now);
        if self.backend.gpu().renderer.device_lost()
            && self.gpu_recovery.retry_at().is_none_or(|at| at <= now)
        {
            self.recover_gpu();
        }
        // Woken early for the frame due, what came meanwhile is drawn in it.
        let woke_early = early.is_some_and(|early| now >= early);
        if !woke_early
            && !self.backend.gpu().renderer.device_lost()
            && deadline.is_none_or(|deadline| now < deadline)
        {
            self.queue_frame();
        }
        let closing_curtain = self.shell.curtain.as_ref().is_some_and(Curtain::closing);
        if (!self.stopped.get() || (closing_curtain && !self.backend.gpu().renderer.device_lost()))
            && self.next_frame.is_some_and(|due| due <= now)
            && self.backend.takes_frame(self.shell.performance.draws(now))
        {
            self.frame();
        }
        if !self.stopped.get() {
            self.step_idle_warming(Instant::now());
        }
        self.flush();
        Ok(())
    }

    /// Hands clients what they were sent, after each turn of the event loop.
    pub fn flush(&mut self) {
        let _ = self.display.flush_clients();
    }
}

pub(crate) fn refresh_period(output: &Output) -> Option<Duration> {
    let millihertz = u64::try_from(output.current_mode()?.refresh)
        .ok()
        .filter(|&millihertz| millihertz > 0)?;
    Some(Duration::from_nanos(1_000_000_000_000 / millihertz))
}

fn serve(
    mut display: Display<State>,
    handle: &LoopHandle<'static, State>,
    listen: bool,
) -> anyhow::Result<(Option<OsString>, channel::Sender<ClientId>)> {
    let socket_name = if listen {
        let socket =
            ListeningSocket::bind_auto("wayland", 1..33).context("opening a Wayland socket")?;
        let name = socket
            .socket_name()
            .context("the Wayland socket's name")?
            .to_os_string();
        handle
            .insert_source(
                Generic::new(socket, Interest::READ, Mode::Level),
                |_, socket, state| {
                    loop {
                        match socket.accept() {
                            Ok(Some(stream)) => state.add_client(stream),
                            Ok(None) => break,
                            // Left waiting, to be taken once it can.
                            Err(error) => {
                                tracing::warn!("a client cannot connect: {error}");
                                break;
                            }
                        }
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| anyhow::anyhow!("watching the Wayland socket: {error}"))?;
        Some(name)
    } else {
        None
    };
    let clients = display
        .backend()
        .poll_fd()
        .try_clone_to_owned()
        .context("watching the Wayland display")?;
    let display = std::rc::Rc::new(std::cell::RefCell::new(display));
    let dispatch = std::rc::Rc::clone(&display);
    handle
        .insert_source(
            Generic::new(clients, Interest::READ, Mode::Level),
            move |_, _, state| {
                dispatch
                    .borrow_mut()
                    .dispatch_clients(state)
                    .map_err(std::io::Error::other)?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|error| anyhow::anyhow!("watching the Wayland display: {error}"))?;
    let (killed_tx, killed_rx) = channel::channel::<ClientId>();
    handle
        .insert_source(killed_rx, move |event, (), state| {
            if let channel::Event::Msg(client_id) = event {
                let _ = display
                    .borrow_mut()
                    .backend()
                    .dispatch_single_client(state, client_id);
            }
        })
        .map_err(|error| anyhow::anyhow!("watching killed Wayland clients: {error}"))?;
    Ok((socket_name, killed_tx))
}

fn drop_surface_and_popups(root: &WlSurface) {
    crate::scene::drop_gpu_caches(root);
    for (popup, _) in crate::xdg::popups_of(root) {
        crate::scene::drop_gpu_caches(popup.wl_surface());
    }
}

fn new_seat(input: &Input) -> anyhow::Result<Seat> {
    let (delay, rate) = (input.repeat.delay_ms, input.repeat.rate);
    Seat::new(crate::keyboard::xkb_config(&input.layout), rate, delay).or_else(|error| {
        tracing::warn!(layout = ?input.layout, "no keymap for the layouts set: {error}");
        Seat::new(XkbConfig::default(), rate, delay).context("loading the keymap")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Size;

    fn headless_state_sized(size: (i32, i32)) -> (EventLoop<'static, State>, State, Output) {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let mut config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from(size)),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        config.desktop.animations.enabled = false;
        config.desktop.look.wallpaper.primary = [0.2, 0.4, 0.6, 1.0];
        let state = State::new(&config, &mut event_loop, false).expect("headless state");
        let output = state.shell.outputs[0].clone();
        (event_loop, state, output)
    }

    fn headless_state() -> (EventLoop<'static, State>, State, Output) {
        headless_state_sized((64, 48))
    }

    fn drawn_image(state: &mut State, output: &Output) -> crate::control::Image {
        match &mut state.backend {
            Backend::Headless(headless) => headless.drawn_image(output).expect("frame drawn"),
            _ => panic!("expected headless backend"),
        }
    }

    struct DmabufClient;

    impl
        wayland_client::Dispatch<
            wayland_client::protocol::wl_registry::WlRegistry,
            wayland_client::globals::GlobalListContents,
        > for DmabufClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_client::protocol::wl_registry::WlRegistry,
            _event: wayland_client::protocol::wl_registry::Event,
            _data: &wayland_client::globals::GlobalListContents,
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
            (),
        > for DmabufClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
            _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
            (),
        > for DmabufClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
            _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl wayland_client::Dispatch<wayland_client::protocol::wl_buffer::WlBuffer, ()> for DmabufClient {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_client::protocol::wl_buffer::WlBuffer,
            _event: wayland_client::protocol::wl_buffer::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    #[test]
    fn a_lost_vulkan_device_releases_preimported_textures_on_live_dmabuf_buffers() {
        use std::{os::fd::AsFd, sync::mpsc};

        use wayland_client::{Connection, globals::registry_queue_init};
        use wayland_protocols::wp::linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1::Flags, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        };

        let (mut event_loop, mut state, _output) = headless_state();
        let Some(dmabuf) = state.backend.gpu_mut().picture_buffer(Size::from((32, 32))) else {
            return;
        };
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let client_thread = std::thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("wayland connection");
            let (globals, mut queue) =
                registry_queue_init::<DmabufClient>(&conn).expect("registry init");
            let qh = queue.handle();
            let manager: ZwpLinuxDmabufV1 =
                globals.bind(&qh, 3..=4, ()).expect("bind linux-dmabuf");
            let params = manager.create_params(&qh, ());
            let format = dmabuf.format();
            for (index, plane) in dmabuf.planes().iter().enumerate() {
                params.add(
                    plane.fd.as_fd(),
                    index as u32,
                    plane.offset,
                    plane.stride,
                    (format.modifier >> 32) as u32,
                    format.modifier as u32,
                );
            }
            let size = dmabuf.size();
            let _buffer =
                params.create_immed(size.w, size.h, format.fourcc, Flags::empty(), &qh, ());
            let mut client = DmabufClient;
            queue.roundtrip(&mut client).expect("dmabuf roundtrip");
            ready_tx.send(()).expect("signal ready");
            done_rx.recv().expect("wait done");
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while ready_rx.try_recv().is_err() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for dmabuf create_immed"
            );
            state
                .turn(&mut event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }

        let old_weak = Arc::downgrade(state.backend.gpu().renderer.device());
        state.backend.gpu().renderer.device().mark_lost();
        state.frame();

        let leaked = old_weak.upgrade().is_some();
        done_tx.send(()).expect("signal done");
        client_thread.join().expect("client thread");

        assert!(
            !leaked,
            "live unsampled dmabuf buffers must not keep the lost Vulkan device alive"
        );
    }

    #[derive(Default)]
    struct CaptureClient {
        done_count: usize,
        dmabuf_in_batch: bool,
        dmabuf_batches: Vec<bool>,
        failed: Option<
            wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason,
        >,
    }

    impl
        wayland_client::Dispatch<
            wayland_client::protocol::wl_registry::WlRegistry,
            wayland_client::globals::GlobalListContents,
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_client::protocol::wl_registry::WlRegistry,
            _event: wayland_client::protocol::wl_registry::Event,
            _data: &wayland_client::globals::GlobalListContents,
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl wayland_client::Dispatch<wayland_client::protocol::wl_output::WlOutput, ()> for CaptureClient {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_client::protocol::wl_output::WlOutput,
            _event: wayland_client::protocol::wl_output::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
            (),
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
            _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
            (),
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
            _event: wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl wayland_client::Dispatch<wayland_client::protocol::wl_buffer::WlBuffer, ()> for CaptureClient {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_client::protocol::wl_buffer::WlBuffer,
            _event: wayland_client::protocol::wl_buffer::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            (),
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            _event: wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            (),
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1,
            _event: wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
            (),
        > for CaptureClient
    {
        fn event(
            _state: &mut Self,
            _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
            _event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
            (),
        > for CaptureClient
    {
        fn event(
            state: &mut Self,
            _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
            event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
            use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::Event;
            match event {
                Event::DmabufDevice { .. } | Event::DmabufFormat { .. } => {
                    state.dmabuf_in_batch = true;
                }
                Event::Done => {
                    state.done_count += 1;
                    state.dmabuf_batches.push(state.dmabuf_in_batch);
                    state.dmabuf_in_batch = false;
                }
                _ => {}
            }
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
            (),
        > for CaptureClient
    {
        fn event(
            state: &mut Self,
            _proxy: &wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
            event: wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::Event,
            _data: &(),
            _conn: &wayland_client::Connection,
            _qh: &wayland_client::QueueHandle<Self>,
        ) {
            use wayland_client::WEnum;
            use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::Event;
            if let Event::Failed {
                reason: WEnum::Value(reason),
            } = event
            {
                state.failed = Some(reason);
            }
        }
    }

    type CaptureResult = (
        usize,
        Vec<bool>,
        Option<
            wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason,
        >,
    );

    fn run_capture_client(
        client_end: UnixStream,
        dmabuf: &crate::dmabuf::Dmabuf,
        started_tx: &std::sync::mpsc::Sender<Vec<bool>>,
        recovered_rx: &std::sync::mpsc::Receiver<()>,
        result_tx: &std::sync::mpsc::Sender<CaptureResult>,
    ) {
        use std::os::fd::AsFd;

        use wayland_client::{
            Connection, globals::registry_queue_init, protocol::wl_output::WlOutput,
        };
        use wayland_protocols::{
            ext::{
                image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
                image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
                    ExtImageCopyCaptureManagerV1, Options,
                },
            },
            wp::linux_dmabuf::zv1::client::{
                zwp_linux_buffer_params_v1::Flags, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
            },
        };

        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<CaptureClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let output: WlOutput = globals.bind(&qh, 1..=4, ()).expect("bind wl_output");
        let sources: ExtOutputImageCaptureSourceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("bind output capture source manager");
        let manager: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("bind copy capture manager");
        let dmabuf_global: ZwpLinuxDmabufV1 =
            globals.bind(&qh, 3..=4, ()).expect("bind linux-dmabuf");

        let params = dmabuf_global.create_params(&qh, ());
        let format = dmabuf.format();
        for (index, plane) in dmabuf.planes().iter().enumerate() {
            params.add(
                plane.fd.as_fd(),
                index as u32,
                plane.offset,
                plane.stride,
                (format.modifier >> 32) as u32,
                format.modifier as u32,
            );
        }
        let size = dmabuf.size();
        let buffer = params.create_immed(size.w, size.h, format.fourcc, Flags::empty(), &qh, ());
        let source = sources.create_source(&output, &qh, ());
        let session = manager.create_session(&source, Options::empty(), &qh, ());
        let mut client = CaptureClient::default();
        queue.roundtrip(&mut client).expect("initial roundtrip");
        started_tx
            .send(client.dmabuf_batches.clone())
            .expect("send started");

        recovered_rx.recv().expect("wait software recovery");
        queue
            .roundtrip(&mut client)
            .expect("post-recovery roundtrip");

        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.capture();
        conn.flush().expect("flush capture");
        while client.failed.is_none() {
            queue
                .blocking_dispatch(&mut client)
                .expect("dispatch failed");
        }
        result_tx
            .send((client.done_count, client.dmabuf_batches, client.failed))
            .expect("send result");
    }

    #[test]
    fn software_gpu_fallback_refreshes_capture_constraints_and_rejects_stale_dmabuf() {
        use std::sync::mpsc;

        use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason;

        let (mut event_loop, mut state, _output) = headless_state();
        if state.backend.gpu().node().is_none() {
            return;
        }
        let Some(dmabuf) = state.backend.gpu_mut().picture_buffer(Size::from((64, 48))) else {
            return;
        };
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (started_tx, started_rx) = mpsc::channel();
        let (recovered_tx, recovered_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();

        let client_thread = std::thread::spawn(move || {
            run_capture_client(client_end, &dmabuf, &started_tx, &recovered_rx, &result_tx);
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        let initial_batches = loop {
            if let Ok(batches) = started_rx.try_recv() {
                break batches;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for capture session"
            );
            state
                .turn(&mut event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        };
        assert_eq!(initial_batches, vec![true]);

        assert!(state.try_recreate_gpu(true, Instant::now()));
        recovered_tx.send(()).expect("signal recovered");

        let (done_count, batches, failed) = loop {
            if let Ok(outcome) = result_rx.try_recv() {
                break outcome;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for capture failure"
            );
            state
                .turn(&mut event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
            state.frame();
        };
        client_thread.join().expect("client thread");

        assert_eq!(
            done_count, 2,
            "software fallback must resend capture constraints"
        );
        assert_eq!(batches, vec![true, false]);
        assert_eq!(failed, Some(FailureReason::BufferConstraints));
    }

    #[test]
    fn a_lost_vulkan_device_recovers_without_leaking_and_redraws() {
        let (_loop, mut state, output) = headless_state();
        state.frame();
        let before = drawn_image(&mut state, &output);
        assert_eq!((before.width, before.height), (64, 48));

        let old_weak = Arc::downgrade(state.backend.gpu().renderer.device());
        let old_ptr = Arc::as_ptr(state.backend.gpu().renderer.device());

        state.backend.gpu().renderer.device().mark_lost();
        assert!(state.backend.gpu().renderer.device_lost());

        // First frame detects the loss, recreates the GPU renderer, and draws
        // the output again with fresh targets.
        state.frame();
        assert!(!state.stopped.get());
        assert!(!state.backend.gpu().renderer.device_lost());
        assert_ne!(
            Arc::as_ptr(state.backend.gpu().renderer.device()),
            old_ptr,
            "recovery must build a new logical device"
        );
        assert!(
            old_weak.upgrade().is_none(),
            "all caches tied to the lost device must be dropped"
        );

        let after = drawn_image(&mut state, &output);
        assert_eq!((after.width, after.height), (64, 48));
        assert_eq!(after.pixels, before.pixels);
    }

    #[test]
    fn backoff_and_permanent_device_loss_prevent_spin_and_stop_cleanly() {
        let (_loop, mut state, _output) = headless_state();
        state.frame();

        // First loss recovers immediately (zero backoff).
        state.backend.gpu().renderer.device().mark_lost();
        state.frame();
        assert!(!state.backend.gpu().renderer.device_lost());
        assert!(!state.stopped.get());

        // Second loss within the window enters backoff to avoid spinning.
        state.backend.gpu().renderer.device().mark_lost();
        state.frame();
        assert!(state.backend.gpu().renderer.device_lost());
        assert!(state.gpu_recovery.retry_at().is_some());
        assert!(state.next_frame.is_none());
        assert!(!state.stopped.get());

        // Exhausting all recovery budgets stops the compositor cleanly.
        let mut now = Instant::now();
        let mut software = state.backend.gpu().node().is_none();
        loop {
            match state.gpu_recovery.on_loss(now, software) {
                LossAction::WaitUntil(at) => now = at,
                LossAction::RecoverNow { software_only, .. } => {
                    software = software_only;
                    state.gpu_recovery.on_recovered();
                }
                LossAction::FallbackSoftware => {
                    software = true;
                    state.gpu_recovery.on_recovered();
                }
                LossAction::Stop => break,
            }
        }
        state.backend.gpu().renderer.device().mark_lost();
        state.frame();
        assert!(state.stopped.get());
    }

    #[test]
    fn pointer_drawn_in_scene_blocks_software_cursor_motion_but_not_hidden_cursor() {
        let (_loop, mut state, _output) = headless_state();
        state.pointer_drawn = state.shell.pointer;
        assert!(!state.pointer_drawn_in_scene());

        state.shell.pointer.x += 12.0;
        assert!(
            state.pointer_drawn_in_scene(),
            "moved software cursor blocks hand_to_gpu"
        );

        state.shell.cursor.status = crate::cursor::CursorImage::Hidden;
        assert!(
            !state.pointer_drawn_in_scene(),
            "hidden cursor motion stays still"
        );
    }

    #[test]
    fn queue_refresh_frame_schedules_render_without_setting_frame_asked() {
        let (_loop, mut state, _output) = headless_state();
        state.next_frame = None;
        state.frame_asked = None;

        state.queue_refresh_frame();
        assert!(state.next_frame.is_some());
        assert!(state.frame_asked.is_none());
        assert!(!state.frame_queued());

        state.queue_frame();
        assert!(state.frame_asked.is_some());
        assert!(state.frame_queued());
    }

    #[derive(Default)]
    struct RefreshWindowClient {
        configured: bool,
        locked: bool,
    }

    impl
        wayland_client::Dispatch<
            wayland_client::protocol::wl_registry::WlRegistry,
            wayland_client::globals::GlobalListContents,
        > for RefreshWindowClient
    {
        fn event(
            _: &mut Self,
            _: &wayland_client::protocol::wl_registry::WlRegistry,
            _: wayland_client::protocol::wl_registry::Event,
            _: &wayland_client::globals::GlobalListContents,
            _: &wayland_client::Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }

    macro_rules! noop_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl wayland_client::Dispatch<$ty, ()> for RefreshWindowClient {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as wayland_client::Proxy>::Event,
                        (): &(),
                        _: &wayland_client::Connection,
                        _: &wayland_client::QueueHandle<Self>,
                    ) {
                    }
                }
            )+
        };
    }

    noop_dispatch!(
        wayland_client::protocol::wl_compositor::WlCompositor,
        wayland_client::protocol::wl_surface::WlSurface,
        wayland_client::protocol::wl_shm::WlShm,
        wayland_client::protocol::wl_shm_pool::WlShmPool,
        wayland_client::protocol::wl_buffer::WlBuffer,
        wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
        wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
        wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    );

    impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
        for RefreshWindowClient
    {
        fn event(
            _: &mut Self,
            wm_base: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
            event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
            (): &(),
            _: &wayland_client::Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
            if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } =
                event
            {
                wm_base.pong(serial);
            }
        }
    }

    impl
        wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, ()>
        for RefreshWindowClient
    {
        fn event(
            client: &mut Self,
            surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
            event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
            (): &(),
            _: &wayland_client::Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
            if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
                event
            {
                surface.ack_configure(serial);
                client.configured = true;
            }
        }
    }

    impl
        wayland_client::Dispatch<
            wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
            (),
        > for RefreshWindowClient
    {
        fn event(
            client: &mut Self,
            _: &wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
            event: wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event,
            (): &(),
            _: &wayland_client::Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
            if matches!(
                event,
                wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event::Locked
            ) {
                client.locked = true;
            }
        }
    }

    enum RefreshStep {
        SetTitle(&'static str),
        SetAppId(&'static str),
        SetTag(&'static str),
        Lock,
        Unlock,
        Close,
    }

    fn spawn_refresh_window_client(
        client_end: UnixStream,
        cmd_rx: std::sync::mpsc::Receiver<RefreshStep>,
        ack_tx: std::sync::mpsc::Sender<()>,
    ) -> std::thread::JoinHandle<()> {
        use std::os::fd::AsFd;
        use wayland_client::{
            Connection,
            globals::registry_queue_init,
            protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
        };
        use wayland_protocols::{
            ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
            xdg::{
                shell::client::xdg_wm_base::XdgWmBase,
                toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
            },
        };

        std::thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("wayland connection");
            let (globals, mut queue) =
                registry_queue_init::<RefreshWindowClient>(&conn).expect("registry init");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
            let tags: XdgToplevelTagManagerV1 = globals.bind(&qh, 1..=1, ()).expect("tags");
            let locker: ExtSessionLockManagerV1 = globals.bind(&qh, 1..=1, ()).expect("locker");

            let surface = compositor.create_surface(&qh, ());
            let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            toplevel.set_app_id("org.example.Player".to_owned());
            toplevel.set_title("Idle".to_owned());
            surface.commit();

            let mut client = RefreshWindowClient::default();
            while !client.configured {
                queue.blocking_dispatch(&mut client).expect("configure");
            }
            let file = tempfile::tempfile().expect("shm file");
            file.set_len(32 * 32 * 4).expect("set len");
            let pool = shm.create_pool(file.as_fd(), 32 * 32 * 4, &qh, ());
            let buffer = pool.create_buffer(
                0,
                32,
                32,
                32 * 4,
                wayland_client::protocol::wl_shm::Format::Argb8888,
                &qh,
                (),
            );
            surface.attach(Some(&buffer), 0, 0);
            surface.commit();
            queue.roundtrip(&mut client).expect("mapped");
            ack_tx.send(()).expect("mapped ack");

            let mut active_lock = None;
            for step in cmd_rx {
                match step {
                    RefreshStep::SetTitle(title) => toplevel.set_title(title.to_owned()),
                    RefreshStep::SetAppId(app_id) => toplevel.set_app_id(app_id.to_owned()),
                    RefreshStep::SetTag(tag) => tags.set_toplevel_tag(&toplevel, tag.to_owned()),
                    RefreshStep::Lock => active_lock = Some(locker.lock(&qh, ())),
                    RefreshStep::Unlock => {
                        if let Some(lock) = active_lock.take() {
                            lock.unlock_and_destroy();
                        }
                    }
                    RefreshStep::Close => {
                        toplevel.destroy();
                        xdg_surface.destroy();
                        surface.destroy();
                    }
                }
                queue.roundtrip(&mut client).expect("step roundtrip");
                ack_tx.send(()).expect("step ack");
            }
        })
    }

    fn wait_client_ack(
        state: &mut State,
        event_loop: &mut EventLoop<'static, State>,
        ack_rx: &std::sync::mpsc::Receiver<()>,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while ack_rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "timed out waiting for client");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
    }

    #[test]
    fn refresh_policy_triggers_on_overview_lock_fullscreen_title_tag_and_close() {
        let (mut event_loop, mut state, output) = headless_state_sized((800, 600));
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        let client_thread = spawn_refresh_window_client(client_end, cmd_rx, ack_tx);

        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        let id = state.shell.windows[0].id;

        let mut desktop = state.shell.desktop.clone();
        desktop.window_rules = vec![
            crate::settings::WindowRule {
                app_id: "org.example.Player".to_owned(),
                title: "Movie".to_owned(),
                refresh_cap: Some(48),
                ..crate::settings::WindowRule::default()
            },
            crate::settings::WindowRule {
                app_id: "org.example.Reader".to_owned(),
                refresh_cap: Some(60),
                ..crate::settings::WindowRule::default()
            },
            crate::settings::WindowRule {
                tag: "slow".to_owned(),
                refresh_cap: Some(30),
                ..crate::settings::WindowRule::default()
            },
        ];
        state.apply_desktop(desktop);
        assert_eq!(state.shell.refresh_cap_on(&output), None);

        let before = state.refresh_policy_checks;
        cmd_tx
            .send(RefreshStep::SetTitle("Movie Night"))
            .expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

        let before = state.refresh_policy_checks;
        state.open_overview();
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), None);

        let before = state.refresh_policy_checks;
        state.close_overview(None);
        state.frame();
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

        let before = state.refresh_policy_checks;
        cmd_tx.send(RefreshStep::Lock).expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), None);
        state.frame();

        let before = state.refresh_policy_checks;
        cmd_tx.send(RefreshStep::Unlock).expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

        let before = state.refresh_policy_checks;
        state.set_fullscreen(id, true);
        assert!(state.refresh_policy_checks > before);

        let before = state.refresh_policy_checks;
        cmd_tx
            .send(RefreshStep::SetAppId("org.example.Reader"))
            .expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), Some(60));

        let before = state.refresh_policy_checks;
        cmd_tx.send(RefreshStep::SetTag("slow")).expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), Some(30));

        let before = state.refresh_policy_checks;
        cmd_tx.send(RefreshStep::Close).expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert!(state.refresh_policy_checks > before);
        assert_eq!(state.shell.refresh_cap_on(&output), None);

        drop(cmd_tx);
        client_thread.join().expect("client thread");
    }

    #[test]
    fn video_candidate_is_gated_when_adaptive_step_down_is_disabled_and_cached_cap_tracks_rules() {
        let (mut event_loop, mut state, output) = headless_state_sized((800, 600));
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        let client_thread = spawn_refresh_window_client(client_end, cmd_rx, ack_tx);

        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        let id = state.shell.windows[0].id;
        state.set_fullscreen(id, true);

        // Disabled by default -> video_candidate returns None without scanning.
        assert!(!state.shell.desktop.idle_refresh_step_down);
        assert!(state.shell.video_candidate(&output).is_none());

        // Enabled -> fullscreen window is returned as a video candidate.
        let mut desktop = state.shell.desktop.clone();
        desktop.idle_refresh_step_down = true;
        desktop.window_rules = vec![crate::settings::WindowRule {
            app_id: "org.example.Player".to_owned(),
            opacity: Some(0.9),
            ..crate::settings::WindowRule::default()
        }];
        state.apply_desktop(desktop);
        assert!(
            state
                .shell
                .video_candidate(&output)
                .is_some_and(|c| c.id == id)
        );

        // Rules without refresh_cap keep has_refresh_cap_rules false and cached cap None.
        assert!(!state.shell.has_refresh_cap_rules);
        assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
        let checks_before = state.refresh_policy_checks;
        cmd_tx
            .send(RefreshStep::SetTitle("Episode 1"))
            .expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert_eq!(state.refresh_policy_checks, checks_before);

        // Adding a title-matched refresh_cap rule updates the cached cap on rule reload and title edits.
        let mut with_cap = state.shell.desktop.clone();
        with_cap.window_rules = vec![crate::settings::WindowRule {
            app_id: "org.example.Player".to_owned(),
            title: "Episode 2".to_owned(),
            refresh_cap: Some(48),
            ..crate::settings::WindowRule::default()
        }];
        state.apply_desktop(with_cap);
        assert!(state.shell.has_refresh_cap_rules);
        assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
        assert_eq!(state.shell.refresh_cap_on(&output), None);

        cmd_tx
            .send(RefreshStep::SetTitle("Episode 2"))
            .expect("send");
        wait_client_ack(&mut state, &mut event_loop, &ack_rx);
        assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), Some(48));
        assert_eq!(state.shell.refresh_cap_on(&output), Some(48));

        // Clearing refresh_cap rules clears the cached cap on all windows.
        let mut cleared = state.shell.desktop.clone();
        cleared.window_rules.clear();
        state.apply_desktop(cleared);
        assert!(!state.shell.has_refresh_cap_rules);
        assert_eq!(state.shell.window(id).and_then(|w| w.refresh_cap), None);
        assert_eq!(state.shell.refresh_cap_on(&output), None);

        drop(cmd_tx);
        client_thread.join().expect("client thread");
    }

    #[test]
    fn go_under_curtain_draws_to_black_after_stop() {
        let (mut event_loop, mut state, output) = headless_state();
        state.shell.desktop.animations.enabled = true;
        state.shell.desktop.animations.speed = 4.0;
        state.frame();

        let before = drawn_image(&mut state, &output);
        assert_ne!(
            before.pixel(0, 0),
            [0, 0, 0],
            "initial desktop frame must show non-black wallpaper"
        );

        state.stop();
        state.go_under_curtain(&mut event_loop);

        let after = drawn_image(&mut state, &output);
        assert_eq!(
            after.pixel(0, 0),
            [0, 0, 0],
            "curtain must fade the output all the way to black after stop()"
        );
        assert!(state.stopped.get());
    }

    #[test]
    fn go_under_curtain_returns_immediately_when_gpu_is_lost() {
        let (mut event_loop, mut state, _output) = headless_state();
        state.shell.desktop.animations.enabled = true;
        state.frame();

        state.backend.gpu().renderer.device().mark_lost();
        state.stop();

        let started = Instant::now();
        state.go_under_curtain(&mut event_loop);
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "go_under_curtain must not stall on a lost GPU device"
        );
        assert!(state.shell.curtain.is_none());
    }

    #[test]
    fn kill_window_mode_holds_crosshair_cursor_and_restores_on_cancel() {
        use crate::cursor::{CursorIcon, CursorImage};

        let (_event_loop, mut state, _output) = headless_state();
        state.shell.cursor.set(CursorImage::Named(CursorIcon::Text));
        state.shell.cursor.rest();
        assert_eq!(state.shell.cursor.shown(), CursorImage::Hidden);

        state.start_kill_window();
        assert!(state.picking());
        assert_eq!(
            state.shell.cursor.shown(),
            CursorImage::Named(CursorIcon::Crosshair)
        );

        state.give_up_pick(crate::seat::events::InputTime::now());
        assert!(!state.picking());
        assert_eq!(
            state.shell.cursor.shown(),
            CursorImage::Named(CursorIcon::Text)
        );
    }

    #[test]
    fn corner_scale_springs_smoothly_without_theme_fade_and_snaps_when_animations_off() {
        let (_event_loop, mut state, _output) = headless_state();
        state.shell.desktop.animations.enabled = true;
        state.shell.desktop.look.corner_scale = 1.0;
        state.shell.corner_scale = None;

        let mut larger = state.shell.desktop.clone();
        larger.look.corner_scale = 2.0;
        let started = Instant::now();
        state.apply_desktop(larger);

        assert!(
            state.shell.theme_fade.is_none(),
            "corner_scale change must not freeze outputs with ThemeFade"
        );
        assert!(
            state.shell.corner_scale.is_some(),
            "corner_scale change must launch a smooth compositor spring"
        );
        assert!(state.shell.animating());
        let mid = state
            .shell
            .corner_scale(started + Duration::from_millis(60));
        assert!(
            mid > 1.05 && mid < 1.98,
            "mid-flight corner_scale should smoothly interpolate between 1.0 and 2.0, got {mid}"
        );
        let settled = state.shell.corner_scale(started + Duration::from_secs(2));
        assert!(
            (settled - 2.0).abs() < 1e-4,
            "settled corner_scale should reach target 2.0, got {settled}"
        );

        // Turning animations off snaps immediately without holding an active spring.
        let mut snapped = state.shell.desktop.clone();
        snapped.animations.enabled = false;
        snapped.look.corner_scale = 0.0;
        state.apply_desktop(snapped);
        assert!(state.shell.corner_scale.is_none());
        assert_eq!(state.shell.corner_scale(Instant::now()), 0.0);
    }

    fn populate_sdr_capture_pane(state: &mut State, output: &Output, now: Instant) {
        use crate::{
            backend::gpu::{Capture, CaptureInto},
            color::Description,
            geometry::Rectangle,
            render::{Painted, target::Target},
        };

        state.shell.desktop.glass = true;
        // Full-res Gaussian clarity allocates a dynamic per-pane SDR capture backdrop.
        state.shell.desktop.shell_optics.clarity = 1.0;
        state.shell.performance.shown = true;
        state
            .shell
            .performance
            .write(&state.shell.typesetter, now, true, || {
                crate::performance::Session {
                    renderer: "test".to_owned(),
                    up: Duration::ZERO,
                    windows: 0,
                    clients: 0,
                }
            });
        let hdr = Target::of(Description::hdr(0.013, 1000.0, 203.0));
        let empty = Painted::default();
        let mut captures = vec![Capture {
            cursor: false,
            as_shown: true,
            into: CaptureInto::Memory {
                region: Rectangle::new((0, 0).into(), (4, 4).into()),
                done: Box::new(|image| assert!(image.is_ok(), "HDR capture failed")),
            },
        }];
        state.backend.gpu_mut().hand_out(
            &mut captures,
            output,
            &hdr,
            &mut state.shell,
            now,
            &empty,
            Some(1),
        );
    }

    fn gpu_bucket_textures(state: &State, what: &str) -> usize {
        state
            .backend
            .gpu()
            .renderer
            .gpu_memory()
            .0
            .iter()
            .find(|holding| holding.what == what)
            .map_or(0, |holding| holding.textures)
    }

    #[test]
    fn backend_idle_cleanup_drains_released_dmabufs_and_expired_sdr_capture_panes() {
        let (_event_loop, mut state, output) = headless_state_sized((128, 96));
        let t0 = Instant::now();
        populate_sdr_capture_pane(&mut state, &output, t0);
        assert_eq!(gpu_bucket_textures(&state, "glass backdrop"), 1);

        let due = state
            .backend
            .kept_until_at(t0)
            .expect("sdr_capture_panes must schedule an idle cleanup deadline");
        assert!(due <= t0 + Duration::from_secs(30));

        // Simulate an active frame with a released dmabuf when hardware allocation exists.
        state.backend.gpu_mut().note_frame(t0);
        let dropped_dmabuf = state
            .backend
            .gpu_mut()
            .shared_target((32, 32))
            .map(|(dmabuf, texture)| {
                drop(texture);
                drop(dmabuf);
            })
            .is_ok();
        if dropped_dmabuf {
            assert!(state.backend.gpu().renderer.has_released());
            let idle_due = state
                .backend
                .kept_until_at(t0)
                .expect("released dmabuf must schedule short idle drain deadline");
            assert!(idle_due <= t0 + Duration::from_millis(50));

            // Inside the 50 ms active window, let_go_of_kept preserves active pacing.
            state.backend.let_go_of_kept(t0 + Duration::from_millis(10));
            assert!(state.backend.gpu().renderer.has_released());
        }

        // Past both the 50 ms idle drain window and 30 s SDR capture TTL, everything drains.
        state.backend.let_go_of_kept(t0 + Duration::from_secs(31));
        assert!(!state.backend.gpu().renderer.has_released());
        assert_eq!(
            gpu_bucket_textures(&state, "glass backdrop"),
            0,
            "expired sdr_capture_panes must be released at idle"
        );
    }

    #[test]
    fn output_unplugged_forgets_wallpaper_textures_and_sdr_capture_panes() {
        let (_event_loop, mut state, primary) = headless_state_sized((128, 96));
        state.shell.desktop.glass = true;
        state.frame();
        let baseline_wallpapers = gpu_bucket_textures(&state, "wallpaper");

        let extra = state
            .add_output(Some((128, 96).into()), None, Some("EXTRA-1"))
            .expect("add second output");
        // Keep a clone simulating a client wl_output surviving unplug.
        let held_extra = extra.clone();
        state.frame();
        let now = Instant::now();
        populate_sdr_capture_pane(&mut state, &extra, now);
        assert!(
            gpu_bucket_textures(&state, "wallpaper") > baseline_wallpapers,
            "second output should hold a cached wallpaper texture before unplug"
        );
        assert_eq!(gpu_bucket_textures(&state, "glass backdrop"), 1);

        state.remove_output(&extra).expect("remove second output");
        state.backend.gpu_mut().cleanup();
        assert_eq!(
            gpu_bucket_textures(&state, "wallpaper"),
            baseline_wallpapers,
            "unplugging output must release wallpaper textures even while Output clone lives"
        );
        assert_eq!(
            gpu_bucket_textures(&state, "glass backdrop"),
            0,
            "unplugging output must drop its sdr_capture_panes entry"
        );
        drop((held_extra, primary));
    }
}
