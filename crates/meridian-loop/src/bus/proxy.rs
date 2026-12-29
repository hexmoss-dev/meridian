use std::{
    cell::RefCell,
    collections::HashMap,
    pin::pin,
    rc::Rc,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use futures_util::{Stream, StreamExt, future::Either};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{
    Connection, DynamicType, ObjectPath, OwnedObjectPath, OwnedVariant, Type, Variant,
    message::Message,
    proxy::{CacheProperties, MethodFlags},
};

use super::{
    PROPERTIES,
    connection::{draining, session},
    watch::{signals, watch_properties},
};
use crate::Task;

/// Calls `method` of `interface` of `service`'s object at `path`, letting
/// the service ask for authorization, as through polkit's agent, while the
/// call waits for its answer.
///
/// # Errors
/// When the call fails or is refused.
pub async fn ask_authorized<R: DeserializeOwned + Type>(
    bus: &Connection,
    (service, path, interface): (&str, &str, &str),
    method: &str,
    body: &(impl Serialize + DynamicType),
) -> zbus::Result<R> {
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(bus)
        .destination(service)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    proxy
        .call_with_flags::<_, _, R>(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body)
        .await?
        .ok_or_else(|| zbus::Error::Failure(format!("{method} gave no answer")))
}

/// Resolves the Unix process ID of the D-Bus caller identified by `header`.
///
/// # Errors
/// `AccessDenied` when `header` lacks a valid sender or the bus daemon cannot
/// resolve the caller's process ID.
pub async fn caller_pid(
    connection: &Connection,
    header: &zbus::message::Header<'_>,
) -> zbus::fdo::Result<u32> {
    let sender = header
        .sender()
        .map(zbus::names::UniqueName::as_str)
        .filter(|sender| !sender.is_empty())
        .ok_or_else(|| zbus::fdo::Error::AccessDenied("missing bus sender".to_owned()))?;
    let name = zbus::names::BusName::try_from(sender)
        .map_err(|error| zbus::fdo::Error::AccessDenied(format!("invalid bus sender: {error}")))?;
    let dbus = zbus::fdo::DBusProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|error| {
            zbus::fdo::Error::AccessDenied(format!("cannot verify caller: {error}"))
        })?;
    dbus.get_connection_unix_process_id(name)
        .await
        .map_err(|error| zbus::fdo::Error::AccessDenied(format!("cannot identify caller: {error}")))
}

/// How long in-flight calls have to be answered when flushing before exit.
const FLUSH_WITHIN: Duration = Duration::from_secs(25);

static IN_FLIGHT: Mutex<Option<(async_channel::Sender<()>, async_channel::Receiver<()>)>> =
    Mutex::new(None);

/// Calls `method` of `interface` on `service`'s object at `path`, logging only
/// when it fails. Runs on zbus's own executor so calls made as an app quits
/// still complete once [`flush`] runs.
pub fn call(
    connection: &Connection,
    (service, path, interface): (&str, &str, &str),
    method: &str,
    body: impl Serialize + DynamicType + Send + Sync + 'static,
) {
    let in_flight = IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| async_channel::bounded(1))
        .0
        .clone();
    let bus = connection.clone();
    let names = [service, path, interface, method].map(str::to_owned);
    super::connection::spawn(async move {
        let [service, path, interface, method] = &names;
        let called = bus
            .call_method(
                Some(service.as_str()),
                path.as_str(),
                Some(interface.as_str()),
                method.as_str(),
                &body,
            )
            .await;
        if let Err(error) = called {
            tracing::warn!("{interface} {method} failed: {error}");
        }
        drop(in_flight);
    })
    .detach();
}

/// Waits for calls started with [`call`] or [`set_property`] to be answered,
/// before quitting.
pub fn flush() {
    let Some((sender, in_flight)) = IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return;
    };
    drop(sender);
    let answered = zbus::block_on(async {
        let (answered, waited) = (
            pin!(in_flight.recv()),
            pin!(async_io::Timer::after(FLUSH_WITHIN)),
        );
        matches!(
            futures_util::future::select(answered, waited).await,
            Either::Left(_)
        )
    });
    if !answered {
        tracing::warn!("calls on the bus were not answered before quitting");
    }
}

/// Sets the property `name` of `interface` on `service`'s object at `path`,
/// logging only when it fails.
pub fn set_property(
    connection: &Connection,
    (service, path, interface): (&str, &str, &str),
    name: &str,
    value: OwnedVariant,
) {
    call(
        connection,
        (service, path, PROPERTIES),
        "Set",
        (interface.to_owned(), name.to_owned(), value),
    );
}

