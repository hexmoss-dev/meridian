use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use futures_util::{Stream, StreamExt};
use meridian_config::{
    Group, Store,
    groups::{
        Appearance, Corners, Density as ConfigDensity, Fonts, Glass, HourFormat, Motion,
        MotionStyle as ConfigMotionStyle, Panel, StandaloneAppearance, Style, Submenus, Surfaces,
        Themes, WallpaperAccent,
    },
};

use zbus::{Connection, Message, OwnedVariant};

use crate::{Choices, Density, MotionStyle, Scheme};

fn motion_style_of(style: ConfigMotionStyle) -> MotionStyle {
    match style {
        ConfigMotionStyle::DepthPeel => MotionStyle::DepthPeel,
        ConfigMotionStyle::MagneticFan => MotionStyle::MagneticFan,
        ConfigMotionStyle::StackLift => MotionStyle::StackLift,
    }
}

fn density_of(density: ConfigDensity) -> Density {
    match density {
        ConfigDensity::Compact => Density::Compact,
        ConfigDensity::Default => Density::Default,
        ConfigDensity::Comfortable => Density::Comfortable,
    }
}

/// The choices the appearance, glass, surface, and motion settings hold, with
/// the accents the shell took from the `wallpaper`.
pub fn choices(
    appearance: &Appearance,
    wallpaper: &WallpaperAccent,
    glass: &Glass,
    surfaces: &Surfaces,
    motion: &Motion,
) -> Choices {
    Choices {
        scheme: match appearance.style {
            Style::Light => Scheme::Light,
            Style::Dark => Scheme::Dark,
        },
        accent: meridian_accent::of(appearance, wallpaper),
        glass: glass.enabled,
        glass_apps: glass.apps,
        glass_apps_active_only: glass.apps_active_only,
        app: false,
        glass_tint: glass_tint(glass.tint, glass.tint_strength),
        surface_tint: surface_tint(surfaces.tint, surfaces.tint_strength),
        glass_clarity: glass.clarity as f32,
        glass_apps_clarity: glass.apps_clarity as f32,
        shell_dark: appearance.shell_dark,
        corner_scale: appearance.corners.scale(),
        simple_corners: appearance.simple_corners,
        shadows: surfaces.shadows,
        density: density_of(appearance.density),
        inline_submenus: appearance.submenus == Submenus::Inline,
        colored_window_buttons: appearance.colored_window_buttons,
        motion_style: motion_style_of(motion.style),
    }
}

fn glass_tint(tint: bool, strength: f64) -> f32 {
    if tint {
        meridian_accent::glass_tint(strength)
    } else {
        0.0
    }
}

fn surface_tint(tint: bool, strength: f64) -> f32 {
    if tint {
        meridian_accent::surface_tint(strength)
    } else {
        0.0
    }
}

/// The session's settings the look is chosen by: its settings files, as
/// the session's own parts read them, or the Settings
/// portal, which an app reads them through in a sandbox or under another
/// compositor.
///
/// When the portal does not serve `org.hexmoss.meridian.appearance` (on another
/// compositor), corner shape comes from
/// `$XDG_CONFIG_HOME/meridian/standalone-appearance.toml` (or
/// `~/.config/meridian/standalone-appearance.toml`), defaulting to
/// `corners = "default"` (`corner_scale = 1.0`) and `simple-corners = true`
/// while color scheme and accent still follow the portal.
pub struct Session(Source);

#[derive(Default)]
struct Cached {
    choices: Option<Choices>,
    text: Option<(String, f64)>,
    monospace: Option<String>,
    rendering: Option<Rendering>,
    clock_24h: Option<bool>,
}

impl Cached {
    fn clear(&mut self) {
        self.choices = None;
        self.text = None;
        self.monospace = None;
        self.rendering = None;
        self.clock_24h = None;
    }
}

enum Source {
    Settings {
        config: Store,
        following: RefCell<Vec<meridian_loop::Source>>,
        cached: Rc<RefCell<Cached>>,
    },
    Portal(Rc<Portal>),
}

/// How the session has an app that draws itself draw: how glyphs are
/// fitted to the pixel grid, the icon theme, whether animations play, at
/// what speed, which motion preset is active, and whether less motion is
/// asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendering {
    pub hinting: String,
    pub icon_theme: String,
    pub animations: bool,
    pub speed: f64,
    pub reduced_motion: bool,
    pub motion_style: MotionStyle,
}

