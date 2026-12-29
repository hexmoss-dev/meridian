//! Desktop notifications for Meridian toolkit apps.
//!
//! Switches automatically between the `org.freedesktop.portal.Notification`
//! desktop portal when running inside a sandbox and
//! `org.freedesktop.Notifications` on the session bus otherwise. Both routes
//! support string notification identifiers (for replacing and withdrawing),
//! priorities, categories, default actions, action buttons, and action
//! activation subscriptions. The unsandboxed freedesktop route also handles
//! `ActivationToken` signals and `inline-reply` (`NotificationReplied`).
//!
//! ```
//! use meridian_toolkit::notifications::{Notification, Priority};
//!
//! let note = Notification::new("sync-done", "Backup finished")
//!     .body("All files are up to date.")
//!     .priority(Priority::Normal)
//!     .button("Open Folder", "open");
//! assert_eq!(note.id, "sync-done");
//! ```

use std::{
    any::Any,
    cell::RefCell,
    collections::{HashMap, VecDeque},
    fmt,
    hash::{Hash, Hasher},
    rc::Rc,
};

use futures_util::StreamExt;
use zbus::{Connection, OwnedVariant, Variant};

use crate::{error::ArcError, sender::Sender, subscription::Subscription};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.Notification";

const FDO_BUS: &str = "org.freedesktop.Notifications";
const FDO_PATH: &str = "/org/freedesktop/Notifications";
const FDO_IFACE: &str = "org.freedesktop.Notifications";
const INLINE_REPLY_KEY: &str = "inline-reply";
const DEFAULT_ACTION_HINT: &str = "default-action";
const REPLY_PLACEHOLDER_HINT: &str = "x-kde-reply-placeholder-text";

const MAX_TRACKED_IDS: usize = 256;

/// Why a notification could not be sent or withdrawn.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum NotificationError {
    #[error("session bus unavailable: {0}")]
    Bus(#[source] ArcError),
    #[error("notification service call failed: {0}")]
    Call(#[source] ArcError),
}

/// Importance of a desktop notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

impl Priority {
    fn portal_name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    fn fdo_urgency(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Normal | Self::High => 1,
            Self::Urgent => 2,
        }
    }
}

/// An action button shown on a desktop notification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct NotificationButton {
    pub label: String,
    pub action: String,
    pub target: Option<String>,
}

impl NotificationButton {
    /// Creates an action button labeled `label` invoking `action`.
    pub fn new(label: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
            target: None,
        }
    }

    /// Attaches a string payload delivered alongside `action`.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

/// Inline text reply field shown on a desktop notification when the
/// notification server supports the freedesktop `inline-reply` extension.
/// On servers without `inline-reply` support and on the sandboxed portal
/// route, it falls back to a regular action button delivering `reply_text: None`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct InlineReply {
    pub label: String,
    pub action: String,
    pub target: Option<String>,
    pub placeholder: Option<String>,
}

impl InlineReply {
    /// Creates an inline reply prompt labeled `label` invoking `action`.
    pub fn new(label: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: action.into(),
            target: None,
            placeholder: None,
        }
    }

    /// Attaches a string payload delivered alongside `action`.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    /// Sets placeholder text shown inside the reply input field.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }
}

/// A desktop notification to display or replace under `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct Notification {
    pub id: String,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub priority: Priority,
    pub category: Option<String>,
    pub default_action: Option<String>,
    pub default_target: Option<String>,
    pub buttons: Vec<NotificationButton>,
    pub inline_reply: Option<InlineReply>,
}