/// An interface of a service's object, with its properties as last told:
/// none while the service is not there.
#[derive(Clone)]
pub struct Watched(Rc<WatchedState>);

struct WatchedState {
    connection: Connection,
    service: String,
    path: String,
    interface: String,
    properties: RefCell<Properties>,
    following: RefCell<Option<Task>>,
}

impl std::fmt::Debug for Watched {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shared = &self.0;
        write!(
            formatter,
            "{} {} {}",
            shared.service, shared.path, shared.interface
        )
    }
}

/// Watches `interface` of `service`'s object at `path`, keeping its cached
/// properties updated in the background; `changed` is called after each change
/// and as the service comes and goes. With `start`, the first read starts a
/// D-Bus-activatable service.
///
/// # Errors
/// When the properties cannot be followed.
pub async fn watch(
    connection: &Connection,
    (service, path, interface): (&str, &str, &str),
    start: bool,
    changed: impl Fn(&Watched) + 'static,
) -> zbus::Result<Watched> {
    let mut watched =
        Box::pin(watch_properties(connection, (service, path, interface), start).await?);
    let now = watched.next().await.unwrap_or_default();
    let shared = Rc::new(WatchedState {
        connection: connection.clone(),
        service: service.to_owned(),
        path: path.to_owned(),
        interface: interface.to_owned(),
        properties: RefCell::new(now),
        following: RefCell::default(),
    });
    let weak = Rc::downgrade(&shared);
    let following = Task::start(async move {
        while let Some(properties) = watched.next().await {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            shared.properties.replace(properties);
            changed(&Watched(shared));
        }
    });
    shared.following.replace(Some(following));
    Ok(Watched(shared))
}

impl Watched {
    /// The underlying D-Bus connection.
    #[must_use]
    pub fn connection(&self) -> &Connection {
        &self.0.connection
    }

    /// Whether the service behind this object is present on the bus.
    #[must_use]
    pub fn owned(&self) -> bool {
        !self.0.properties.borrow().is_empty()
    }

    /// Reads the cached property `name` as `T`.
    #[must_use]
    pub fn get<T: TryFrom<OwnedVariant>>(&self, name: &str) -> Option<T> {
        get(&self.0.properties.borrow(), name)
    }

    /// Takes `value` as the property `name`, read apart from the others.
    pub fn told(&self, name: &str, value: OwnedVariant) {
        self.0
            .properties
            .borrow_mut()
            .insert(name.to_owned(), value);
    }

