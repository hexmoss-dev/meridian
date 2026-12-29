//! The session's settings, read from Meridian's settings files on a thread
//! of their own, which follows the files on a loop of its own. Every
//! change reads them all again and hands them to the compositor.

use std::{
    cell::RefCell,
    io,
    os::fd::AsFd,
    rc::Rc,
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};

use calloop::{
    EventLoop, Interest, LoopHandle, Mode, PostAction,
    channel::{self, Channel, Sender},
    generic::Generic,
};
use meridian_text::Font;
use tracing::warn;

use super::{
    BorderGradient, ButtonLayout, Desktop, Hinting, Input, KeyRepeat, KeyboardLayout, Optics,
    WindowBorder, WorkspaceCount, parse_color,
    shortcuts::{
        Binding, active_meridian_bindings, command_shortcuts, shortcuts_of, window_bindings,
    },
    style,
};
use crate::{
    config::SettingsSource,
    control::{Response, StyleAsk},
};

thread_local! {
    static CONFIG: RefCell<Option<meridian_config::Store>> = const { RefCell::new(None) };
    static STYLE_KEYS: RefCell<Option<style::Keys>> = const { RefCell::new(None) };
}

pub(crate) enum SettingsTold {
    Desktop(Box<Desktop>),
    Style(Box<Response>),
}

type Job = Box<dyn FnOnce() + Send>;

/// Reads the session's settings until dropped.
pub struct Watcher {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    told: Sender<SettingsTold>,
}

impl Watcher {
    /// Returns the settings as they are, and hands them over again whenever
    /// they change.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(
        source: SettingsSource,
        told: Sender<SettingsTold>,
    ) -> io::Result<(Self, Desktop)> {
        let (started, starting) = mpsc::channel();
        let (jobs, inbox) = channel::channel();
        let changed = told.clone();
        let thread = thread::Builder::new()
            .name("settings".to_owned())
            .spawn(move || {
                let store = Rc::new(Store::open(&source));
                CONFIG.set(store.config.clone());
                STYLE_KEYS.set(Some(store.style_keys()));
                let _ = started.send(store.read());
                let watched = Rc::downgrade(&store);
                let changed = move || {
                    if let Some(store) = watched.upgrade() {
                        let read = Box::new(store.read());
                        let _ = changed.send(SettingsTold::Desktop(read));
                    }
                };
                if let Err(error) = run(&store, inbox, changed) {
                    warn!("the settings thread stopped: {error}");
                }
            })?;
        let read = starting
            .recv()
            .map_err(|_| io::Error::other("the settings thread stopped starting"))?;
        Ok((
            Self {
                jobs: Some(jobs),
                thread: Some(thread),
                told,
            },
            read,
        ))
    }
}

impl Watcher {
    /// Keeps how much brighter or dimmer than the light calls for the
    /// brightness was set by hand.
    pub fn keep_brightness_offset(&self, offset: f64) {
        self.give(move || {
            CONFIG.with_borrow(|config| {
                let kept = config.as_ref().map(|config| {
                    config.update::<meridian_config::groups::LearnedBrightness>(|learned| {
                        learned.offset = offset.clamp(-1.0, 1.0);
                    })
                });
                if let Some(Err(error)) = kept {
                    warn!("the brightness offset {offset} was not kept: {error}");
                }
            });
        });
    }
}

impl Watcher {
    pub(crate) fn ask_style(&self, ask: StyleAsk, answered: bool) {
        let told = self.told.clone();
        self.give(move || {
            let response = STYLE_KEYS.with_borrow(|keys| match keys {
                Some(keys) => keys.answer(ask).map_err(|error| error.to_string()),
                None => Err("no settings here".to_owned()),
            });
            let response = response.unwrap_or_else(|error| {
                if !answered {
                    warn!("the style was not changed: {error}");
                }
                Response::error(error)
            });
            if answered {
                let _ = told.send(SettingsTold::Style(Box::new(response)));
            }
        });
    }
}

impl Watcher {
    fn give(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Box::new(job));
        }
    }
}

