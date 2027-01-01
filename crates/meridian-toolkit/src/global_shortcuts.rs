//! Global keyboard shortcuts through `org.freedesktop.portal.GlobalShortcuts`
//! (version 2).
//!
//! Creates a portal session, binds shortcut specifications, lists active
//! shortcuts, opens the portal's shortcut configuration UI, and delivers
//! `Activated`, `Deactivated`, `ShortcutsChanged`, and session `Closed` events
//! through [`GlobalShortcuts::events`].
//!
//! ```
//! use meridian_toolkit::global_shortcuts::ShortcutSpec;
//!
//! let play_pause = ShortcutSpec::new("play-pause", "Play or pause playback")
//!     .preferred_trigger("CTRL+SHIFT+p");
//! assert_eq!(play_pause.id, "play-pause");
//! assert_eq!(play_pause.preferred_trigger.as_deref(), Some("CTRL+SHIFT+p"));
//! ```

use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    hash::{Hash, Hasher},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

use futures_util::{
    Stream, StreamExt,
    future::{Either, select},
};
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, message::Message};

use crate::{
    error::ArcError,
    portal::{self, Answer, Options, PortalError, Results},
    sender::Sender,
    subscription::Subscription,
};

const GLOBAL_SHORTCUTS_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";

/// Caps shortcut definitions sent to or parsed from the desktop portal so
/// malformed D-Bus payloads cannot allocate unbounded memory.
const MAX_SHORTCUTS: usize = 256;
/// Caps shortcut identifiers to match `meridian-portal`'s per-shortcut id limit.
const MAX_SHORTCUT_ID_BYTES: usize = 256;
/// Caps user-facing shortcut descriptions to match `meridian-portal`'s limit.
const MAX_DESCRIPTION_BYTES: usize = 512;
/// Caps preferred or formatted shortcut trigger strings.
const MAX_TRIGGER_BYTES: usize = 256;
/// Caps `xdg_activation_v1` tokens forwarded from portal signals or into
/// `ConfigureShortcuts`.
const MAX_ACTIVATION_TOKEN_BYTES: usize = 256;
/// Caps queued shortcut events buffered before a [`Subscription`] consumes them.
const MAX_QUEUED_EVENTS: usize = 64;

type WireShortcut = (String, HashMap<&'static str, Variant<'static>>);
type WireBoundShortcut = (String, HashMap<String, OwnedVariant>);

/// Why a global shortcuts portal operation failed.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum GlobalShortcutsError {
    #[error("session bus unavailable: {0}")]
    Bus(#[source] ArcError),
    #[error("global shortcuts portal call failed: {0}")]
    Call(#[source] ArcError),
    #[error("global shortcuts request was canceled by user")]
    Canceled,
    #[error("global shortcuts session is closed")]
    SessionClosed,
    #[error("global shortcuts portal went away")]
    Lost,
    #[error("global shortcuts portal does not support ConfigureShortcuts (requires version 2)")]
    Unsupported,
    #[error("{0}")]
    Failed(String),
}

/// Definition of a global shortcut requested from the desktop portal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct ShortcutSpec {
    pub id: String,
    pub description: String,
    pub preferred_trigger: Option<String>,
}

impl ShortcutSpec {
    /// Creates a shortcut specification identified by `id` with user-facing
    /// `description`.
    pub fn new(id: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            description: description.into(),
            preferred_trigger: None,
        }
    }

    /// Suggests a default trigger using the XDG shortcuts syntax (for example
    /// `"CTRL+SHIFT+p"` or `"<Control><Shift>p"`).
    pub fn preferred_trigger(mut self, trigger: impl Into<String>) -> Self {
        let trigger = trigger.into();
        self.preferred_trigger = (!trigger.is_empty()).then_some(trigger);
        self
    }
}

/// A global shortcut bound or reported by the desktop portal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct BoundShortcut {
    pub id: String,
    pub description: String,
    pub trigger_description: String,
}

impl BoundShortcut {
    /// Creates a bound shortcut entry.
    pub fn new(
        id: impl Into<String>,
        description: impl Into<String>,
        trigger_description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            description: description.into(),
            trigger_description: trigger_description.into(),
        }
    }
}

