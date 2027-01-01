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
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, channel, generic::Generic};
use wayland_protocols::xdg::toplevel_drag::v1::server::xdg_toplevel_drag_v1::XdgToplevelDragV1;
use wayland_server::{
    Client, DisplayHandle,
    backend::{ClientData, ClientId, DisconnectReason},
};

use crate::{
    backend::{
        Backend,
        gpu::{LossAction, Recovery},
    },
    capture::Captures,
    clock,
    control::{ControlSocket, Reply, Subscriber},
    curtain::Curtain,
    eis::Eis,
    geometry::{Logical, Point},
    global_shortcuts::GlobalShortcuts,
    hdr::Hdr,
    idle::Idle,
    input_capture::InputCapture,
    keyboard::SuperTap,
    layers::LayerSurface,
    outputs::{
        Head, Output, gamma::GammaControls, management::OutputManagement, power::PowerManagement,
    },
    pointer::HotCorner,
    priority::Priority,
    seat::{Seat, keyboard::Keycode, serials::Serials, tablet::Tablets},
    session::{DesktopSession, ShellActions},
    settings::{KeyboardLayout, Wallpaper, Watcher, WindowButton},
    spawner::Spawner,
    tablet::Pen,
    toplevels::{Dock, Toplevels},
    touch::Finger,
    wallpaper::{self, Picture},
    window::WindowId,
    workspaces::WorkspaceList,
    x11::{X11Display, Xwayland},
};

#[cfg(test)]
use crate::config::{BackendKind, Config, SettingsSource};

mod frame;
mod settings;
mod shell;
mod spawn;
mod startup;
mod suspended;

#[cfg(test)]
pub(crate) use self::shell::MAX_STYLE_SILENT;
pub use self::shell::{Closing, DragIcon, Leaving, PcPointer, Shell};

/// The frame clock's tick while no output has a refresh rate.
pub(crate) const FRAME: Duration = Duration::from_micros(16_667);

pub(crate) struct FramePacing {
    last_frame: Instant,
    next_frame: Option<Instant>,
    frame_asked: Option<Instant>,
    pub(crate) hidden_told: Instant,
    pub(crate) timed: Vec<crate::pacing::Timed>,
    pub(crate) timed_wake: Option<Instant>,
    pub(crate) timed_not_before: Vec<(Output, Instant)>,
    pub(crate) fifo_surfaces: usize,
    pub(crate) unfinished: Vec<Client>,
    pointer_drawn: Point<f64, Logical>,
    pub(crate) trail: crate::trail::Trail,
    pointer_told: Point<f64, Logical>,
    pc_pointer_told: Option<Point<f64, Logical>>,
    early_frame: bool,
    /// The windows the last frame had out of sight, drawing at a crawl.
    pub(crate) out_of_sight: Vec<WindowId>,
    idle_warming: frame::IdleWarming,
    gpu_recovery: Recovery,
    pub(crate) dmabuf_imports: crate::dmabuf::Preimported,
    icon_wake: meridian_renderer::icon::Wake,
    #[cfg(test)]
    pub(crate) refresh_policy_checks: usize,
}

#[derive(Default)]
pub struct PointerInteraction {
    /// The titlebar button the pointer went down on.
    pub pressed_button: Option<(WindowId, WindowButton)>,
    /// The titlebar last clicked, and when, for telling a double click.
    pub last_titlebar_click: Option<(WindowId, Instant)>,
    pub hot_corner: HotCorner,
    /// Scrolled with Super held towards the next workspace, or back, in
    /// workspaces, short of one.
    pub workspace_scroll: f64,
    /// A touchpad or continuous scroll started without Super stays with the
    /// client until it stops so pressing Super mid-scroll does not hijack it.
    pub(crate) client_scrolling: bool,
    pub(crate) swipe: Option<crate::gestures::Swipe>,
    pub(crate) pinch: Option<crate::gestures::Pinch>,
    /// Toplevel drags clients made, and the one whose drag is on.
    pub toplevel_drags: Vec<XdgToplevelDragV1>,
    pub carried: Option<XdgToplevelDragV1>,
    /// The button whose press only closed the menus, and whose release goes
    /// nowhere either.
    pub closing_press: Option<u32>,
    pub(crate) pointer_away: bool,
    pub(crate) pointer_home: Option<Point<f64, Logical>>,
    pub pointer_held_told: bool,
    /// Pointer devices there are, which the seat advertises pointer for.
    pub pointers: usize,
}

pub struct TouchAndDevices {
    /// Fingers down, by the seat's touch ID.
    pub touches: HashMap<u32, Finger>,
    /// Touchscreens there are, which the seat has touch for.
    pub touchscreens: usize,
    pub(crate) finger_places: HashMap<u32, Point<f64, Logical>>,
    pub(crate) pending_touch_frame: Vec<crate::touch::PendingTouchEvent>,
    pub(crate) touch_pending_gen: u64,
    pub(crate) dark_taps: crate::dark_taps::DarkTaps,
    pub(crate) touch_gesture: Option<crate::touch_gestures::TouchGesture>,
    pub(crate) display_pens: HashSet<String>,
    pub pen: Pen,
    pub tablets: Tablets,
    pub(crate) devices: Vec<(String, crate::control::DeviceInfo)>,
    pub(crate) sensors: crate::sensors::Sensors,
    pub haptics: crate::haptics::Haptics,
}