impl Notification {
    /// Creates a notification identified by `id` with heading `title`.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: String::new(),
            icon: None,
            priority: Priority::Normal,
            category: None,
            default_action: None,
            default_target: None,
            buttons: Vec::new(),
            inline_reply: None,
        }
    }

    /// Sets the notification body text.
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    /// Icon name in the icon theme (such as `"mail-unread-symbolic"`).
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Sets the notification urgency / priority level.
    pub fn priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    /// Freedesktop notification category (such as `"im.received"` or `"call.incoming"`).
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    /// Action triggered when the user activates the notification body.
    pub fn default_action(mut self, action: impl Into<String>) -> Self {
        self.default_action = Some(action.into());
        self.default_target = None;
        self
    }

    /// Action and string target triggered when the user activates the notification body.
    pub fn default_action_with_target(
        mut self,
        action: impl Into<String>,
        target: impl Into<String>,
    ) -> Self {
        self.default_action = Some(action.into());
        self.default_target = Some(target.into());
        self
    }

    /// Appends an action button to the notification.
    pub fn button(mut self, label: impl Into<String>, action: impl Into<String>) -> Self {
        self.buttons.push(NotificationButton {
            label: label.into(),
            action: action.into(),
            target: None,
        });
        self
    }

    /// Appends an action button with a string target payload.
    pub fn button_with_target(
        mut self,
        label: impl Into<String>,
        action: impl Into<String>,
        target: impl Into<String>,
    ) -> Self {
        self.buttons.push(NotificationButton {
            label: label.into(),
            action: action.into(),
            target: Some(target.into()),
        });
        self
    }

    /// Enables an inline text reply field on the notification, falling back to
    /// a regular action button on servers without `inline-reply` support or on
    /// the sandboxed portal route.
    pub fn inline_reply(mut self, reply: InlineReply) -> Self {
        self.inline_reply = Some(reply);
        self
    }
}

/// An action or inline reply invoked by the user on a notification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NotificationAction {
    pub id: String,
    pub action: String,
    pub target: Option<String>,
    pub reply_text: Option<String>,
    pub activation_token: Option<String>,
}

impl NotificationAction {
    #[must_use]
    pub fn new(id: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            action: action.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    #[must_use]
    pub fn action(mut self, action: impl Into<String>) -> Self {
        self.action = action.into();
        self
    }

    #[must_use]
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }

    #[must_use]
    pub fn reply_text(mut self, reply_text: impl Into<String>) -> Self {
        self.reply_text = Some(reply_text.into());
        self
    }

    #[must_use]
    pub fn activation_token(mut self, activation_token: impl Into<String>) -> Self {
        self.activation_token = Some(activation_token.into());
        self
    }
}

struct Tracked {
    server_id: u32,
    default_action: Option<(String, Option<String>)>,
    buttons: HashMap<String, (String, Option<String>)>,
    inline_reply: Option<(String, Option<String>)>,
    activation_token: Option<String>,
}

#[derive(Default)]
struct TrackedMap {
    entries: HashMap<String, Tracked>,
    order: VecDeque<String>,
}

impl TrackedMap {
    fn get(&self, id: &str) -> Option<&Tracked> {
        self.entries.get(id)
    }

    fn insert(&mut self, id: String, tracked: Tracked) {
        self.entries.retain(|existing_id, entry| {
            existing_id == &id || entry.server_id != tracked.server_id
        });
        self.order
            .retain(|existing| existing != &id && self.entries.contains_key(existing));
        if !self.entries.contains_key(&id) {
            while self.entries.len() >= MAX_TRACKED_IDS {
                let Some(oldest) = self.order.pop_front() else {
                    break;
                };
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(id.clone());
        self.entries.insert(id, tracked);
    }

    fn remove_matching(&mut self, id: &str, server_id: u32) {
        if self
            .entries
            .get(id)
            .is_some_and(|entry| entry.server_id == server_id)
        {
            self.entries.remove(id);
            self.order.retain(|existing| existing != id);
        }
    }

    fn remove_server_id(&mut self, server_id: u32) {
        self.entries.retain(|_, entry| entry.server_id != server_id);
        self.order.retain(|id| self.entries.contains_key(id));
    }

    fn find_by_server_id_mut(&mut self, server_id: u32) -> Option<(&String, &mut Tracked)> {
        self.entries
            .iter_mut()
            .find(|(_, entry)| entry.server_id == server_id)
    }

    fn set_activation_token(&mut self, server_id: u32, token: String) {
        if let Some((_, entry)) = self.find_by_server_id_mut(server_id) {
            entry.activation_token = (!token.is_empty()).then_some(token);
        }
    }
}

struct Inner {
    app_id: String,
    app_name: String,
    use_portal: bool,
    connection: Option<Connection>,
    tracked: RefCell<TrackedMap>,
}

/// Client for sending, replacing, withdrawing, and receiving actions from
/// desktop notifications.
#[derive(Clone)]
pub struct Notifier(Rc<Inner>);

impl fmt::Debug for Notifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Notifier")
            .field("app_id", &self.0.app_id)
            .field("app_name", &self.0.app_name)
            .field("use_portal", &self.0.use_portal)
            .finish()
    }
}