const INTERFACE: &str = "org.gnome.desktop.interface";
const APPEARANCE: &str = "org.freedesktop.appearance";
const MERIDIAN_APPEARANCE: &str = "org.hexmoss.meridian.appearance";
const MERIDIAN_GLASS: &str = "org.hexmoss.meridian.glass";
const MERIDIAN_MOTION: &str = "org.hexmoss.meridian.motion";
const MERIDIAN_PANEL: &str = "org.hexmoss.meridian.panel";
const MERIDIAN_SURFACES: &str = "org.hexmoss.meridian.surfaces";
const LOOK_KEYS: [&str; 26] = [
    "color-scheme",
    "accent-color",
    "font-name",
    "monospace-font-name",
    "text-scaling-factor",
    "font-hinting",
    "icon-theme",
    "enable-animations",
    "speed",
    "style",
    "reduced-motion",
    "contrast",
    "corners",
    "simple-corners",
    "density",
    "submenus",
    "colored-window-buttons",
    "enabled",
    "apps",
    "apps-active-only",
    "apps-clarity",
    "clarity",
    "tint",
    "tint-strength",
    "shadows",
    "clock-format",
];

const FOLLOWED_GROUPS: &[&str] = &[
    Appearance::NAME,
    Fonts::NAME,
    Glass::NAME,
    Motion::NAME,
    Panel::NAME,
    Surfaces::NAME,
    Themes::NAME,
    WallpaperAccent::NAME,
];

const STANDALONE_FOLLOWED_GROUPS: &[&str] =
    &[StandaloneAppearance::NAME, Surfaces::NAME, Glass::NAME];

fn config_text(config: &Store) -> (String, f64) {
    let fonts = config.get::<Fonts>();
    (fonts.interface, fonts.text_scaling)
}

fn config_monospace(config: &Store) -> String {
    config.get::<Fonts>().monospace
}

fn config_rendering(config: &Store) -> Rendering {
    let motion = config.get::<Motion>();
    Rendering {
        hinting: config.get::<Fonts>().hinting.name().to_owned(),
        icon_theme: config.get::<Themes>().icons,
        animations: motion.animations,
        speed: motion.speed,
        reduced_motion: motion.reduced_motion,
        motion_style: motion_style_of(motion.style),
    }
}

fn read_cached<T: Clone>(
    cache: &RefCell<Cached>,
    watched: bool,
    slot: impl Fn(&mut Cached) -> &mut Option<T>,
    load: impl FnOnce() -> T,
) -> T {
    if watched && let Some(value) = slot(&mut cache.borrow_mut()).as_ref() {
        return value.clone();
    }
    let loaded = load();
    if watched {
        *slot(&mut cache.borrow_mut()) = Some(loaded.clone());
    }
    loaded
}

fn cached_choices(config: &Store, watched: bool, cache: &RefCell<Cached>) -> Choices {
    read_cached(
        cache,
        watched,
        |cached| &mut cached.choices,
        || {
            choices(
                &config.get(),
                &config.get(),
                &config.get(),
                &config.get(),
                &config.get(),
            )
        },
    )
}

fn cached_text(config: &Store, watched: bool, cache: &RefCell<Cached>) -> (String, f64) {
    read_cached(
        cache,
        watched,
        |cached| &mut cached.text,
        || config_text(config),
    )
}

fn cached_monospace(config: &Store, watched: bool, cache: &RefCell<Cached>) -> String {
    read_cached(
        cache,
        watched,
        |cached| &mut cached.monospace,
        || config_monospace(config),
    )
}

fn config_clock_24h(config: &Store) -> bool {
    config.get::<Panel>().clock_format == HourFormat::TwentyFourHour
}

fn cached_rendering(config: &Store, watched: bool, cache: &RefCell<Cached>) -> Rendering {
    read_cached(
        cache,
        watched,
        |cached| &mut cached.rendering,
        || config_rendering(config),
    )
}

fn cached_clock_24h(config: &Store, watched: bool, cache: &RefCell<Cached>) -> bool {
    read_cached(
        cache,
        watched,
        |cached| &mut cached.clock_24h,
        || config_clock_24h(config),
    )
}

impl Session {
    /// The session's own settings, from its settings files.
    pub fn open() -> Self {
        Self(Source::Settings {
            config: Store::desktop(),
            following: RefCell::default(),
            cached: Rc::new(RefCell::new(Cached::default())),
        })
    }

