//! Client-side system tray (`org.kde.StatusNotifierItem` +
//! `com.canonical.dbusmenu`) for Meridian toolkit apps.
//!
//! Exports a status icon at `/StatusNotifierItem` and a declarative menu at
//! `/MenuBar`, registers with `org.kde.StatusNotifierWatcher`, automatically
//! re-registers if the watcher restarts, and surfaces clicks, scrolls, and
//! menu item activations through [`Tray::events`].
//!
//! ```
//! use meridian_toolkit::tray::{TrayMenuItem, TraySpec, TrayStatus};
//!
//! let spec = TraySpec::new("org.example.Sync", "Sync")
//!     .status(TrayStatus::Active)
//!     .icon_name("emblem-synchronizing-symbolic")
//!     .menu([
//!         TrayMenuItem::item("open", "Open"),
//!         TrayMenuItem::separator(),
//!         TrayMenuItem::item("quit", "Quit"),
//!     ]);
//! assert_eq!(spec.menu.len(), 3);
//! ```

mod dbus;
mod menu;

#[cfg(test)]
use std::collections::HashMap;
use std::{
    any::Any,
    cell::RefCell,
    hash::{Hash, Hasher},
    rc::Rc,
};

#[cfg(test)]
use meridian_loop::bus;
use meridian_loop::bus::Outbox;
#[cfg(test)]
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use self::dbus::{ITEM_IFACE, ITEM_PATH, MENU_IFACE, MENU_PATH, serve};
#[cfg(test)]
use self::dbus::{dispatch_call, item_property};
use self::menu::{CompiledMenu, IdPool};
pub use self::menu::{TrayMenuItem, TrayToggle};
use crate::{sender::Sender, subscription::Subscription};

/// Maximum queued tray events kept before a subscriber attaches.
const MAX_QUEUED_EVENTS: usize = 64;

/// Visibility and attention state of a tray icon.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayStatus {
    /// Icon is hidden behind the overflow chevron until the user reveals it.
    Passive,
    /// Icon is visible in the bar.
    #[default]
    Active,
    /// Icon requests user attention (for example unread messages).
    NeedsAttention,
}

impl TrayStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "Passive",
            Self::Active => "Active",
            Self::NeedsAttention => "NeedsAttention",
        }
    }
}

/// Functional category reported on `org.kde.StatusNotifierItem.Category`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayCategory {
    #[default]
    ApplicationStatus,
    Communications,
    SystemServices,
    Hardware,
}

impl TrayCategory {
    fn as_str(self) -> &'static str {
        match self {
            Self::ApplicationStatus => "ApplicationStatus",
            Self::Communications => "Communications",
            Self::SystemServices => "SystemServices",
            Self::Hardware => "Hardware",
        }
    }
}

type WirePixmap = (i32, i32, Vec<u8>);
type WireToolTip = (String, Vec<WirePixmap>, String, String);

/// Icon image in `StatusNotifierItem` ARGB32 network byte order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayPixmap {
    pub width: i32,
    pub height: i32,
    /// Four bytes per pixel in big-endian ARGB (`[A, R, G, B]`).
    pub argb32: Vec<u8>,
}

impl TrayPixmap {
    /// Builds a [`TrayPixmap`] from straight RGBA8 pixels (`[R, G, B, A]`).
    #[must_use]
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        let w = i32::try_from(width).ok()?;
        let h = i32::try_from(height).ok()?;
        let expected = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        if expected == 0 || rgba.len() < expected {
            return None;
        }
        let mut argb32 = Vec::with_capacity(expected);
        for pixel in rgba[..expected].as_chunks::<4>().0 {
            argb32.extend_from_slice(&[pixel[3], pixel[0], pixel[1], pixel[2]]);
        }
        Some(Self {
            width: w,
            height: h,
            argb32,
        })
    }

    fn as_wire(&self) -> WirePixmap {
        (self.width, self.height, self.argb32.clone())
    }
}

/// Tooltip shown when hovering the tray icon.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct TrayToolTip {
    pub icon_name: String,
    pub icon_pixmap: Vec<TrayPixmap>,
    pub title: String,
    pub description: String,
}

impl TrayToolTip {
    /// Creates a tooltip headed by `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Sets secondary body text shown under the tooltip title.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the themed icon name shown in the tooltip.
    pub fn icon_name(mut self, name: impl Into<String>) -> Self {
        self.icon_name = name.into();
        self
    }