impl PartialEq for Notifier {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Notifier {}

impl Hash for Notifier {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl Notifier {
    /// Creates a notifier for `app_id` and `app_name`, choosing the desktop
    /// portal inside a sandbox and `org.freedesktop.Notifications` otherwise.
    #[must_use]
    pub fn new(app_id: impl Into<String>, app_name: impl Into<String>) -> Self {
        Self(Rc::new(Inner {
            app_id: app_id.into(),
            app_name: app_name.into(),
            use_portal: crate::portal::sandboxed(),
            connection: None,
            tracked: RefCell::new(TrackedMap::default()),
        }))
    }

    /// Creates a notifier bound to an explicit D-Bus `connection` and backend
    /// choice (useful for tests against a private session bus).
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_connection(
        connection: Connection,
        app_id: impl Into<String>,
        app_name: impl Into<String>,
        use_portal: bool,
    ) -> Self {
        Self(Rc::new(Inner {
            app_id: app_id.into(),
            app_name: app_name.into(),
            use_portal,
            connection: Some(connection),
            tracked: RefCell::new(TrackedMap::default()),
        }))
    }

    /// Sends `notification`, replacing any existing notification with the same
    /// [`Notification::id`].
    ///
    /// # Errors
    ///
    /// Returns [`NotificationError`] when the session bus is unreachable or
    /// the notification service rejects the call.
    pub async fn send(&self, notification: &Notification) -> Result<(), NotificationError> {
        let bus = self.bus().await?;
        if self.0.use_portal {
            send_portal(&bus, notification).await
        } else {
            self.send_fdo(&bus, notification).await
        }
    }

    /// Withdraws a notification by its string `id`.
    ///
    /// # Errors
    ///
    /// Returns [`NotificationError`] when the session bus is unreachable or
    /// the notification service fails.
    pub async fn withdraw(&self, id: &str) -> Result<(), NotificationError> {
        let bus = self.bus().await?;
        if self.0.use_portal {
            bus.call_method(
                Some(PORTAL_BUS),
                PORTAL_PATH,
                Some(PORTAL_IFACE),
                "RemoveNotification",
                &(id,),
            )
            .await
            .map_err(|error| NotificationError::Call(ArcError::new(error)))?;
            return Ok(());
        }
        let server_id = self.0.tracked.borrow().get(id).map(|entry| entry.server_id);
        if let Some(server_id) = server_id {
            bus.call_method(
                Some(FDO_BUS),
                FDO_PATH,
                Some(FDO_IFACE),
                "CloseNotification",
                &(server_id,),
            )
            .await
            .map_err(|error| NotificationError::Call(ArcError::new(error)))?;
            self.0.tracked.borrow_mut().remove_matching(id, server_id);
        }
        Ok(())
    }

    /// Subscribes to action invocations on notifications sent by this notifier.
    pub fn actions(&self) -> Subscription<NotificationAction> {
        Subscription::new(self.clone(), watch_actions)
    }

    async fn bus(&self) -> Result<Connection, NotificationError> {
        if let Some(connection) = &self.0.connection {
            return Ok(connection.clone());
        }
        meridian_loop::bus::session()
            .await
            .map_err(|error| NotificationError::Bus(ArcError::new(error)))
    }