    /// Calls `method` and waits for its answer.
    ///
    /// # Errors
    /// When the call fails or its answer does not match `R`.
    pub async fn ask<R: DeserializeOwned + Type>(
        &self,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> zbus::Result<R> {
        let shared = &self.0;
        shared
            .connection
            .call_method(
                Some(shared.service.as_str()),
                shared.path.as_str(),
                Some(shared.interface.as_str()),
                method,
                body,
            )
            .await?
            .body()
            .deserialize()
    }

    /// Reads the property `name` now, apart from the others.
    ///
    /// # Errors
    /// When the property cannot be read.
    pub async fn read(&self, name: &str) -> zbus::Result<OwnedVariant> {
        let shared = &self.0;
        let (value,): (OwnedVariant,) = shared
            .connection
            .call_method(
                Some(shared.service.as_str()),
                shared.path.as_str(),
                Some(PROPERTIES),
                "Get",
                &(shared.interface.as_str(), name),
            )
            .await?
            .body()
            .deserialize()?;
        Ok(value)
    }

    /// Calls `method`, logging only when it fails.
    pub fn call(&self, method: &str, body: impl Serialize + DynamicType + Send + Sync + 'static) {
        let shared = &self.0;
        call(
            &shared.connection,
            (&shared.service, &shared.path, &shared.interface),
            method,
            body,
        );
    }

    /// Sets property `name` to `value`, logging only when it fails.
    pub fn set_property(&self, name: &str, value: OwnedVariant) {
        let shared = &self.0;
        set_property(
            &shared.connection,
            (&shared.service, &shared.path, &shared.interface),
            name,
            value,
        );
    }
}

/// An object's properties by name, as `GetAll` gives them.
pub type Properties = HashMap<String, OwnedVariant>;

/// Desktop portal settings grouped by namespace, as `ReadAll` returns them.
pub type PortalSettings = HashMap<String, Properties>;

const PORTAL_DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";

/// Reads `namespaces` from `org.freedesktop.portal.Settings` over `read_on`
/// while subscribing to `SettingChanged` signals on `followed` first so no
/// change between subscription and reply is missed.
///
/// # Errors
/// When signal subscription, `ReadAll`, or reply deserialization fails.
pub async fn read_portal_settings(
    followed: &Connection,
    read_on: &Connection,
    namespaces: &[&str],
) -> zbus::Result<(PortalSettings, impl Stream<Item = Message> + Unpin + use<>)> {
    let mut changes = Box::pin(
        signals(
            followed,
            (Some(PORTAL_DESKTOP), PORTAL_PATH, PORTAL_SETTINGS),
            Some("SettingChanged"),
        )
        .await?,
    );
    let asked = (namespaces,);
    let read_all = read_on.call_method(
        Some(PORTAL_DESKTOP),
        PORTAL_PATH,
        Some(PORTAL_SETTINGS),
        "ReadAll",
        &asked,
    );
    let mut early = std::collections::VecDeque::new();
    let (settings,): (PortalSettings,) = draining(read_all, &mut changes, |change| {
        push_bounded_early(&mut early, change, super::connection::MAX_QUEUED_SIGNALS);
    })
    .await?
    .body()
    .deserialize()?;
    Ok((settings, futures_util::stream::iter(early).chain(changes)))
}

pub(super) fn push_bounded_early<T>(
    queue: &mut std::collections::VecDeque<T>,
    item: T,
    limit: usize,
) {
    if queue.len() >= limit {
        queue.pop_front();
    }
    queue.push_back(item);
}

/// Connects to the session bus and reads `namespaces` from
/// `org.freedesktop.portal.Settings` on a dedicated connection so unread
/// streams on the shared session connection cannot delay the reply, dropping
/// the temporary connection as soon as `ReadAll` returns.
///
/// # Errors
/// When connecting to the session bus or reading portal settings fails.
pub async fn session_portal_settings(
    namespaces: &[&str],
) -> zbus::Result<(PortalSettings, impl Stream<Item = Message> + Unpin + use<>)> {
    let followed = session().await?;
    let read_on = Connection::session().await?;
    read_portal_settings(&followed, &read_on, namespaces).await
}

/// `value` as a property holds it.
///
/// # Panics
/// Never: only a file descriptor cannot be owned, and properties built
/// here hold none.
pub fn owned<'a>(value: impl Into<Variant<'a>>) -> OwnedVariant {
    OwnedVariant::try_from(value.into()).expect("a value without a file descriptor is owned")
}

/// The property `key` of `properties` as `T`, if it is one.
pub fn get<T: TryFrom<OwnedVariant>>(properties: &Properties, key: &str) -> Option<T> {
    properties.get(key)?.try_clone().ok()?.try_into().ok()
}

/// `path` as a D-Bus object path, or `"/"` when `path` is not a valid object path.
pub fn object_path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path.to_owned())
        .unwrap_or_else(|_| ObjectPath::from_static_str_unchecked("/").into())
}

/// The object path `key` of `properties`, the root for none.
pub fn path_of(properties: &Properties, key: &str) -> String {
    get::<OwnedObjectPath>(properties, key).map_or_else(|| "/".to_owned(), |path| path.to_string())
}

/// The object paths `key` of `properties`.
pub fn paths_of(properties: &Properties, key: &str) -> Vec<String> {
    get::<Vec<OwnedObjectPath>>(properties, key)
        .unwrap_or_default()
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// The properties of `interface` of `service`'s object at `path`; none when
/// they cannot be read.
pub async fn properties(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
) -> Properties {
    properties_in(
        get_all(bus, service, path, interface).await,
        service,
        path,
        interface,
    )
}

/// Asks `service` for the properties of `interface` of its object at `path`.
///
/// # Errors
/// When it does not answer with them.
pub async fn get_all(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
) -> zbus::Result<Message> {
    bus.call_method(
        Some(service),
        path,
        Some(PROPERTIES),
        "GetAll",
        &(interface,),
    )
    .await
}

/// The properties `answer` to [`get_all`] holds; none when it holds none.
pub fn properties_in(
    answer: zbus::Result<Message>,
    service: &str,
    path: &str,
    interface: &str,
) -> Properties {
    let read = answer.and_then(|reply| reply.body().deserialize::<(Properties,)>());
    match read {
        Ok((properties,)) => properties,
        Err(error) => {
            tracing::debug!("{interface} of {service} at {path} is not read: {error}");
            Properties::new()
        }
    }
}
