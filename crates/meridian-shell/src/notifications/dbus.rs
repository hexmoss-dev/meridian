use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    pin::pin,
    rc::{Rc, Weak},
};

use futures_util::StreamExt;
use meridian_config::groups;
use meridian_loop::bus::{self, Outbox, Properties, Return, SignalEvent};
use serde::Serialize;
use zbus::{
    Connection, Message, MessageStream,
    fdo::{DBusProxy, RequestNameReply},
    zvariant::DynamicType,
};

use super::{Notification, Notifications, Reason};
use crate::{config, control_center::alerts};

/// Caps concurrent unknown senders awaiting D-Bus PID lookups.
const MAX_HELD_SENDERS: usize = 64;
/// Caps queued calls per sender while its initial PID lookup is in flight.
const MAX_HELD_PER_SENDER: usize = 32;
/// Caps cached D-Bus sender identities against connection-churn leaks.
const MAX_CACHED_POSTERS: usize = 256;

const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";
pub(super) const LOCK_SCREEN: &str = "org.hexmoss.meridian.Notifications";
const INTROSPECTION: &str = r#"<node>
  <interface name="org.freedesktop.Notifications">
    <method name="GetCapabilities"><arg type="as" direction="out"/></method>
    <method name="Notify">
      <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
      <arg type="u" direction="out"/>
    </method>
    <method name="CloseNotification"><arg type="u" direction="in"/></method>
    <method name="GetServerInformation">
      <arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/>
      <arg type="s" direction="out"/>
    </method>
    <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
    <signal name="NotificationReplied"><arg type="u"/><arg type="s"/></signal>
    <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
    <signal name="ActivationToken"><arg type="u"/><arg type="s"/></signal>
  </interface>
  <interface name="org.hexmoss.meridian.Notifications">
    <method name="LockScreen"><arg type="a(ssu)" direction="out"/></method>
    <signal name="Changed"/>
  </interface>
</node>"#;