    async fn send_fdo(
        &self,
        bus: &Connection,
        notification: &Notification,
    ) -> Result<(), NotificationError> {
        let replaces_id = self
            .0
            .tracked
            .borrow()
            .get(&notification.id)
            .map_or(0, |entry| entry.server_id);
        let (actions, button_map) = fdo_actions(notification);
        let hints = fdo_hints(&self.0.app_id, notification);
        let escaped_body = meridian_loop::bus::markup_escaped(&notification.body);
        let icon = notification.icon.as_deref().unwrap_or("");
        let reply = bus
            .call_method(
                Some(FDO_BUS),
                FDO_PATH,
                Some(FDO_IFACE),
                "Notify",
                &(
                    self.0.app_name.as_str(),
                    replaces_id,
                    icon,
                    notification.title.as_str(),
                    escaped_body.as_str(),
                    actions,
                    hints,
                    -1_i32,
                ),
            )
            .await
            .map_err(|error| NotificationError::Call(ArcError::new(error)))?;
        let server_id: u32 = reply
            .body()
            .deserialize()
            .map_err(|error| NotificationError::Call(ArcError::new(error)))?;
        let default_action = notification
            .default_action
            .as_ref()
            .map(|action| (action.clone(), notification.default_target.clone()));
        let inline_reply = notification
            .inline_reply
            .as_ref()
            .map(|reply| (reply.action.clone(), reply.target.clone()));
        self.0.tracked.borrow_mut().insert(
            notification.id.clone(),
            Tracked {
                server_id,
                default_action,
                buttons: button_map,
                inline_reply,
                activation_token: None,
            },
        );
        Ok(())
    }
}

fn portal_button(
    label: &str,
    action: &str,
    target: Option<&str>,
) -> HashMap<&'static str, Variant<'static>> {
    let mut entry = HashMap::new();
    entry.insert("label", Variant::from(label.to_owned()));
    entry.insert("action", Variant::from(action.to_owned()));
    if let Some(target) = target {
        entry.insert("target", Variant::from(target.to_owned()));
    }
    entry
}

fn portal_payload(notification: &Notification) -> HashMap<&'static str, Variant<'static>> {
    let mut map: HashMap<&'static str, Variant<'static>> = HashMap::new();
    map.insert("title", Variant::from(notification.title.clone()));
    if !notification.body.is_empty() {
        map.insert("body", Variant::from(notification.body.clone()));
    }
    if let Some(icon) = &notification.icon {
        let themed = Variant::from(vec![icon.clone()]);
        map.insert("icon", Variant::from(("themed", themed)));
    }
    map.insert(
        "priority",
        Variant::from(notification.priority.portal_name()),
    );
    if let Some(category) = &notification.category {
        map.insert("category", Variant::from(category.clone()));
    }
    if let Some(action) = &notification.default_action {
        map.insert("default-action", Variant::from(action.clone()));
    }
    if let Some(target) = &notification.default_target {
        map.insert("default-action-target", Variant::from(target.clone()));
    }
    let mut buttons: Vec<HashMap<&'static str, Variant<'static>>> = Vec::new();
    if let Some(reply) = &notification.inline_reply {
        buttons.push(portal_button(
            &reply.label,
            &reply.action,
            reply.target.as_deref(),
        ));
    }
    buttons.extend(
        notification
            .buttons
            .iter()
            .map(|btn| portal_button(&btn.label, &btn.action, btn.target.as_deref())),
    );
    if !buttons.is_empty() {
        map.insert("buttons", Variant::from(buttons));
    }
    map
}

async fn send_portal(
    bus: &Connection,
    notification: &Notification,
) -> Result<(), NotificationError> {
    let payload = portal_payload(notification);
    bus.call_method(
        Some(PORTAL_BUS),
        PORTAL_PATH,
        Some(PORTAL_IFACE),
        "AddNotification",
        &(notification.id.as_str(), payload),
    )
    .await
    .map_err(|error| NotificationError::Call(ArcError::new(error)))?;
    Ok(())
}

type ButtonActionMap = HashMap<String, (String, Option<String>)>;

fn fdo_actions(notification: &Notification) -> (Vec<String>, ButtonActionMap) {
    let mut actions = Vec::new();
    let mut button_map = HashMap::new();
    if notification.default_action.is_some() {
        actions.push("default".to_owned());
        actions.push(String::new());
    }
    if let Some(reply) = &notification.inline_reply {
        actions.push(INLINE_REPLY_KEY.to_owned());
        actions.push(reply.label.clone());
    }
    for (index, button) in notification.buttons.iter().enumerate() {
        let key = format!("btn:{index}:{}", button.action);
        actions.push(key.clone());
        actions.push(button.label.clone());
        button_map.insert(key, (button.action.clone(), button.target.clone()));
    }
    (actions, button_map)
}

fn fdo_hints(app_id: &str, notification: &Notification) -> HashMap<&'static str, Variant<'static>> {
    let mut hints = HashMap::new();
    hints.insert("urgency", Variant::U8(notification.priority.fdo_urgency()));
    if !app_id.is_empty() {
        hints.insert("desktop-entry", Variant::from(app_id.to_owned()));
    }
    if let Some(category) = &notification.category {
        hints.insert("category", Variant::from(category.clone()));
    }
    if let Some(action) = notification
        .default_action
        .as_deref()
        .filter(|action| !action.is_empty())
    {
        hints.insert(DEFAULT_ACTION_HINT, Variant::from(action.to_owned()));
    }
    if let Some(placeholder) = notification
        .inline_reply
        .as_ref()
        .and_then(|reply| reply.placeholder.as_ref())
        .filter(|placeholder| !placeholder.is_empty())
    {
        hints.insert(REPLY_PLACEHOLDER_HINT, Variant::from(placeholder.clone()));
    }
    hints
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "Subscription::new requires an Option<Box<dyn Any>> starter"
)]
fn watch_actions(notifier: Notifier, sender: Sender<NotificationAction>) -> Option<Box<dyn Any>> {
    let task = meridian_loop::Task::start(async move {
        let bus = match notifier.bus().await {
            Ok(bus) => bus,
            Err(err) => {
                tracing::warn!("notification action subscription failed to connect: {err}");
                return;
            }
        };
        if notifier.0.use_portal {
            listen_portal_actions(&bus, sender).await;
        } else {
            listen_fdo_actions(&notifier, &bus, sender).await;
        }
    });
    Some(Box::new(task))
}

async fn listen_portal_actions(bus: &Connection, sender: Sender<NotificationAction>) {
    let mut stream = match meridian_loop::bus::signals(
        bus,
        (Some(PORTAL_BUS), PORTAL_PATH, PORTAL_IFACE),
        Some("ActionInvoked"),
    )
    .await
    {
        Ok(stream) => stream,
        Err(err) => {
            tracing::warn!("portal notification action subscription failed: {err}");
            return;
        }
    };
    while let Some(signal) = stream.next().await {
        if let Some((id, action, params)) =
            meridian_loop::bus::body::<(String, String, Vec<OwnedVariant>)>(&signal)
        {
            let target = params
                .into_iter()
                .next()
                .and_then(|value| String::try_from(value).ok());
            sender.send(NotificationAction {
                id,
                action,
                target,
                reply_text: None,
                activation_token: None,
            });
        }
    }
}

async fn listen_fdo_actions(
    notifier: &Notifier,
    bus: &Connection,
    sender: Sender<NotificationAction>,
) {
    let mut stream =
        match meridian_loop::bus::signals(bus, (Some(FDO_BUS), FDO_PATH, FDO_IFACE), None).await {
            Ok(stream) => stream,
            Err(err) => {
                tracing::warn!("notification action subscription failed: {err}");
                return;
            }
        };
    while let Some(signal) = stream.next().await {
        let member = signal.header().member().map(|m| m.as_str().to_owned());
        match member.as_deref() {
            Some("ActivationToken") => {
                if let Some((server_id, token)) = meridian_loop::bus::body::<(u32, String)>(&signal)
                {
                    notifier
                        .0
                        .tracked
                        .borrow_mut()
                        .set_activation_token(server_id, token);
                }
            }
            Some("ActionInvoked") => {
                if let Some((server_id, key)) = meridian_loop::bus::body::<(u32, String)>(&signal)
                    && let Some(resolved) =
                        resolve_fdo_action(&mut notifier.0.tracked.borrow_mut(), server_id, &key)
                {
                    sender.send(resolved);
                }
            }
            Some("NotificationReplied") => {
                if let Some((server_id, text)) = meridian_loop::bus::body::<(u32, String)>(&signal)
                    && let Some(resolved) =
                        resolve_fdo_reply(&mut notifier.0.tracked.borrow_mut(), server_id, text)
                {
                    sender.send(resolved);
                }
            }
            Some("NotificationClosed") => {
                if let Some((server_id, _reason)) = meridian_loop::bus::body::<(u32, u32)>(&signal)
                {
                    notifier.0.tracked.borrow_mut().remove_server_id(server_id);
                }
            }
            _ => {}
        }
    }
}

fn resolve_fdo_action(
    tracked: &mut TrackedMap,
    server_id: u32,
    key: &str,
) -> Option<NotificationAction> {
    let (id, entry) = tracked.find_by_server_id_mut(server_id)?;
    // Consume any stashed token even on an unknown key so it cannot attach to a later click.
    let activation_token = entry.activation_token.take();
    let (action, target) = if key == "default" {
        entry.default_action.as_ref()?
    } else if key == INLINE_REPLY_KEY {
        entry.inline_reply.as_ref()?
    } else {
        entry.buttons.get(key)?
    };
    Some(NotificationAction {
        id: id.clone(),
        action: action.clone(),
        target: target.clone(),
        reply_text: None,
        activation_token,
    })
}

fn resolve_fdo_reply(
    tracked: &mut TrackedMap,
    server_id: u32,
    text: String,
) -> Option<NotificationAction> {
    let (id, entry) = tracked.find_by_server_id_mut(server_id)?;
    let (action, target) = entry.inline_reply.clone()?;
    let activation_token = entry.activation_token.take();
    Some(NotificationAction {
        id: id.clone(),
        action,
        target,
        reply_text: Some(text),
        activation_token,
    })
}

#[cfg(test)]
mod tests;
