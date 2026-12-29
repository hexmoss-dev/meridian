//! Window button layout parsing and live tracking from config or portal.

use futures_util::StreamExt;
use meridian_config::Group as _;
use meridian_loop::bus::Cut;
use zbus::OwnedVariant;

const WM_PREFERENCES: &str = "org.gnome.desktop.wm.preferences";
const BUTTON_LAYOUT: &str = "button-layout";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";

/// One of the window's own buttons.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// Which of the window's buttons go at the start of a window and which at
/// the end, as `button-layout` says: `appmenu:minimize,close`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonLayout {
    pub start: Vec<WindowButton>,
    pub end: Vec<WindowButton>,
}

impl Default for ButtonLayout {
    fn default() -> Self {
        Self::parse("appmenu:minimize,maximize,close")
    }
}

impl ButtonLayout {
    /// The buttons `layout` names, before and after its colon; names of
    /// what is not a button are passed over.
    #[must_use]
    pub fn parse(layout: &str) -> Self {
        let buttons = |side: &str| {
            side.split(',')
                .filter_map(|name| match name.trim() {
                    "minimize" => Some(WindowButton::Minimize),
                    "maximize" => Some(WindowButton::Maximize),
                    "close" => Some(WindowButton::Close),
                    _ => None,
                })
                .collect()
        };
        let (start, end) = layout.split_once(':').unwrap_or(("", layout));
        Self {
            start: buttons(start),
            end: buttons(end),
        }
    }

    /// Reads the initial layout and starts following changes.
    ///
    /// In an unsandboxed Meridian session (`!display.draws_itself()`), reads
    /// `Store::desktop()` synchronously and watches the `windows` config group
    /// so the first frame already renders the exact button layout with no
    /// D-Bus startup lag. Sandboxed apps and standalone sessions under other
    /// compositors fall back to [`Self::follow`] over the Settings portal.
    pub(crate) fn initial_and_follow(
        display: Option<&crate::Display>,
        told: impl Fn(Self) + 'static,
    ) -> (Self, Following) {
        if display.is_some_and(|d| !d.draws_itself()) && !crate::portal::sandboxed() {
            let store = meridian_config::Store::desktop();
            return Self::initial_and_follow_in(&store, told);
        }
        (Self::default(), Self::follow(told))
    }

    pub(crate) fn initial_and_follow_in(
        store: &meridian_config::Store,
        told: impl Fn(Self) + 'static,
    ) -> (Self, Following) {
        let initial = Self::from_store(store);
        let watched_store = store.clone();
        let source = meridian_loop::follow(
            store,
            &[meridian_config::groups::Windows::NAME],
            move |_| {
                told(Self::from_store(&watched_store));
            },
        );
        (initial, Following(FollowSource::Config(source)))
    }

    fn from_store(store: &meridian_config::Store) -> Self {
        Self::parse(
            &store
                .get::<meridian_config::groups::Windows>()
                .button_layout,
        )
    }

    /// The layout the session's settings set.
    #[must_use]
    pub fn of_session() -> Self {
        Self::from_store(&meridian_config::Store::desktop())
    }

    /// Tells `told` the layout as the settings portal has it, and again
    /// each time it changes. Without a portal, loads [`Self::of_session`] off
    /// the UI thread and tells `told`. Followed until the handle is dropped.
    pub fn follow(told: impl Fn(Self) + 'static) -> Following {
        Following(FollowSource::Portal(meridian_loop::Task::start(
            async move {
                let fallback = || async {
                    meridian_loop::off_thread(Self::of_session)
                        .await
                        .unwrap_or_default()
                };
                let Ok(bus) = meridian_loop::bus::session().await else {
                    told(fallback().await);
                    return;
                };
                let Ok(changes) = meridian_loop::bus::signals(
                    &bus,
                    (Some(PORTAL), PORTAL_PATH, PORTAL_SETTINGS),
                    Some("SettingChanged"),
                )
                .await
                else {
                    told(fallback().await);
                    return;
                };
                let mut changes = std::pin::pin!(changes);
                let cut = Cut::default();
                let read_one = bus.call_method(
                    Some(PORTAL),
                    PORTAL_PATH,
                    Some(PORTAL_SETTINGS),
                    "ReadOne",
                    &(WM_PREFERENCES, BUTTON_LAYOUT),
                );
                let read = cut
                    .at(read_one, &mut changes)
                    .await
                    .and_then(|read| read.body().deserialize::<OwnedVariant>());
                if let Ok(layout) = read
                    && let Ok(layout) = String::try_from(layout)
                {
                    told(Self::parse(&layout));
                } else {
                    told(fallback().await);
                }
                while let Some(change) = changes.next().await {
                    if cut.passes(&change)
                        && let Ok((namespace, key, value)) =
                            change
                                .body()
                                .deserialize::<(String, String, OwnedVariant)>()
                        && namespace == WM_PREFERENCES
                        && key == BUTTON_LAYOUT
                        && let Ok(layout) = String::try_from(value)
                    {
                        told(Self::parse(&layout));
                    }
                }
            },
        )))
    }
}

#[expect(dead_code, reason = "held for its drop")]
enum FollowSource {
    Portal(meridian_loop::Task),
    Config(Option<meridian_loop::Source>),
}

/// The window buttons' layout followed, while held.
#[must_use]
pub struct Following(#[expect(dead_code, reason = "held for its drop")] FollowSource);

impl std::fmt::Debug for Following {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Following").finish_non_exhaustive()
    }
}