fn run(store: &Store, inbox: Channel<Job>, changed: impl Fn() + 'static) -> io::Result<()> {
    let mut event_loop = EventLoop::<()>::try_new()?;
    let stop = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(inbox, move |event, (), ()| match event {
            channel::Event::Msg(job) => job(),
            channel::Event::Closed => stop.stop(),
        })
        .map_err(|error| error.error)?;
    store.follow(&event_loop.handle(), changed);
    event_loop
        .run(None, &mut (), |()| {})
        .map_err(io::Error::from)
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Store {
    config: Option<meridian_config::Store>,
}

impl Store {
    fn open(source: &SettingsSource) -> Self {
        Self {
            config: match source {
                SettingsSource::Files(config) => Some(config.clone()),
                SettingsSource::Session => Some(meridian_config::Store::desktop()),
                SettingsSource::Fixed => None,
            },
        }
    }

    fn style_keys(&self) -> style::Keys {
        style::Keys::new(self.config.clone())
    }

    fn follow(&self, handle: &LoopHandle<'_, ()>, changed: impl Fn() + 'static) {
        let Some(config) = &self.config else {
            return;
        };
        let followed = config
            .watch()
            .map_err(io::Error::other)
            .and_then(|mut watcher| {
                let fd = watcher.as_fd().try_clone_to_owned()?;
                let files = Generic::new(fd, Interest::READ, Mode::Level);
                handle
                    .insert_source(files, move |_, _, ()| {
                        if !watcher.changed().is_empty() {
                            changed();
                        }
                        Ok(PostAction::Continue)
                    })
                    .map_err(|error| io::Error::from(error.error))
            });
        if let Err(error) = followed {
            warn!("the settings files are not followed: {error}");
        }
    }

    fn read(&self) -> Desktop {
        let mut desktop = Desktop::default();
        let look = &mut desktop.look;
        if let Some(config) = &self.config {
            read_fonts(look, &config.get());
            let windows = config.get::<meridian_config::groups::Windows>();
            look.buttons = ButtonLayout::parse(&windows.button_layout);
        }
        if let Some(config) = &self.config {
            let appearance = config.get::<meridian_config::groups::Appearance>();
            look.dark = appearance.style == meridian_config::groups::Style::Dark;
            look.shell_dark = appearance.shell_dark;
            look.accent = meridian_accent::of(&appearance, &config.get());
            look.corner_scale = appearance.corners.scale();
            look.simple_corners = appearance.simple_corners;
            look.colored_window_buttons = appearance.colored_window_buttons;
        }
        if let Some(config) = &self.config {
            let themes = config.get::<meridian_config::groups::Themes>();
            look.cursor_theme = themes.cursor_of(look.dark).into();
            look.cursor_size = themes.cursor_size;
            look.toolkits = Some(toolkit_look(config, &themes, look.dark));
            look.icon_theme = themes.icons;
        }
        if let Some(config) = &self.config {
            read_wallpaper(&mut look.wallpaper, config.get());
        }
        if let Some(config) = &self.config {
            read_motion(&mut desktop.animations, &config.get());
        }
        if let Some(config) = &self.config {
            look.border = window_border(&config.get());
            read_glass_and_surfaces(&mut desktop, config);
        }
        let input = &mut desktop.input;
        self.read_shortcuts(input);
        if let Some(config) = &self.config {
            read_displays(&mut desktop, config.get(), &config.get());
            desktop.live_previews = config.get::<meridian_config::groups::Dock>().live_previews;
        }
        if let Some(config) = &self.config {
            read_device(&mut desktop.behaviour, config);
            let mouse = config.get::<meridian_config::groups::Mouse>();
            desktop.behaviour.pointer_hides_while_typing = mouse.pointer_hides_while_typing;
            desktop.behaviour.pointer_hides_when_still = (mouse.pointer_hides_when_still > 0)
                .then(|| Duration::from_secs(mouse.pointer_hides_when_still.into()));
            desktop.input.mouse = mouse;
            let performance = config.get::<meridian_config::groups::Performance>();
            desktop.behaviour.performance_overlay = performance.overlay;
            desktop.behaviour.cpu_for_focused_app = performance.cpu_for_focused_app;
            desktop.behaviour.vram_for_focused_app = performance.vram_for_focused_app;
            let keyboard = config.get::<meridian_config::groups::Keyboard>();
            desktop.input.layout =
                KeyboardLayout::from_layouts(&keyboard.layouts, &keyboard.xkb_options);
            desktop.input.repeat = KeyRepeat::from_settings(
                keyboard.repeat,
                keyboard.repeat_interval,
                keyboard.repeat_delay,
            );
            desktop.behaviour.screen_time =
                config.get::<meridian_config::groups::Privacy>().screen_time;
            let toggles = config.get::<meridian_config::groups::Toggles>();
            desktop.behaviour.rotation_locked = toggles.rotation_locked;
            read_windows(&mut desktop.behaviour, &config.get());
            desktop.window_rules = super::rules::read_window_rules(&config.get());
            let power = config.get::<meridian_config::groups::Power>();
            desktop.behaviour.power_button = power.power_button;
            desktop.behaviour.lid_close = power.lid_close;
            desktop.behaviour.sleep_on_cover_close = power.sleep_on_cover_close;
            desktop.idle_refresh_step_down = power.idle_refresh_step_down;
            let workspaces = config.get::<meridian_config::groups::Workspaces>();
            if !workspaces.dynamic {
                desktop.workspaces = WorkspaceCount::Fixed(
                    usize::try_from(workspaces.count)
                        .unwrap_or(1)
                        .clamp(1, crate::workspaces::MAX_WORKSPACES),
                );
            }
            let sound = config.get::<meridian_config::groups::Sound>();
            desktop.vibration = super::Vibration {
                long_press: sound.vibrate_long_press,
                edges: sound.vibrate_edges,
                keys: sound.vibrate_keys,
                controls: sound.vibrate_controls,
                strength: sound.vibration_strength,
            };
        }
        desktop
    }

    fn read_shortcuts(&self, input: &mut Input) {
        let Some(config) = &self.config else {
            return;
        };
        let shortcuts = config.get::<meridian_config::groups::Shortcuts>();
        let accelerators = |bindings: Vec<Binding>| {
            bindings
                .into_iter()
                .map(|binding| {
                    let listed = shortcuts.of(binding.key);
                    (binding, listed)
                })
                .collect::<Vec<_>>()
        };
        let clipboard_history = config
            .get::<meridian_config::groups::Privacy>()
            .clipboard_history;
        // Meridian's own first, which win where one of the window
        // manager's is given the same keys.
        input.shortcuts = shortcuts_of(
            accelerators(active_meridian_bindings(clipboard_history))
                .into_iter()
                .chain(accelerators(window_bindings())),
        );
        input.shortcuts.extend(command_shortcuts(
            shortcuts
                .custom
                .into_iter()
                .map(|custom| (custom.command, custom.accelerator)),
        ));
    }
}

fn read_glass_and_surfaces(desktop: &mut Desktop, config: &meridian_config::Store) {
    let glass = config.get::<meridian_config::groups::Glass>();
    desktop.glass = glass.enabled;
    desktop.glass_apps = glass.apps;
    desktop.glass_apps_active_only = glass.apps_active_only;
    desktop.shell_optics = Optics {
        clarity: glass.clarity,
    };
    desktop.app_optics = Optics {
        clarity: glass.apps_clarity,
    };
    desktop.look.glass_tint = if glass.tint {
        meridian_accent::glass_tint(glass.tint_strength)
    } else {
        0.0
    };
    desktop.look.glass_clarity = glass.clarity as f32;
    let surfaces = config.get::<meridian_config::groups::Surfaces>();
    desktop.look.surface_tint = if surfaces.tint {
        meridian_accent::surface_tint(surfaces.tint_strength)
    } else {
        0.0
    };
}

fn read_fonts(look: &mut super::Look, fonts: &meridian_config::groups::Fonts) {
    look.title_font = match (fonts.titlebar.as_str(), fonts.interface.as_str()) {
        ("", "") => Font::HEADING,
        ("", interface) => Font::from_description(interface).bold(),
        (title, _) => Font::from_description(title),
    };
    look.monospace_font.clone_from(&fonts.monospace);
    look.hinting = Hinting::parse(fonts.hinting.name());
}

fn toolkit_look(
    config: &meridian_config::Store,
    themes: &meridian_config::groups::Themes,
    dark: bool,
) -> super::ToolkitLook {
    let fonts = config.get::<meridian_config::groups::Fonts>();
    let sound = config.get::<meridian_config::groups::Sound>();
    let windows = config.get::<meridian_config::groups::Windows>();
    super::ToolkitLook {
        theme: meridian_themes::gtk_theme_shown(
            &themes.gtk,
            dark,
            &meridian_themes::folders("themes"),
        ),
        font: fonts.interface,
        antialiasing: fonts.antialiasing,
        hinting: fonts.hinting,
        text_scaling: fonts.text_scaling,
        sound_theme: sound.theme,
        event_sounds: sound.event_sounds,
        button_layout: windows.button_layout,
    }
}

fn read_wallpaper(wallpaper: &mut super::Wallpaper, set: meridian_config::groups::Wallpaper) {
    wallpaper.primary = parse_color(&set.color).unwrap_or(wallpaper.primary);
    wallpaper.secondary = parse_color(&set.second_color).unwrap_or(wallpaper.secondary);
    wallpaper.shading = set.shading;
    wallpaper.picture = set.picture;
    wallpaper.dark_picture = set.dark_picture;
    wallpaper.placement = set.placement;
}

fn read_windows(behaviour: &mut super::Behaviour, windows: &meridian_config::groups::Windows) {
    behaviour.resize_with_right_button = windows.resize_with_right_button;
    behaviour.edge_tiling = windows.edge_tiling;
    behaviour.cascade_windows = windows.cascade_windows;
    behaviour.swallow_terminals = windows.swallow_terminals;
    let (inner, outer) = windows.gaps();
    behaviour.tile_gaps = super::TileGaps {
        inner: i32::try_from(inner).unwrap_or(0),
        outer: i32::try_from(outer).unwrap_or(0),
    };
    behaviour.snap_layouts = windows.snap_layouts;
    behaviour.hot_corner = windows.hot_corner;
    behaviour.overview_hides_top_bar = windows.overview_hides_top_bar;
    behaviour.overview_hides_dock = windows.overview_hides_dock;
}

fn read_device(behaviour: &mut super::Behaviour, config: &meridian_config::Store) {
    use meridian_config::groups::DeviceSettings;
    let device = meridian_device::of(&config.get());
    let settings: DeviceSettings = config.clone().on(device).get();
    behaviour.handheld = device.handheld();
    behaviour.num_lock_at_start = settings.num_lock_at_start;
    behaviour.double_tap_to_wake = settings.double_tap_to_wake;
    behaviour.bottom_edge_gestures = settings.bottom_edge_gestures;
}

fn read_displays(
    desktop: &mut Desktop,
    displays: meridian_config::groups::Displays,
    learned: &meridian_config::groups::LearnedBrightness,
) {
    use meridian_config::groups::VariableRefreshRate;
    desktop.layouts = displays.layouts;
    desktop.eight_bit = displays.eight_bit;
    desktop.sdr_brightness = Some(displays.sdr_brightness);
    desktop.hdr_peaks = displays.hdr_peak;
    desktop.variable_refresh_rate_always =
        displays.variable_refresh_rate == VariableRefreshRate::Always;
    desktop.full_rate_pointer = displays.full_rate_pointer;
    desktop.overlay_planes_off = !displays.overlay_planes;
    desktop.night_light = super::NightLight {
        enabled: displays.night_light,
        temperature: displays.night_light_temperature,
        scheduled: displays.night_light_scheduled,
        from: displays.night_light_from,
        to: displays.night_light_to,
    };
    desktop.auto_brightness = super::AutoBrightness {
        enabled: displays.auto_brightness,
        offset: learned.offset,
        lowest: displays.lowest_brightness,
    };
}

fn window_border(borders: &meridian_config::groups::WindowBorders) -> Option<WindowBorder> {
    if !borders.enabled {
        return None;
    }
    let gradient = |set: &meridian_config::groups::BorderGradient| {
        let grey = [0.47, 0.46, 0.48, 1.0];
        BorderGradient {
            start: parse_color(&set.start).unwrap_or(grey),
            end: parse_color(&set.end).unwrap_or(grey),
            angle: f64::from(set.angle % 360),
        }
    };
    Some(WindowBorder {
        width: i32::try_from(borders.width).unwrap_or(1),
        colors: (!borders.default_colors)
            .then(|| [gradient(&borders.focused), gradient(&borders.others)]),
    })
}

fn read_motion(animations: &mut super::Animations, motion: &meridian_config::groups::Motion) {
    use meridian_config::groups::MotionStyle as ConfigMotionStyle;
    *animations = super::Animations {
        enabled: motion.animations,
        speed: motion.speed,
        minimize: motion.minimize_effect,
        style: match motion.style {
            ConfigMotionStyle::DepthPeel => super::MotionStyle::DepthPeel,
            ConfigMotionStyle::MagneticFan => super::MotionStyle::MagneticFan,
            ConfigMotionStyle::StackLift => super::MotionStyle::StackLift,
        },
        reduced: motion.reduced_motion,
    };
}

#[cfg(test)]
mod tests;