    /// The Settings portal's, read asynchronously on `read_on` and followed on
    /// `followed` on the thread's loop. Starts from local/default settings and
    /// notifies listeners once the portal answers.
    pub fn portal(followed: &Connection, read_on: &Connection) -> Self {
        let portal = Rc::new(Portal::pending());
        let weak = Rc::downgrade(&portal);
        let followed = followed.clone();
        let read_on = read_on.clone();
        portal
            .changes
            .replace(Some(meridian_loop::Task::start(start_portal(
                weak, followed, read_on,
            ))));
        Self(Source::Portal(portal))
    }

    /// The Settings portal's on the session bus, connecting and reading
    /// asynchronously on the thread's loop without blocking startup.
    pub fn portal_session() -> Self {
        let portal = Rc::new(Portal::pending());
        let weak = Rc::downgrade(&portal);
        portal
            .changes
            .replace(Some(meridian_loop::Task::start(start_session_portal(weak))));
        Self(Source::Portal(portal))
    }

    pub fn choices(&self) -> Choices {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => cached_choices(config, !following.borrow().is_empty(), cached),
            Source::Portal(portal) => portal.choices(),
        }
    }

    /// The interface font as its description, empty when none is set, and
    /// how much larger than chosen all text is.
    pub fn text(&self) -> (String, f64) {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => cached_text(config, !following.borrow().is_empty(), cached),
            Source::Portal(portal) if !portal.ready.get() => cached_text(
                &portal.fallback,
                !portal.following.borrow().is_empty(),
                &portal.cached,
            ),
            Source::Portal(_) => {
                let font = self.string(INTERFACE, "font-name").unwrap_or_default();
                let scale = self
                    .value(INTERFACE, "text-scaling-factor")
                    .and_then(|value| f64::try_from(value).ok())
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .unwrap_or(1.0);
                (font, scale)
            }
        }
    }

    /// The monospace font as its description, empty when none is set.
    pub fn monospace_font(&self) -> String {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => cached_monospace(config, !following.borrow().is_empty(), cached),
            Source::Portal(portal) if !portal.ready.get() => cached_monospace(
                &portal.fallback,
                !portal.following.borrow().is_empty(),
                &portal.cached,
            ),
            Source::Portal(_) => self
                .string(INTERFACE, "monospace-font-name")
                .unwrap_or_default(),
        }
    }

    pub fn rendering(&self) -> Rendering {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => cached_rendering(config, !following.borrow().is_empty(), cached),
            Source::Portal(portal) if !portal.ready.get() => cached_rendering(
                &portal.fallback,
                !portal.following.borrow().is_empty(),
                &portal.cached,
            ),
            Source::Portal(portal) => Rendering {
                hinting: self.string(INTERFACE, "font-hinting").unwrap_or_default(),
                icon_theme: self.string(INTERFACE, "icon-theme").unwrap_or_default(),
                animations: self
                    .value(INTERFACE, "enable-animations")
                    .and_then(|value| bool::try_from(value).ok())
                    .unwrap_or(true),
                speed: portal
                    .value(MERIDIAN_MOTION, "speed")
                    .and_then(|value| f64::try_from(value).ok())
                    .filter(|speed| speed.is_finite() && *speed > 0.0)
                    .unwrap_or(1.0),
                reduced_motion: portal
                    .value(APPEARANCE, "reduced-motion")
                    .and_then(|value| u32::try_from(value).ok())
                    == Some(1),
                motion_style: portal.motion_style(),
            },
        }
    }

    /// Whether the session's clocks format hours on a 24-hour cycle (`true`) or
    /// a 12-hour AM/PM cycle (`false`).
    pub fn clock_24h(&self) -> bool {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => cached_clock_24h(config, !following.borrow().is_empty(), cached),
            Source::Portal(portal) if !portal.ready.get() => cached_clock_24h(
                &portal.fallback,
                !portal.following.borrow().is_empty(),
                &portal.cached,
            ),
            Source::Portal(portal) => portal.clock_24h(),
        }
    }

    fn value(&self, schema: &str, key: &str) -> Option<OwnedVariant> {
        match &self.0 {
            Source::Settings { .. } => None,
            Source::Portal(portal) => portal.value(schema, key),
        }
    }

    fn string(&self, schema: &str, key: &str) -> Option<String> {
        String::try_from(self.value(schema, key)?).ok()
    }

    /// Calls `changed` whenever a key the choices, the text or the
    /// rendering are read from changes.
    pub fn connect_changed(&self, changed: impl Fn() + Clone + 'static) {
        match &self.0 {
            Source::Settings {
                config,
                following,
                cached,
            } => {
                cached.borrow_mut().clear();
                let invalidate = Rc::clone(cached);
                following.borrow_mut().extend(meridian_loop::follow(
                    config,
                    FOLLOWED_GROUPS,
                    move |_| {
                        invalidate.borrow_mut().clear();
                        changed();
                    },
                ));
            }
            Source::Portal(portal) => {
                portal.told.borrow_mut().push(Box::new(changed));
                portal.follow_local();
            }
        }
    }
}

