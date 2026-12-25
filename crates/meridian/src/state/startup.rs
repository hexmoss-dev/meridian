//! Compositor initialization: Wayland display, backend, globals, watchers, and timers.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    sync::Arc,
    time::Instant,
};

use anyhow::Context;
use calloop::{
    EventLoop, Interest, LoopHandle, Mode, PostAction, channel,
    generic::Generic,
    ping,
    timer::{TimeoutAction, Timer},
};
use wayland_server::{Display, DisplayHandle, ListeningSocket, backend::ClientId};

use super::{Shell, State, Waits, frame};
use crate::{
    backend::{
        Backend, flip_log::FlipLog, gpu::Recovery, headless::Headless, nested::Nested, tty::Tty,
    },
    capture::Captures,
    config::{BackendKind, Config, SettingsSource},
    eis::Eis,
    geometry::Point,
    global_shortcuts::GlobalShortcuts,
    hdr::{self, Hdr},
    idle::Idle,
    input_capture::InputCapture,
    keyboard::SuperTap,
    night_light,
    outputs::{gamma::GammaControls, management::OutputManagement, power::PowerManagement},
    pointer::HotCorner,
    priority::Priority,
    screen_time::{self, ScreenTime},
    seat::{Seat, keyboard::XkbConfig, tablet::Tablets},
    session::{self, ShellActions},
    settings::Input,
    spawner::{self, Spawner},
    tablet::Pen,
    text_input,
    toplevels::{Dock, Toplevels},
    wallpaper::{self, Picture},
    window_sizes::WindowSizes,
    workspaces::WorkspaceList,
};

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
            client_scrolling: false,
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
            && let Some((asked, initial_orientation)) = crate::sensors::watch(
                &self.loop_handle,
                system_bus,
                session::bus_address(&config.environment, session::BusType::Session),
            )
        {
            self.follow_sensors(asked, &initial_orientation);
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

fn new_seat(input: &Input) -> anyhow::Result<Seat> {
    let (delay, rate) = (input.repeat.delay_ms, input.repeat.rate);
    Seat::new(crate::keyboard::xkb_config(&input.layout), rate, delay).or_else(|error| {
        tracing::warn!(layout = ?input.layout, "no keymap for the layouts set: {error}");
        Seat::new(XkbConfig::default(), rate, delay).context("loading the keymap")
    })
}