    /// Sets explicit ARGB32 pixmap icons shown in the tooltip.
    pub fn icon_pixmap(mut self, pixmaps: Vec<TrayPixmap>) -> Self {
        self.icon_pixmap = pixmaps;
        self
    }

    fn as_wire(&self) -> WireToolTip {
        (
            self.icon_name.clone(),
            self.icon_pixmap.iter().map(TrayPixmap::as_wire).collect(),
            self.title.clone(),
            self.description.clone(),
        )
    }
}

/// Complete state of a system tray icon and its menu.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct TraySpec {
    pub id: String,
    pub title: String,
    pub category: TrayCategory,
    pub status: TrayStatus,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub icon_pixmap: Vec<TrayPixmap>,
    pub attention_icon_name: String,
    pub attention_icon_pixmap: Vec<TrayPixmap>,
    pub tooltip: TrayToolTip,
    pub item_is_menu: bool,
    pub menu: Vec<TrayMenuItem>,
}

impl TraySpec {
    /// Creates a tray specification with stable `id` and display `title`.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        let title = title.into();
        Self {
            id: id.into(),
            tooltip: TrayToolTip::new(title.clone()),
            title,
            category: TrayCategory::ApplicationStatus,
            status: TrayStatus::Active,
            icon_name: String::new(),
            icon_theme_path: String::new(),
            icon_pixmap: Vec::new(),
            attention_icon_name: String::new(),
            attention_icon_pixmap: Vec::new(),
            item_is_menu: false,
            menu: Vec::new(),
        }
    }

    /// Sets the `StatusNotifierItem` functional category.
    pub fn category(mut self, category: TrayCategory) -> Self {
        self.category = category;
        self
    }

    /// Sets whether the tray icon is passive, active, or requesting attention.
    pub fn status(mut self, status: TrayStatus) -> Self {
        self.status = status;
        self
    }

    /// Sets the themed icon name shown in the tray.
    pub fn icon_name(mut self, name: impl Into<String>) -> Self {
        self.icon_name = name.into();
        self
    }

    /// Sets an extra icon theme directory searched for custom tray icon names.
    pub fn icon_theme_path(mut self, path: impl Into<String>) -> Self {
        self.icon_theme_path = path.into();
        self
    }

    /// Sets explicit ARGB32 icon pixmaps used when no themed icon name is set.
    pub fn icon_pixmap(mut self, pixmaps: Vec<TrayPixmap>) -> Self {
        self.icon_pixmap = pixmaps;
        self
    }

    /// Sets the themed icon name shown while status is [`TrayStatus::NeedsAttention`].
    pub fn attention_icon_name(mut self, name: impl Into<String>) -> Self {
        self.attention_icon_name = name.into();
        self
    }

    /// Sets explicit ARGB32 pixmaps shown while status is [`TrayStatus::NeedsAttention`].
    pub fn attention_icon_pixmap(mut self, pixmaps: Vec<TrayPixmap>) -> Self {
        self.attention_icon_pixmap = pixmaps;
        self
    }

    /// Sets the hover tooltip displayed by the tray host.
    pub fn tooltip(mut self, tooltip: TrayToolTip) -> Self {
        self.tooltip = tooltip;
        self
    }

    /// Tells the tray host that primary clicks open the menu directly.
    pub fn item_is_menu(mut self, is_menu: bool) -> Self {
        self.item_is_menu = is_menu;
        self
    }

    /// Sets the declarative `dbusmenu` items exposed by this tray icon.
    pub fn menu(mut self, items: impl IntoIterator<Item = TrayMenuItem>) -> Self {
        self.menu = items.into_iter().collect();
        self
    }
}

/// Interaction delivered from the desktop tray host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    /// Primary click on the tray icon.
    Activate {
        /// Optional `xdg_activation_v1` token for raising the app window via
        /// [`Sender::activate`].
        activation_token: Option<String>,
    },
    /// Secondary (middle) click on the tray icon.
    SecondaryActivate { activation_token: Option<String> },
    /// Mouse wheel or touchpad scroll over the tray icon.
    Scroll { delta: i32, orientation: String },
    /// A menu item identified by its [`TrayMenuItem::item`] string `id` was clicked.
    MenuItem {
        id: String,
        activation_token: Option<String>,
    },
}

struct State {
    spec: TraySpec,
    ids: IdPool,
    menu: CompiledMenu,
    outbox: Option<Outbox>,
    activation_token: Option<String>,
    events_tx: async_channel::Sender<TrayEvent>,
    events_rx: async_channel::Receiver<TrayEvent>,
}

impl State {
    fn take_token(&mut self) -> Option<String> {
        self.activation_token.take()
    }