/// Event delivered by `org.freedesktop.portal.GlobalShortcuts` for an active
/// session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShortcutEvent {
    /// A bound shortcut was pressed.
    Activated {
        shortcut_id: String,
        /// Timestamp in milliseconds with an unspecified epoch.
        timestamp: u64,
        /// Optional `xdg_activation_v1` token for raising a window via
        /// [`Sender::activate`].
        activation_token: Option<String>,
    },
    /// A bound shortcut was released.
    Deactivated {
        shortcut_id: String,
        /// Timestamp in milliseconds with an unspecified epoch.
        timestamp: u64,
        /// Optional `xdg_activation_v1` token for raising a window via
        /// [`Sender::activate`].
        activation_token: Option<String>,
    },
    /// The portal updated the bound shortcuts or their triggers for this session.
    ShortcutsChanged(Vec<BoundShortcut>),
    /// The portal closed this global shortcuts session or left the bus.
    Closed,
}

struct Inner {
    bus: Connection,
    session_handle: OwnedObjectPath,
    closed: Cell<bool>,
    events_tx: async_channel::Sender<ShortcutEvent>,
    events_rx: async_channel::Receiver<ShortcutEvent>,
    listener: RefCell<Option<meridian_loop::Task>>,
}

impl Inner {
    fn mark_closed_by_portal(&self) {
        if !self.closed.replace(true) {
            if self.events_tx.try_send(ShortcutEvent::Closed).is_err() {
                tracing::debug!("dropped global shortcuts Closed event because queue is full");
            }
            self.events_tx.close();
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.listener.borrow_mut().take();
        self.events_tx.close();
        if !self.closed.replace(true) {
            let bus = self.bus.clone();
            let path = self.session_handle.clone();
            meridian_loop::bus::spawn(async move {
                if let Err(error) = close_session_on(&bus, &path).await {
                    tracing::debug!(
                        path = path.as_str(),
                        "closing global shortcuts session on drop failed: {error}"
                    );
                }
            })
            .detach();
        }
    }
}

/// Active `org.freedesktop.portal.GlobalShortcuts` session handle.
///
/// Cloning shares the same portal session. Dropping the last clone closes the
/// portal session automatically.
#[derive(Clone)]
pub struct GlobalShortcuts(Rc<Inner>);

impl fmt::Debug for GlobalShortcuts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlobalShortcuts")
            .field("session_handle", &self.0.session_handle.as_str())
            .field("closed", &self.0.closed.get())
            .finish()
    }
}

impl PartialEq for GlobalShortcuts {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GlobalShortcuts {}

impl Hash for GlobalShortcuts {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl GlobalShortcuts {
    /// Opens a global shortcuts session on the session D-Bus via
    /// `org.freedesktop.portal.GlobalShortcuts.CreateSession`.
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError`] when the session bus or desktop portal
    /// is unavailable, the request is canceled, or the portal returns an
    /// invalid session handle.
    pub async fn open() -> Result<Self, GlobalShortcutsError> {
        let bus = meridian_loop::bus::session()
            .await
            .map_err(|error| GlobalShortcutsError::Bus(ArcError::new(error)))?;
        Self::open_inner(bus).await
    }

    /// Opens a global shortcuts session on an explicit D-Bus `connection`
    /// (useful for tests against a private session bus).
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError`] when the portal is unavailable, the
    /// request is canceled, or the portal returns an invalid session handle.
    #[cfg(any(test, feature = "testing"))]
    pub async fn open_on(connection: Connection) -> Result<Self, GlobalShortcutsError> {
        Self::open_inner(connection).await
    }

    /// The D-Bus object path of the underlying `org.freedesktop.portal.Session`.
    #[must_use]
    pub fn session_handle(&self) -> &str {
        self.0.session_handle.as_str()
    }

    /// Whether the session has been closed locally or by the desktop portal.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.closed.get()
    }