struct Portal {
    ready: Cell<bool>,
    failed: Cell<bool>,
    fallback: Store,
    following: RefCell<Vec<meridian_loop::Source>>,
    cached: RefCell<Cached>,
    values: RefCell<HashMap<(String, String), OwnedVariant>>,
    told: RefCell<Vec<Box<dyn Fn()>>>,
    changes: RefCell<Option<meridian_loop::Task>>,
}

const PORTAL_NAMESPACES: &[&str] = &[
    APPEARANCE,
    INTERFACE,
    MERIDIAN_APPEARANCE,
    MERIDIAN_GLASS,
    MERIDIAN_MOTION,
    MERIDIAN_PANEL,
    MERIDIAN_SURFACES,
];

impl Portal {
    fn pending() -> Self {
        Self {
            ready: Cell::new(false),
            failed: Cell::new(false),
            fallback: desktop_settings(),
            following: RefCell::default(),
            cached: RefCell::default(),
            values: RefCell::default(),
            told: RefCell::default(),
            changes: RefCell::default(),
        }
    }

    #[cfg(test)]
    fn of(read: meridian_loop::bus::PortalSettings) -> Self {
        Self {
            ready: Cell::new(true),
            failed: Cell::new(false),
            fallback: desktop_settings(),
            following: RefCell::default(),
            cached: RefCell::default(),
            values: RefCell::new(flatten_namespaces(read)),
            told: RefCell::default(),
            changes: RefCell::default(),
        }
    }

    fn notify(&self) {
        // Taken out while told, so that one told may follow it too.
        let told = self.told.take();
        for changed in &told {
            changed();
        }
        let added = self.told.replace(told);
        self.told.borrow_mut().extend(added);
    }

    fn mark_failed(self: &Rc<Self>) {
        self.failed.set(true);
        self.cached.borrow_mut().clear();
        self.follow_local();
    }

    fn has_meridian_appearance(&self) -> bool {
        self.values
            .borrow()
            .keys()
            .any(|(namespace, _)| namespace == MERIDIAN_APPEARANCE)
    }

    fn follow_local(self: &Rc<Self>) {
        if !self.following.borrow().is_empty() || self.told.borrow().is_empty() {
            return;
        }
        let groups = if self.failed.get() {
            FOLLOWED_GROUPS
        } else if self.ready.get() && !self.has_meridian_appearance() {
            STANDALONE_FOLLOWED_GROUPS
        } else {
            return;
        };
        self.cached.borrow_mut().clear();
        let weak = Rc::downgrade(self);
        self.following.borrow_mut().extend(meridian_loop::follow(
            &self.fallback,
            groups,
            move |_| {
                if let Some(portal) = weak.upgrade() {
                    portal.cached.borrow_mut().clear();
                    portal.notify();
                }
            },
        ));
    }

    fn value(&self, namespace: &str, key: &str) -> Option<OwnedVariant> {
        self.values
            .borrow()
            .get(&(namespace.to_owned(), key.to_owned()))?
            .try_clone()
            .ok()
    }

    fn clock_24h(&self) -> bool {
        let raw = self
            .value(MERIDIAN_PANEL, "clock-format")
            .or_else(|| self.value(INTERFACE, "clock-format"))
            .and_then(|value| String::try_from(value).ok());
        raw.as_deref() != Some("12h")
    }

    fn choices(&self) -> Choices {
        if !self.ready.get() {
            return cached_choices(
                &self.fallback,
                !self.following.borrow().is_empty(),
                &self.cached,
            );
        }
        self.choices_with(&self.fallback)
    }