    fn emit_event(&self, event: TrayEvent) {
        let _ = self.events_tx.try_send(event);
    }
}

struct Inner {
    state: RefCell<State>,
    task: RefCell<Option<meridian_loop::Task>>,
}

/// Client-side system tray icon and menu registered with
/// `org.kde.StatusNotifierWatcher`. Dropping the last clone unregisters the
/// icon from the desktop bar.
#[derive(Clone)]
pub struct Tray(Rc<Inner>);

impl PartialEq for Tray {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Tray {}

impl Hash for Tray {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl std::fmt::Debug for Tray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tray").finish_non_exhaustive()
    }
}

impl Tray {
    /// Creates a system tray icon with `spec` and registers it on the session
    /// D-Bus when a session bus is available.
    pub fn new(spec: TraySpec) -> Self {
        let (events_tx, events_rx) = async_channel::bounded(MAX_QUEUED_EVENTS);
        let mut ids = IdPool::new();
        let menu = CompiledMenu::compile(1, &spec.menu, &mut ids);
        let inner = Rc::new(Inner {
            state: RefCell::new(State {
                spec,
                ids,
                menu,
                outbox: None,
                activation_token: None,
                events_tx,
                events_rx,
            }),
            task: RefCell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        let task = meridian_loop::Task::start(async move {
            if let Err(error) = serve(weak).await {
                tracing::debug!("tray icon not served on session bus: {error}");
            }
        });
        *inner.task.borrow_mut() = Some(task);
        Self(inner)
    }

    /// Updates the tray icon's properties and menu, emitting the corresponding
    /// `StatusNotifierItem` and `dbusmenu` D-Bus signals for changed fields.
    pub fn update(&self, spec: TraySpec) {
        let mut state = self.0.state.borrow_mut();
        let prev = std::mem::replace(&mut state.spec, spec);
        let next = &state.spec;
        let title_changed = prev.title != next.title;
        let icon_changed = prev.icon_name != next.icon_name
            || prev.icon_theme_path != next.icon_theme_path
            || prev.icon_pixmap != next.icon_pixmap;
        let attention_changed = prev.attention_icon_name != next.attention_icon_name
            || prev.attention_icon_pixmap != next.attention_icon_pixmap;
        let tooltip_changed = prev.tooltip != next.tooltip;
        let status_changed = prev.status != next.status
            || prev.menu.is_empty() != next.menu.is_empty()
            || prev.item_is_menu != next.item_is_menu;
        let menu_changed = prev.menu != next.menu;
        let new_status = next.status.as_str().to_owned();
        if menu_changed {
            let next_rev = state.menu.revision.wrapping_add(1).max(1);
            let menu_items = state.spec.menu.clone();
            state.menu = CompiledMenu::compile(next_rev, &menu_items, &mut state.ids);
        }
        let rev = state.menu.revision;
        let outbox = state.outbox.clone();
        drop(state);

        let Some(outbox) = outbox else {
            return;
        };
        if title_changed {
            outbox.signal(ITEM_PATH, ITEM_IFACE, "NewTitle", &());
        }
        if icon_changed {
            outbox.signal(ITEM_PATH, ITEM_IFACE, "NewIcon", &());
        }
        if attention_changed {
            outbox.signal(ITEM_PATH, ITEM_IFACE, "NewAttentionIcon", &());
        }
        if tooltip_changed {
            outbox.signal(ITEM_PATH, ITEM_IFACE, "NewToolTip", &());
        }
        if status_changed {
            outbox.signal(ITEM_PATH, ITEM_IFACE, "NewStatus", &(new_status,));
        }
        if menu_changed {
            outbox.signal(MENU_PATH, MENU_IFACE, "LayoutUpdated", &(rev, 0_i32));
        }
    }

    /// Returns a clone of the current [`TraySpec`].
    pub fn spec(&self) -> TraySpec {
        self.0.state.borrow().spec.clone()
    }

    /// Subscribes to clicks, scrolls, and menu item activations on this tray icon.
    pub fn events(&self) -> Subscription<TrayEvent> {
        Subscription::new(self.clone(), watch_events)
    }
}

fn watch_events(tray: Tray, sender: Sender<TrayEvent>) -> Box<dyn Any> {
    let rx = tray.0.state.borrow().events_rx.clone();
    Box::new(meridian_loop::Task::start(async move {
        let _keep = tray;
        while let Ok(event) = rx.recv().await {
            sender.send(event);
        }
    }))
}

#[cfg(test)]
mod tests;