pub struct KeyboardAndPower {
    /// Keys whose press a shortcut took, so their release is kept too.
    pub taken_keys: HashSet<Keycode>,
    pub super_tap: SuperTap,
    /// The layer surface last pressed on, which has the keyboard while it
    /// takes it and no window is focused since.
    pub layer_focus: Option<LayerSurface>,
    pub waking: crate::waking::Waking,
    /// The power button, while Meridian holds it from logind.
    pub power_key: Option<crate::power_key::PowerKey>,
    pub(crate) power_held: Option<crate::power_key::PowerHeld>,
    pub(crate) lid: crate::lid::Lid,
    pub shortcut_inhibitors: crate::seat::shortcuts_inhibit::ShortcutInhibitors,
    pub global_shortcuts: GlobalShortcuts,
}

pub struct ProtocolGlobals {
    /// Every display the backend drives, in the layout or not.
    pub heads: Vec<Head>,
    pub output_management: OutputManagement,
    pub power: PowerManagement,
    pub gamma: GammaControls,
    pub idle: Idle,
    pub eis: Eis,
    pub input_capture: InputCapture,
    pub hdr: Hdr,
    pub color_followers: crate::color::management::Followers,
    pub captures: Captures,
    pub toplevels: Toplevels,
    pub dock: Dock,
    pub app_menus: crate::app_menu::AppMenus,
    pub workspace_list: WorkspaceList,
    pub exports: crate::foreign::Exports,
    pub selections: crate::selection::Selections,
    pub activation: crate::activation::Tokens,
    pub frame_takers:
        Vec<crate::protocols::frames::meridian_output_frames_v1::MeridianOutputFramesV1>,
}

pub struct SessionRuntime {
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
    pub shell_actions: ShellActions,
    /// Being the desktop session, when it is.
    pub session: Option<DesktopSession>,
    /// Whether the session's start and end are heard.
    pub sounds: bool,
    /// Following the session's settings, unless they are fixed.
    pub settings: Option<Watcher>,
    /// Xwayland, while it runs.
    pub x11: Option<Xwayland>,
    /// The X11 display held for the session, Xwayland running on it or not.
    pub x11_display: Option<X11Display>,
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
    pub stream_session: Option<crate::stream_session::StreamSession>,
    pub(crate) startup_cursor: crate::cursor::StartupLaunches,
    pub(crate) autostart: crate::autostart::Autostart,
}

#[derive(Default)]
pub struct ControlState {
    pub control: Option<ControlSocket>,
    style_replies: VecDeque<Reply>,
    pub waits: Waits,
    pub subscribers: Vec<Subscriber>,
    pub(crate) told: crate::events::Told,
    /// The keyboard's layouts and the one in use, as subscribers were last
    /// told.
    pub told_layout: Option<(Vec<String>, usize)>,
}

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
    /// Active full-session locks; non-zero withholds data-control selection offers.
    pub(crate) lock_depth: Arc<AtomicUsize>,
    pub backend: Backend,
    pub shell: Shell,
    pub seat: Seat,
    pub socket_name: Option<OsString>,
    /// Set for everything Meridian runs.
    pub environment: Vec<(OsString, OsString)>,
    pub(crate) pacing: FramePacing,
    pub pointer: PointerInteraction,
    pub touch: TouchAndDevices,
    pub keys: KeyboardAndPower,
    pub protocols: ProtocolGlobals,
    pub runtime: SessionRuntime,
    pub control_state: ControlState,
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
    /// The sandbox it connected from, through a security context or peer credentials.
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

impl State {
    pub fn add_client(&mut self, stream: UnixStream) {
        self.insert_client(stream, None);
    }

    pub(crate) fn add_socket_client(&mut self, stream: UnixStream) {
        let sandbox = crate::security::detected_sandbox(&stream);
        self.insert_client(stream, sandbox);
    }