    fn choices_with(&self, fallback: &Store) -> Choices {
        let defaults = Choices::default();
        let scheme = match self
            .value(APPEARANCE, "color-scheme")
            .and_then(|value| u32::try_from(value).ok())
        {
            Some(1) => Scheme::Dark,
            _ => Scheme::Light,
        };
        let accent = self
            .value(APPEARANCE, "accent-color")
            .and_then(|value| <(f64, f64, f64)>::try_from(value).ok())
            .filter(|(red, green, blue)| {
                [red, green, blue]
                    .iter()
                    .all(|channel| (0.0..=1.0).contains(*channel))
            })
            .map_or(defaults.accent, |(red, green, blue)| {
                let byte = |channel: f64| (channel * 255.0).round() as u32;
                byte(red) << 16 | byte(green) << 8 | byte(blue)
            });
        let (corner_scale, simple_corners) = self.corners(fallback);
        let (density, inline_submenus) = self.layout();
        let colored_window_buttons = self.colored_window_buttons();
        let motion_style = self.motion_style();
        let (surface_tint, shadows) = self.surfaces(fallback);
        let glass = self.glass(fallback);
        Choices {
            scheme,
            accent,
            glass: glass.enabled,
            glass_apps: glass.apps,
            glass_apps_active_only: glass.apps_active_only,
            glass_tint: glass_tint(glass.tint, glass.tint_strength),
            surface_tint,
            glass_clarity: glass.clarity as f32,
            glass_apps_clarity: glass.apps_clarity as f32,
            corner_scale,
            simple_corners,
            shadows,
            density,
            inline_submenus,
            colored_window_buttons,
            motion_style,
            ..defaults
        }
    }

    fn motion_style(&self) -> MotionStyle {
        self.value(MERIDIAN_MOTION, "style")
            .and_then(|value| String::try_from(value).ok())
            .and_then(|name| MotionStyle::named(&name))
            .unwrap_or_default()
    }

    fn colored_window_buttons(&self) -> bool {
        self.value(MERIDIAN_APPEARANCE, "colored-window-buttons")
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(Appearance::default().colored_window_buttons)
    }

    fn layout(&self) -> (Density, bool) {
        if !self.has_meridian_appearance() {
            return (Density::Default, false);
        }
        let defaults = Appearance::default();
        let density = self
            .value(MERIDIAN_APPEARANCE, "density")
            .and_then(|value| String::try_from(value).ok())
            .and_then(|told| {
                ConfigDensity::ALL
                    .into_iter()
                    .find(|density| density.name() == told)
            })
            .unwrap_or(defaults.density);
        let submenus = self
            .value(MERIDIAN_APPEARANCE, "submenus")
            .and_then(|value| String::try_from(value).ok())
            .and_then(|told| {
                Submenus::ALL
                    .into_iter()
                    .find(|submenus| submenus.name() == told)
            })
            .unwrap_or(defaults.submenus);
        (density_of(density), submenus == Submenus::Inline)
    }

    fn corners(&self, fallback: &Store) -> (f32, bool) {
        if !self.has_meridian_appearance() {
            let standalone = fallback.get::<StandaloneAppearance>();
            return (standalone.corners.scale(), standalone.simple_corners);
        }
        let defaults = Appearance::default();
        let corners = self
            .value(MERIDIAN_APPEARANCE, "corners")
            .and_then(|value| String::try_from(value).ok())
            .and_then(|told| {
                Corners::ALL
                    .into_iter()
                    .find(|corners| corners.name() == told)
            })
            .unwrap_or(defaults.corners);
        let simple = self
            .value(MERIDIAN_APPEARANCE, "simple-corners")
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(defaults.simple_corners);
        (corners.scale(), simple)
    }

    fn surfaces(&self, fallback: &Store) -> (f32, bool) {
        let tint = self
            .value(MERIDIAN_SURFACES, "tint")
            .and_then(|value| bool::try_from(value).ok());
        let strength = self
            .value(MERIDIAN_SURFACES, "tint-strength")
            .and_then(|value| f64::try_from(value).ok())
            .filter(|value| value.is_finite());
        let shadows = self
            .value(MERIDIAN_SURFACES, "shadows")
            .and_then(|value| bool::try_from(value).ok());
        if tint.is_none() && strength.is_none() && shadows.is_none() {
            let surfaces = fallback.get::<Surfaces>();
            return (
                surface_tint(surfaces.tint, surfaces.tint_strength),
                surfaces.shadows,
            );
        }
        let defaults = Surfaces::default();
        (
            surface_tint(
                tint.unwrap_or(defaults.tint),
                strength.unwrap_or(defaults.tint_strength),
            ),
            shadows.unwrap_or(defaults.shadows),
        )
    }