    /// Binds `shortcuts` to this session via
    /// `org.freedesktop.portal.GlobalShortcuts.BindShortcuts`.
    ///
    /// Pass `Some(handle)` to forward an explicit window handle (such as an
    /// exported `wayland:...` handle or `""` for an unparented dialog), or
    /// `None` to export the active toolkit window automatically when available.
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError`] when the session is closed, a shortcut
    /// specification is invalid, the user cancels the portal dialog, or the
    /// portal call fails.
    pub async fn bind_shortcuts(
        &self,
        shortcuts: &[ShortcutSpec],
        parent_window: Option<&str>,
    ) -> Result<Vec<BoundShortcut>, GlobalShortcutsError> {
        self.ensure_open()?;
        let encoded = encode_shortcuts(shortcuts)?;
        let session_handle = self.0.session_handle.clone();
        let explicit_parent = parent_window.map(str::to_owned);
        let include_parent = explicit_parent.is_none();
        let (answer, results) = portal::request_on(
            &self.0.bus,
            GLOBAL_SHORTCUTS_IFACE,
            "BindShortcuts",
            Options::new(),
            include_parent,
            move |auto_parent, options| {
                let parent = explicit_parent.unwrap_or(auto_parent);
                (session_handle, encoded, parent, options)
            },
        )
        .await
        .map_err(map_portal_error)?;
        match answer {
            Answer::Done => parse_shortcuts_results(&results),
            Answer::Declined => Err(GlobalShortcutsError::Canceled),
        }
    }

    /// Lists bound shortcuts for this session via
    /// `org.freedesktop.portal.GlobalShortcuts.ListShortcuts`.
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError`] when the session is closed, the
    /// request is canceled, or the portal call fails.
    pub async fn list_shortcuts(&self) -> Result<Vec<BoundShortcut>, GlobalShortcutsError> {
        self.ensure_open()?;
        let session_handle = self.0.session_handle.clone();
        let (answer, results) = portal::request_on(
            &self.0.bus,
            GLOBAL_SHORTCUTS_IFACE,
            "ListShortcuts",
            Options::new(),
            false,
            move |_parent, options| (session_handle, options),
        )
        .await
        .map_err(map_portal_error)?;
        match answer {
            Answer::Done => parse_shortcuts_results(&results),
            Answer::Declined => Err(GlobalShortcutsError::Canceled),
        }
    }

    /// Opens the portal's shortcut configuration UI for this session via
    /// `org.freedesktop.portal.GlobalShortcuts.ConfigureShortcuts` (version 2).
    ///
    /// Pass `parent_window` when holding an exported `xdg-foreign` handle for
    /// the configuration window (or `None` for unparented), and an optional
    /// `activation_token` so the configuration window can take focus.
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError::SessionClosed`] when the session is
    /// closed, [`GlobalShortcutsError::Unsupported`] on version 1 portals that
    /// do not implement `ConfigureShortcuts`, or [`GlobalShortcutsError::Call`]
    /// on other D-Bus errors.
    pub async fn configure_shortcuts(
        &self,
        parent_window: Option<&str>,
        activation_token: Option<&str>,
    ) -> Result<(), GlobalShortcutsError> {
        self.ensure_open()?;
        let options = configure_options(activation_token)?;
        let parent = parent_window.unwrap_or("");
        self.0
            .bus
            .call_method(
                Some(portal::PORTAL),
                portal::PORTAL_PATH,
                Some(GLOBAL_SHORTCUTS_IFACE),
                "ConfigureShortcuts",
                &(&self.0.session_handle, parent, options),
            )
            .await
            .map(|_| ())
            .map_err(map_configure_error)
    }

    /// Closes the portal session via `org.freedesktop.portal.Session.Close`.
    /// Calling `close` on an already-closed session is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`GlobalShortcutsError::Call`] when the D-Bus `Close` call
    /// fails.
    pub async fn close(&self) -> Result<(), GlobalShortcutsError> {
        if self.0.closed.replace(true) {
            return Ok(());
        }
        self.0.listener.borrow_mut().take();
        self.0.events_tx.close();
        close_session_on(&self.0.bus, &self.0.session_handle)
            .await
            .map_err(|error| GlobalShortcutsError::Call(ArcError::new(error)))
    }

    /// Subscribes to `Activated`, `Deactivated`, `ShortcutsChanged`, and
    /// `Closed` events for this session.
    pub fn events(&self) -> Subscription<ShortcutEvent> {
        Subscription::new(self.clone(), watch_events)
    }

    fn ensure_open(&self) -> Result<(), GlobalShortcutsError> {
        if self.0.closed.get() {
            return Err(GlobalShortcutsError::SessionClosed);
        }
        Ok(())
    }

    async fn open_inner(bus: Connection) -> Result<Self, GlobalShortcutsError> {
        let owner = portal::portal_owner(&bus, GLOBAL_SHORTCUTS_IFACE, "CreateSession")
            .await
            .map_err(map_portal_error)?;
        let options =
            Options::from([("session_handle_token", Variant::from(next_session_token()))]);
        let (answer, results) = portal::request_on(
            &bus,
            GLOBAL_SHORTCUTS_IFACE,
            "CreateSession",
            options,
            false,
            |_parent, options| (options,),
        )
        .await
        .map_err(map_portal_error)?;
        if answer == Answer::Declined {
            return Err(GlobalShortcutsError::Canceled);
        }
        let session_handle = parse_session_handle(&results)?;
        let (portal_signals, closed_signals) =
            subscribe_session_signals(&bus, owner.as_str(), &session_handle).await?;
        let (owner_watch, owner_gone) = portal::watch_owner_gone(&bus, owner.to_string());
        let (events_tx, events_rx) = async_channel::bounded(MAX_QUEUED_EVENTS);
        let inner = Rc::new(Inner {
            bus,
            session_handle: session_handle.clone(),
            closed: Cell::new(false),
            events_tx,
            events_rx,
            listener: RefCell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        let task = meridian_loop::Task::start(run_listener(
            weak,
            session_handle,
            portal_signals,
            closed_signals,
            owner_watch,
            owner_gone,
        ));
        *inner.listener.borrow_mut() = Some(task);
        Ok(Self(inner))
    }
}

async fn subscribe_or_close(
    bus: &Connection,
    session_handle: &OwnedObjectPath,
    target: (Option<&str>, &str, &str),
    member: Option<&str>,
) -> Result<impl Stream<Item = Message> + use<>, GlobalShortcutsError> {
    match meridian_loop::bus::signals(bus, target, member).await {
        Ok(stream) => Ok(stream),
        Err(error) => {
            if let Err(close_err) = close_session_on(bus, session_handle).await {
                tracing::debug!(
                    path = session_handle.as_str(),
                    "closing global shortcuts session after signal setup failure failed: {close_err}"
                );
            }
            Err(GlobalShortcutsError::Bus(ArcError::new(error)))
        }
    }
}

async fn subscribe_session_signals(
    bus: &Connection,
    owner: &str,
    session_handle: &OwnedObjectPath,
) -> Result<
    (
        impl Stream<Item = Message> + use<>,
        impl Stream<Item = Message> + use<>,
    ),
    GlobalShortcutsError,
> {
    let portal_signals = subscribe_or_close(
        bus,
        session_handle,
        (Some(owner), portal::PORTAL_PATH, GLOBAL_SHORTCUTS_IFACE),
        None,
    )
    .await?;
    let closed_signals = subscribe_or_close(
        bus,
        session_handle,
        (Some(owner), session_handle.as_str(), SESSION_IFACE),
        Some("Closed"),
    )
    .await?;
    Ok((portal_signals, closed_signals))
}

async fn run_listener(
    weak: Weak<Inner>,
    expected_session: OwnedObjectPath,
    portal_signals: impl Stream<Item = Message>,
    closed_signals: impl Stream<Item = Message>,
    _owner_watch: meridian_loop::Task,
    owner_gone: async_channel::Receiver<()>,
) {
    let mut portal_signals = std::pin::pin!(portal_signals);
    let mut closed_signals = std::pin::pin!(closed_signals);
    let mut owner_gone = std::pin::pin!(owner_gone.recv());
    loop {
        let outcome = {
            let portal_next = portal_signals.next();
            let closed_next = closed_signals.next();
            select(portal_next, select(closed_next, owner_gone.as_mut())).await
        };
        match outcome {
            Either::Left((Some(message), _)) => {
                if !dispatch_portal_signal(&weak, &expected_session, &message) {
                    return;
                }
            }
            Either::Left((None, _)) | Either::Right(_) => {
                if let Some(inner) = weak.upgrade() {
                    inner.mark_closed_by_portal();
                }
                return;
            }
        }
    }
}

fn dispatch_portal_signal(
    weak: &Weak<Inner>,
    expected_session: &OwnedObjectPath,
    message: &Message,
) -> bool {
    let Some(inner) = weak.upgrade() else {
        return false;
    };
    if let Some(event) = parse_portal_signal(message, expected_session)
        && inner.events_tx.try_send(event).is_err()
    {
        tracing::debug!("dropped global shortcuts event because queue is full");
    }
    true
}

fn watch_events(shortcuts: GlobalShortcuts, sender: Sender<ShortcutEvent>) -> Box<dyn Any> {
    let rx = shortcuts.0.events_rx.clone();
    Box::new(meridian_loop::Task::start(async move {
        let _keep = shortcuts;
        while let Ok(event) = rx.recv().await {
            sender.send(event);
        }
    }))
}

async fn close_session_on(bus: &Connection, path: &OwnedObjectPath) -> zbus::Result<()> {
    bus.call_method(
        Some(portal::PORTAL),
        path.as_str(),
        Some(SESSION_IFACE),
        "Close",
        &(),
    )
    .await
    .map(|_| ())
}

fn next_session_token() -> String {
    static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);
    format!(
        "meridian_shortcuts_{}_{}",
        std::process::id(),
        NEXT_SESSION.fetch_add(1, Ordering::Relaxed)
    )
}

fn map_portal_error(error: PortalError) -> GlobalShortcutsError {
    match error {
        PortalError::Bus(err) => GlobalShortcutsError::Bus(err),
        PortalError::Unasked(err) => GlobalShortcutsError::Call(err),
        PortalError::Io(err) => GlobalShortcutsError::Failed(err.to_string()),
        PortalError::Lost => GlobalShortcutsError::Lost,
        PortalError::Failed(detail) => GlobalShortcutsError::Failed(detail),
    }
}

fn map_configure_error(error: zbus::Error) -> GlobalShortcutsError {
    if meridian_loop::bus::error_name(&error)
        .is_some_and(|name| name.as_str() == meridian_loop::bus::error::UNKNOWN_METHOD)
    {
        return GlobalShortcutsError::Unsupported;
    }
    GlobalShortcutsError::Call(ArcError::new(error))
}

fn configure_options(activation_token: Option<&str>) -> Result<Options, GlobalShortcutsError> {
    let mut options = Options::new();
    let Some(token) = activation_token.filter(|token| !token.is_empty()) else {
        return Ok(options);
    };
    if token.len() > MAX_ACTIVATION_TOKEN_BYTES || token.chars().any(char::is_control) {
        return Err(GlobalShortcutsError::Failed(format!(
            "invalid activation token (limit {MAX_ACTIVATION_TOKEN_BYTES} bytes, no control characters)"
        )));
    }
    options.insert("activation_token", Variant::from(token.to_owned()));
    Ok(options)
}

fn encode_shortcuts(shortcuts: &[ShortcutSpec]) -> Result<Vec<WireShortcut>, GlobalShortcutsError> {
    if shortcuts.len() > MAX_SHORTCUTS {
        return Err(GlobalShortcutsError::Failed(format!(
            "too many global shortcuts: {} exceeds {MAX_SHORTCUTS}",
            shortcuts.len()
        )));
    }
    shortcuts.iter().map(encode_one_shortcut).collect()
}

fn encode_one_shortcut(spec: &ShortcutSpec) -> Result<WireShortcut, GlobalShortcutsError> {
    if spec.id.is_empty()
        || spec.id.len() > MAX_SHORTCUT_ID_BYTES
        || spec.id.chars().any(char::is_control)
    {
        return Err(GlobalShortcutsError::Failed(format!(
            "invalid shortcut id {:?}",
            spec.id
        )));
    }
    if spec.description.len() > MAX_DESCRIPTION_BYTES {
        return Err(GlobalShortcutsError::Failed(format!(
            "shortcut description for {:?} exceeds {MAX_DESCRIPTION_BYTES} bytes",
            spec.id
        )));
    }
    let mut details: HashMap<&'static str, Variant<'static>> = HashMap::new();
    details.insert("description", Variant::from(spec.description.clone()));
    if let Some(trigger) = spec
        .preferred_trigger
        .as_deref()
        .filter(|trigger| !trigger.is_empty())
    {
        if trigger.len() > MAX_TRIGGER_BYTES || trigger.chars().any(char::is_control) {
            return Err(GlobalShortcutsError::Failed(format!(
                "invalid preferred_trigger for {:?}",
                spec.id
            )));
        }
        details.insert("preferred_trigger", Variant::from(trigger.to_owned()));
    }
    Ok((spec.id.clone(), details))
}

fn parse_session_handle(results: &Results) -> Result<OwnedObjectPath, GlobalShortcutsError> {
    let value = results.get("session_handle").ok_or_else(|| {
        GlobalShortcutsError::Failed("missing session_handle in CreateSession response".to_owned())
    })?;
    if let Ok(cloned) = value.try_clone()
        && let Ok(raw) = String::try_from(cloned)
    {
        return OwnedObjectPath::try_from(raw).map_err(|error| {
            GlobalShortcutsError::Failed(format!("invalid session_handle path: {error}"))
        });
    }
    if let Ok(cloned) = value.try_clone()
        && let Ok(path) = OwnedObjectPath::try_from(cloned)
    {
        return Ok(path);
    }
    Err(GlobalShortcutsError::Failed(
        "session_handle is not a valid object path".to_owned(),
    ))
}

fn parse_shortcuts_results(results: &Results) -> Result<Vec<BoundShortcut>, GlobalShortcutsError> {
    let Some(value) = results.get("shortcuts") else {
        return Ok(Vec::new());
    };
    let entries: Vec<WireBoundShortcut> = value
        .try_clone()
        .ok()
        .and_then(|cloned| Vec::<WireBoundShortcut>::try_from(cloned).ok())
        .ok_or_else(|| {
            GlobalShortcutsError::Failed("malformed shortcuts list in portal response".to_owned())
        })?;
    Ok(parse_bound_shortcuts(entries))
}

fn parse_bound_shortcuts(entries: Vec<WireBoundShortcut>) -> Vec<BoundShortcut> {
    entries
        .into_iter()
        .take(MAX_SHORTCUTS)
        .filter(|(id, _)| !id.is_empty())
        .map(|(id, details)| BoundShortcut {
            id: truncate_utf8(&id, MAX_SHORTCUT_ID_BYTES),
            description: truncate_utf8(
                &variant_string(&details, "description"),
                MAX_DESCRIPTION_BYTES,
            ),
            trigger_description: truncate_utf8(
                &variant_string(&details, "trigger_description"),
                MAX_TRIGGER_BYTES,
            ),
        })
        .collect()
}

fn parse_portal_signal(
    message: &Message,
    expected_session: &OwnedObjectPath,
) -> Option<ShortcutEvent> {
    let header = message.header();
    let member = header.member()?.as_str();
    match member {
        "Activated" => parse_trigger_signal(message, expected_session, true),
        "Deactivated" => parse_trigger_signal(message, expected_session, false),
        "ShortcutsChanged" => {
            let (session, entries) =
                meridian_loop::bus::body::<(OwnedObjectPath, Vec<WireBoundShortcut>)>(message)?;
            (session == *expected_session)
                .then(|| ShortcutEvent::ShortcutsChanged(parse_bound_shortcuts(entries)))
        }
        _ => None,
    }
}

fn parse_trigger_signal(
    message: &Message,
    expected_session: &OwnedObjectPath,
    activated: bool,
) -> Option<ShortcutEvent> {
    let (session, shortcut_id, timestamp, options) =
        meridian_loop::bus::body::<(OwnedObjectPath, String, u64, HashMap<String, OwnedVariant>)>(
            message,
        )?;
    if session != *expected_session || shortcut_id.is_empty() {
        return None;
    }
    let shortcut_id = truncate_utf8(&shortcut_id, MAX_SHORTCUT_ID_BYTES);
    let activation_token = parse_activation_token(&options);
    Some(if activated {
        ShortcutEvent::Activated {
            shortcut_id,
            timestamp,
            activation_token,
        }
    } else {
        ShortcutEvent::Deactivated {
            shortcut_id,
            timestamp,
            activation_token,
        }
    })
}

fn parse_activation_token(options: &HashMap<String, OwnedVariant>) -> Option<String> {
    let token = variant_string(options, "activation_token");
    if token.is_empty()
        || token.len() > MAX_ACTIVATION_TOKEN_BYTES
        || token.chars().any(char::is_control)
    {
        return None;
    }
    Some(token)
}

fn variant_string(map: &HashMap<String, OwnedVariant>, key: &str) -> String {
    map.get(key)
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| String::try_from(value).ok())
        .unwrap_or_default()
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests;