    pub(crate) fn insert_client(
        &mut self,
        stream: UnixStream,
        sandbox: Option<crate::control::Sandbox>,
    ) {
        if let Err(error) = self.display.insert_client(
            stream,
            Arc::new(ClientState {
                sandbox,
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
        self.prune_dead_style_silent();
        self.protocols.captures.drop_gpu_caches();
        self.pacing.dmabuf_imports.drop_all();
        self.backend.drop_gpu_caches();
    }

    pub(crate) fn recover_gpu(&mut self) -> bool {
        if !self.backend.gpu().renderer.device_lost() {
            return true;
        }
        let now = Instant::now();
        let already_software = self.backend.gpu().node().is_none();
        match self.pacing.gpu_recovery.on_loss(now, already_software) {
            LossAction::WaitUntil(at) => {
                if self.pacing.gpu_recovery.take_log_once() {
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
                    .wake_with(Arc::clone(&self.pacing.icon_wake));
                gpu.assets.theme_icons.set_accent(accent);
                self.backend.forget_contents();
                self.tell_buffer_preferences();
                self.backend.take_hdr_changed();
                self.hdr_refresh();
                self.tell_colors();
                self.protocols
                    .captures
                    .refresh_constraints(self.backend.gpu());
                self.pacing.gpu_recovery.on_recovered();
                self.load_wallpaper();
                self.pacing.idle_warming.arm(now);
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
                    self.pacing.gpu_recovery.on_failure(now);
                }
                false
            }
        }
    }

    fn turn_deadlines(
        &self,
        now: Instant,
        most: Option<Duration>,
    ) -> (Option<Instant>, Option<Instant>) {
        // While every display is about to show a frame, the next waits for
        // one to say it has; the deadline after that is only there in case
        // none ever does.
        let due = self.pacing.next_frame.map(|due| {
            if self.backend.takes_frame(self.shell.performance.draws(now)) {
                due
            } else {
                self.frame_due(now).unwrap_or(now + self.refresh())
            }
        });
        let kept = [
            self.backend.kept_until(),
            self.shell.canvas_pictures_until(),
            self.pacing.timed_wake,
            self.backend.gauge_due(),
            self.pacing.gpu_recovery.retry_at(),
            self.warm_due(),
        ];
        let deadline = [due, most.map(|most| now + most)]
            .into_iter()
            .chain(kept)
            .flatten()
            .min();
        // A frame or commit-timing deadline is slept to in two steps, the last
        // short enough not to oversleep.
        let paced = [due, self.pacing.timed_wake].into_iter().flatten().min();
        let early = paced
            .filter(|&at| deadline == Some(at))
            .and_then(|at| at.checked_sub(clock::WAKE_EARLY))
            .filter(|&early| early > now);
        (deadline, early)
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
        let (deadline, early) = self.turn_deadlines(now, most);
        event_loop
            .dispatch(
                early
                    .or(deadline)
                    .map(|wake| wake.saturating_duration_since(now)),
                self,
            )
            .context("running the event loop")?;
        self.keys.waking.look();
        self.watch_gauge_fences();
        if self
            .backend
            .gauge_due()
            .is_some_and(|due| due <= Instant::now())
        {
            self.queue_frame();
        }
        let pc_pointer = self.shell.pc_pointer.as_ref().map(|pc| pc.location);
        if self.shell.pointer != self.pacing.pointer_told
            || pc_pointer != self.pacing.pc_pointer_told
        {
            self.pacing.pointer_told = self.shell.pointer;
            self.pacing.pc_pointer_told = pc_pointer;
            let leads = self.cursor_leads();
            self.backend.pointer_moved(&self.shell, leads);
        }
        let now = Instant::now();
        if self.pacing.timed_wake.is_some_and(|at| at <= now) {
            self.pacing.timed_wake = None;
            let release = self.release_timed_updates(now);
            self.set_timed_wake(release.wake);
            if release.queues_frame(!self.pacing.unfinished.is_empty()) {
                if !release.applied {
                    self.backend.update_let_through();
                }
                if release.not_before.is_empty() {
                    self.queue_frame();
                } else {
                    self.frame_at(now);
                }
            }
        }
        if self.backend.let_go_of_kept(now) && !self.backend.gpu().renderer.device_lost() {
            self.queue_frame();
        }
        self.shell.let_go_of_canvas_pictures(now);
        if self.backend.gpu().renderer.device_lost()
            && self
                .pacing
                .gpu_recovery
                .retry_at()
                .is_none_or(|at| at <= now)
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
            && self.pacing.next_frame.is_some_and(|due| due <= now)
            && self.backend.takes_frame(self.shell.performance.draws(now))
        {
            self.frame();
            self.watch_gauge_fences();
        }
        if !self.stopped.get() {
            self.step_idle_warming(Instant::now());
        }
        self.flush();
        Ok(())
    }

    /// Delivers completed gauge and tint GPU readbacks to clients immediately
    /// without waiting for the next output refresh.
    pub(crate) fn harvest_ready_gauges(&mut self) {
        let ready = self.backend.harvest_ready_gauges(&self.shell.canvases);
        let delivered = !ready.behind.is_empty() || !ready.tints.is_empty();
        for (surface, light) in ready.behind {
            crate::canvas::tell_behind(&surface, light);
        }
        for (surface, color) in ready.tints {
            crate::canvas::tell_tint(&surface, Some(color));
        }
        if delivered {
            self.flush();
        }
    }

    /// Harvests any immediately ready gauge readbacks and registers `calloop`
    /// watches on newly submitted readback sync files so completions wake the
    /// event loop at once.
    pub(crate) fn watch_gauge_fences(&mut self) {
        self.harvest_ready_gauges();
        for fence in self.backend.take_gauge_fences() {
            let inserted = self.loop_handle.insert_source(
                Generic::new(fence, Interest::READ, Mode::OneShot),
                |_, _, state| {
                    state.harvest_ready_gauges();
                    Ok(PostAction::Remove)
                },
            );
            if let Err(error) = inserted {
                tracing::warn!("could not watch gauge readback fence: {error}");
            }
        }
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

#[cfg(test)]
pub(crate) mod tests;