    fn glass(&self, fallback: &Store) -> Glass {
        let clamped = |key: &str| {
            self.value(MERIDIAN_GLASS, key)
                .and_then(|value| f64::try_from(value).ok())
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 1.0))
        };
        let enabled = self
            .value(MERIDIAN_GLASS, "enabled")
            .and_then(|value| bool::try_from(value).ok());
        let apps = self
            .value(MERIDIAN_GLASS, "apps")
            .and_then(|value| bool::try_from(value).ok());
        let apps_active_only = self
            .value(MERIDIAN_GLASS, "apps-active-only")
            .and_then(|value| bool::try_from(value).ok());
        let apps_clarity = clamped("apps-clarity");
        let clarity = clamped("clarity");
        let tint = self
            .value(MERIDIAN_GLASS, "tint")
            .and_then(|value| bool::try_from(value).ok());
        let tint_strength = self
            .value(MERIDIAN_GLASS, "tint-strength")
            .and_then(|value| f64::try_from(value).ok())
            .filter(|value| value.is_finite());
        if enabled.is_none()
            && apps.is_none()
            && apps_active_only.is_none()
            && apps_clarity.is_none()
            && clarity.is_none()
            && tint.is_none()
            && tint_strength.is_none()
        {
            return fallback.get::<Glass>();
        }
        let defaults = Glass::default();
        Glass {
            enabled: enabled.unwrap_or(defaults.enabled),
            apps: apps.unwrap_or(defaults.apps),
            apps_active_only: apps_active_only.unwrap_or(defaults.apps_active_only),
            apps_clarity: apps_clarity.unwrap_or(defaults.apps_clarity),
            clarity: clarity.unwrap_or(defaults.clarity),
            tint: tint.unwrap_or(defaults.tint),
            tint_strength: tint_strength.unwrap_or(defaults.tint_strength),
        }
    }
}

/// The desktop's settings as an app reads them under another desktop. A
/// sandbox's configuration folder is its own, so there the person's
/// folder is read where it is in the home, which it sees once shared.
fn desktop_settings() -> Store {
    if std::path::Path::new("/.flatpak-info").exists() {
        let home = meridian_dirs::home();
        Store::desktop_in(&home.join(".config"), &home.join(".local/state"))
    } else {
        Store::desktop()
    }
}

fn flatten_namespaces(
    read: meridian_loop::bus::PortalSettings,
) -> HashMap<(String, String), OwnedVariant> {
    read.into_iter()
        .flat_map(|(namespace, values)| {
            values
                .into_iter()
                .map(move |(key, value)| ((namespace.clone(), key), value))
        })
        .collect()
}

async fn start_session_portal(weak: Weak<Portal>) {
    let loaded = meridian_loop::bus::session_portal_settings(PORTAL_NAMESPACES).await;
    finish_portal_start(weak, loaded).await;
}

async fn start_portal(weak: Weak<Portal>, followed: Connection, read_on: Connection) {
    let loaded =
        meridian_loop::bus::read_portal_settings(&followed, &read_on, PORTAL_NAMESPACES).await;
    drop(read_on);
    drop(followed);
    finish_portal_start(weak, loaded).await;
}

async fn finish_portal_start(
    weak: Weak<Portal>,
    loaded: zbus::Result<(
        meridian_loop::bus::PortalSettings,
        impl Stream<Item = Message> + Unpin,
    )>,
) {
    let (read, changes) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            tracing::debug!("settings portal unavailable, falling back to local config: {error}");
            if let Some(portal) = weak.upgrade() {
                portal.mark_failed();
            }
            return;
        }
    };
    let Some(portal) = weak.upgrade() else {
        return;
    };
    portal.values.replace(flatten_namespaces(read));
    portal.ready.set(true);
    portal.following.borrow_mut().clear();
    portal.cached.borrow_mut().clear();
    portal.follow_local();
    portal.notify();
    drop(portal);
    follow(weak, changes).await;
}

async fn follow(portal: Weak<Portal>, mut changes: impl Stream<Item = Message> + Unpin) {
    while let Some(change) = changes.next().await {
        let Some(portal) = portal.upgrade() else {
            return;
        };
        let Ok((namespace, key, value)) = change
            .body()
            .deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if !PORTAL_NAMESPACES.contains(&namespace.as_str()) {
            continue;
        }
        let looks = LOOK_KEYS.contains(&key.as_str());
        let meridian_appearance = namespace == MERIDIAN_APPEARANCE;
        portal.values.borrow_mut().insert((namespace, key), value);
        if meridian_appearance {
            portal.following.borrow_mut().clear();
        }
        if looks {
            portal.notify();
        }
    }
}

#[cfg(test)]
mod tests;