pub(super) type Notify = (
    String,
    u32,
    String,
    String,
    String,
    Vec<String>,
    Properties,
    i32,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Poster {
    Session,
    App(Option<String>),
}

impl Poster {
    fn of(pid: &zbus::fdo::Result<u32>) -> Option<Self> {
        match *pid {
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => None,
            Ok(pid) if !meridian_desktop::access::sandboxed(pid) => Some(Self::Session),
            Ok(pid) => Some(Self::App(meridian_desktop::access::app_id(pid))),
            Err(_) => Some(Self::App(None)),
        }
    }

    pub(super) fn may_change(&self, owner: &Self) -> bool {
        match (self, owner) {
            (Self::Session, Self::Session) => true,
            (Self::App(Some(app)), Self::App(Some(owner))) => app == owner,
            _ => false,
        }
    }

    pub(super) fn settings(&self, entry: &str, app: &str) -> String {
        match self {
            Self::App(None) => String::new(),
            _ => alerts::settings_name(entry, app),
        }
    }

    pub(super) fn entry(&self, named: String, app: &str) -> String {
        match self {
            Self::Session if named.is_empty() => alerts::entry_named(app).unwrap_or_default(),
            Self::Session => named,
            Self::App(None) => String::new(),
            Self::App(Some(id)) => {
                let bare = named.trim_end_matches(".desktop");
                let under = bare
                    .strip_prefix(id.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
                if under { named } else { id.clone() }
            }
        }
    }

    pub(super) fn allows_sound_file(&self) -> bool {
        matches!(self, Self::Session)
    }

    pub(super) fn icon(&self, value: String) -> IconChoice {
        let Self::App(app_id) = self else {
            return IconChoice::Direct(value);
        };
        if value.is_empty() {
            return IconChoice::Direct(value);
        }
        let is_file_uri = value
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"));
        match meridian_desktop::Icon::from_notification(&value) {
            meridian_desktop::Icon::File(path) => {
                if let Some(app) = app_id.as_ref() {
                    IconChoice::Shared {
                        app: app.clone(),
                        path,
                    }
                } else {
                    tracing::debug!(
                        "dropped notification icon path from sandboxed sender: {value}"
                    );
                    IconChoice::Dropped
                }
            }
            meridian_desktop::Icon::Named(_) if is_file_uri => {
                tracing::debug!("dropped notification icon path from sandboxed sender: {value}");
                IconChoice::Dropped
            }
            meridian_desktop::Icon::Named(_) => IconChoice::Direct(value),
        }
    }
}

async fn resolve_poster(pid: zbus::fdo::Result<u32>) -> Option<Poster> {
    meridian_loop::off_thread(move || Poster::of(&pid))
        .await
        .unwrap_or(Some(Poster::App(None)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IconChoice {
    Direct(String),
    /// A file path from a sandboxed sender that must be opened off-thread
    /// beneath the app's shared folders and staged into our private directory.
    Shared {
        app: String,
        path: PathBuf,
    },
    Dropped,
}

enum HoldOutcome {
    StartLookup,
    Queued,
    SenderFull(Message),
    SendersFull(Message),
}

fn cache_poster(posters: &mut HashMap<String, Poster>, sender: String, poster: Poster) {
    if let Some(existing) = posters.get_mut(&sender) {
        *existing = poster;
    } else if posters.len() < MAX_CACHED_POSTERS {
        posters.insert(sender, poster);
    }
}

fn lock_screen_entries(
    notifications: &[Notification],
    allow: impl Fn(&str) -> bool,
) -> Vec<(String, String, u32)> {
    let mut groups: Vec<(String, String, String, u32)> = Vec::new();
    for notification in notifications
        .iter()
        .rev()
        .filter(|notification| !notification.transient && allow(&notification.settings))
    {
        match groups.iter_mut().find(|(settings, app, _, _)| {
            *settings == notification.settings && *app == notification.app
        }) {
            Some((_, _, _, count)) => *count = count.saturating_add(1),
            None => groups.push((
                notification.settings.clone(),
                notification.app.clone(),
                notification.icon.clone(),
                1,
            )),
        }
    }
    groups
        .into_iter()
        .map(|(_, app, icon, count)| (app, icon, count))
        .collect()
}

fn departed_senders(
    posters: &HashMap<String, Poster>,
    notifications: &[Notification],
    live_names: &HashSet<String>,
) -> Vec<String> {
    let mut departed: HashSet<String> = posters
        .keys()
        .filter(|name| !live_names.contains(*name))
        .cloned()
        .collect();
    for notification in notifications {
        if let Some(poster) = &notification.poster
            && !live_names.contains(poster)
        {
            departed.insert(poster.clone());
        }
    }
    departed.into_iter().collect()
}

fn hold_call(held: &mut HashMap<String, Vec<Message>>, sender: &str, call: Message) -> HoldOutcome {
    if let Some(queue) = held.get_mut(sender) {
        if queue.len() >= MAX_HELD_PER_SENDER {
            return HoldOutcome::SenderFull(call);
        }
        queue.push(call);
        return HoldOutcome::Queued;
    }
    if held.len() >= MAX_HELD_SENDERS {
        return HoldOutcome::SendersFull(call);
    }
    held.insert(sender.to_owned(), vec![call]);
    HoldOutcome::StartLookup
}

impl Notifications {
    pub(super) fn serve(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let serving = meridian_loop::Task::start(async move {
            if let Err(error) = serve(weak).await {
                tracing::warn!("notifications cannot be served: {error}");
            }
        });
        self.serving.borrow_mut().push(serving);
    }

    fn called(self: &Rc<Self>, call: Message) {
        let Some(sender) = call.header().sender().map(ToString::to_string) else {
            return;
        };
        let known = self.posters.borrow().get(&sender).cloned();
        if let Some(poster) = known {
            self.answer(&call, Some(&sender), &poster);
            return;
        }
        let Some(lookup) = self.lookup.borrow().clone() else {
            return;
        };
        match hold_call(&mut self.held.borrow_mut(), &sender, call) {
            HoldOutcome::StartLookup => self.look_up(sender, lookup),
            HoldOutcome::Queued => {}
            HoldOutcome::SenderFull(call) => {
                self.refuse(
                    &call,
                    bus::error::LIMITS_EXCEEDED,
                    format!("{sender} has {MAX_HELD_PER_SENDER} calls waiting"),
                );
            }
            HoldOutcome::SendersFull(call) => {
                self.refuse(
                    &call,
                    bus::error::LIMITS_EXCEEDED,
                    format!("{MAX_HELD_SENDERS} notification senders are already waiting"),
                );
            }
        }
    }

    fn look_up(self: &Rc<Self>, sender: String, lookup: DBusProxy<'static>) {
        self.looking_up.borrow_mut().start(&sender);
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let pid = match zbus::names::BusName::try_from(sender.as_str()) {
                Ok(name) => lookup.get_connection_unix_process_id(name).await,
                Err(error) => Err(zbus::fdo::Error::InvalidArgs(error.to_string())),
            };
            let resolved = resolve_poster(pid).await;
            let Some(notifications) = weak.upgrade() else {
                return;
            };
            let here = notifications.looking_up.borrow_mut().end(&sender);
            let held = (notifications.held.borrow_mut())
                .remove(&sender)
                .unwrap_or_default();
            // One gone before it was known still posts, as an app with no
            // id, with nobody to tell what becomes of it.
            let Some(poster) = resolved.filter(|_| here) else {
                for call in held {
                    notifications.answer(&call, None, &Poster::App(None));
                }
                return;
            };
            cache_poster(
                &mut notifications.posters.borrow_mut(),
                sender.clone(),
                poster.clone(),
            );
            for call in held {
                notifications.answer(&call, Some(&sender), &poster);
            }
        });
    }

    fn refuse(&self, call: &Message, name: &'static str, detail: String) {
        if let Some(outbox) = &*self.outbox.borrow() {
            outbox.reply(call, Err((name, detail)));
        }
    }

    fn left(&self, name: &str) {
        self.posters.borrow_mut().remove(name);
        self.looking_up.borrow_mut().left(name);
        super::clear_poster(&mut self.notifications.borrow_mut(), name);
    }

    fn answer(self: &Rc<Self>, call: &Message, sender: Option<&str>, poster: &Poster) {
        let answer = bus::standard(call, PATH, INTROSPECTION).unwrap_or_else(|| {
            let header = call.header();
            match header.member().map_or("", |member| member.as_str()) {
                "GetCapabilities" => Ok(Return::with((vec![
                    "actions",
                    "body",
                    "body-markup",
                    "icon-static",
                    "inline-reply",
                    "persistence",
                ],))),
                "Notify" => bus::args::<Notify>(call)
                    .map(|notify| Return::with((self.notify(notify, sender, poster),))),
                "CloseNotification" => bus::args::<(u32,)>(call).map(|(id,)| {
                    let owned = self.find(id).and_then(|notification| notification.owner);
                    if owned.is_some_and(|owner| poster.may_change(&owner)) {
                        self.close(id, Reason::Closed);
                    }
                    Return::empty()
                }),
                "GetServerInformation" => Ok(Return::with((
                    "Meridian",
                    "Meridian",
                    env!("CARGO_PKG_VERSION"),
                    "1.2",
                ))),
                // Which apps have notifications waiting is the lock's to
                // know, never a sandboxed app's.
                "LockScreen" if *poster == Poster::Session => {
                    Ok(Return::with((self.lock_screen(),)))
                }
                "LockScreen" => Err((
                    bus::error::ACCESS_DENIED,
                    "only the lock screen asks".to_owned(),
                )),
                member => Err((bus::error::UNKNOWN_METHOD, format!("no method {member}"))),
            }
        });
        if let Some(outbox) = &*self.outbox.borrow() {
            outbox.reply(call, answer);
        }
    }

    fn lock_screen(&self) -> Vec<(String, String, u32)> {
        if !config::get::<groups::Notifications>().on_lock_screen {
            return Vec::new();
        }
        lock_screen_entries(&self.notifications.borrow(), alerts::on_lock_screen)
    }

    pub(super) fn emit(
        &self,
        interface: &str,
        signal: &str,
        body: &(impl Serialize + DynamicType),
    ) {
        if let Some(outbox) = &*self.outbox.borrow() {
            outbox.signal(PATH, interface, signal, body);
        }
    }

    pub(super) fn tell_poster(
        &self,
        notification: &Notification,
        signal: &str,
        body: &(impl Serialize + DynamicType),
    ) {
        if let (Some(outbox), Some(poster)) = (&*self.outbox.borrow(), &notification.poster) {
            outbox.signal_to(Some(poster), PATH, INTERFACE, signal, body);
        }
    }
}

async fn reconcile_posters(notifications: &Notifications, lookup: &DBusProxy<'_>) {
    match lookup.list_names().await {
        Ok(names) => {
            let live: HashSet<String> = names.into_iter().map(|name| name.to_string()).collect();
            let gone = departed_senders(
                &notifications.posters.borrow(),
                &notifications.notifications.borrow(),
                &live,
            );
            for name in gone {
                notifications.left(&name);
            }
        }
        Err(error) => {
            tracing::warn!("could not reconcile notification senders after bus overflow: {error}");
            notifications.posters.borrow_mut().clear();
        }
    }
}

async fn watch_departures(
    connection: Connection,
    lookup: DBusProxy<'static>,
    notifications: Weak<Notifications>,
) {
    let owners = match bus::signals_with_overflow(
        &connection,
        (None, "/org/freedesktop/DBus", "org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
    )
    .await
    {
        Ok(owners) => owners,
        Err(error) => {
            tracing::warn!("cannot follow notification sender disconnects: {error}");
            return;
        }
    };
    let mut owners = pin!(owners);
    while let Some(event) = owners.next().await {
        let Some(notifications) = notifications.upgrade() else {
            return;
        };
        match event {
            SignalEvent::Overflow => reconcile_posters(&notifications, &lookup).await,
            SignalEvent::Message(signal) => {
                let header = signal.header();
                let from_bus = header
                    .sender()
                    .is_some_and(|sender| sender == "org.freedesktop.DBus")
                    && header
                        .member()
                        .is_some_and(|member| member == "NameOwnerChanged");
                if let Some((name, _, owner)) = from_bus
                    .then(|| bus::body::<(String, String, String)>(&signal))
                    .flatten()
                    && owner.is_empty()
                {
                    notifications.left(&name);
                }
            }
        }
    }
}

async fn serve(notifications: Weak<Notifications>) -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()?.build().await?;
    // Read from now on, so that no call made once the name is taken is
    // missed.
    let mut calls = MessageStream::from(&connection);
    let (outbox, sending) = Outbox::sending(&connection);
    let Some(kept) = notifications.upgrade() else {
        return Ok(());
    };
    kept.outbox.replace(Some(outbox));
    kept.serving
        .borrow_mut()
        .push(meridian_loop::Task::start(sending));
    drop(kept);
    // Asked of the bus itself: the connection's own asking expects an
    // object server, and the calls here are read without one.
    let names = DBusProxy::new(&connection).await?;
    let lookup_connection = zbus::connection::Builder::session()?.build().await?;
    let lookup = DBusProxy::builder(&lookup_connection)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    if let Some(kept) = notifications.upgrade() {
        kept.lookup.replace(Some(lookup.clone()));
        kept.serving
            .borrow_mut()
            .push(meridian_loop::Task::start(watch_departures(
                lookup_connection,
                lookup,
                Weak::clone(&notifications),
            )));
    }
    #[expect(
        clippy::default_trait_access,
        reason = "zbus does not export the type of no flags"
    )]
    let reply = names
        .request_name(
            zbus::names::WellKnownName::try_from(INTERFACE)?,
            // Queued while another server has it, as it may leave.
            Default::default(),
        )
        .await?;
    if reply == RequestNameReply::InQueue {
        tracing::warn!("another notification server has {INTERFACE}; none are shown");
    }
    while let Some(call) = calls.next().await {
        let Some(notifications) = notifications.upgrade() else {
            return Ok(());
        };
        let Ok(call) = call else {
            continue;
        };
        if call.message_type() == zbus::message::Type::MethodCall {
            notifications.called(call);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
