use std::{cell::RefCell, rc::Rc, time::Duration};

use futures_util::StreamExt;
use meridian_loop::bus::{self, Outbox, Return};
use meridian_toolkit::Sender;
use zbus::{Connection, MessageStream, zvariant};

use super::{
    Event,
    item::{Caller, key},
};
use crate::bar::Message;

pub(super) const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub(super) const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub(super) const ITEM: &str = "org.kde.StatusNotifierItem";
pub(super) const ITEM_PATH: &str = "/StatusNotifierItem";
const INTROSPECTION: &str = r#"<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem">
      <arg name="service" type="s" direction="in"/>
    </method>
    <method name="RegisterStatusNotifierHost">
      <arg name="service" type="s" direction="in"/>
    </method>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
    <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
    <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
    <signal name="StatusNotifierHostRegistered"/>
    <signal name="StatusNotifierHostUnregistered"/>
  </interface>
</node>"#;
const TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const MAX_ITEMS: usize = 64;
/// Caps tray icons per D-Bus sender so one app cannot occupy every slot in the
/// tray.
pub(super) const MAX_ITEMS_PER_SENDER: usize = 8;
/// Bounds tray registration arguments before bus-name or object-path parsing.
const MAX_ITEM_NAME_BYTES: usize = 512;

pub(super) struct Served {
    pub(super) connection: Connection,
    pub(super) outbox: Outbox,
    pub(super) dbus: zbus::fdo::DBusProxy<'static>,
}

/// Hands an icon's app the activation token before the click or menu event
/// that triggered it, so the app sees the token before handling the event.
pub(super) async fn send_token(
    connection: &Connection,
    service: &str,
    path: &str,
    token: Option<String>,
) {
    if let Some(token) = token {
        let _ = connection
            .call_method(
                Some(service),
                path,
                Some(ITEM),
                "ProvideXdgActivationToken",
                &(token,),
            )
            .await;
    }
}

pub(super) async fn serve(
    sender: &Sender<Message>,
    registered: &Rc<RefCell<Vec<(String, String)>>>,
    served: &Rc<RefCell<Option<Served>>>,
) -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()?
        .method_timeout(TIMEOUT)
        .build()
        .await?;
    // Read from now on, so that no app registering once the name is taken
    // is missed.
    let mut calls = MessageStream::from(&connection);
    // Ends once the tray lets go of the outbox.
    let (outbox, sending) = Outbox::sending(&connection);
    meridian_loop::spawn(sending);
    // Asked of the bus itself: the connection's own asking expects an
    // object server, and the calls here are read without one.
    let dbus = zbus::fdo::DBusProxy::new(&connection).await?;
    served.replace(Some(Served {
        connection: connection.clone(),
        outbox: outbox.clone(),
        dbus: dbus.clone(),
    }));
    #[expect(
        clippy::default_trait_access,
        reason = "zbus does not export the type of no flags"
    )]
    let reply = dbus
        .request_name(
            zbus::names::WellKnownName::try_from(WATCHER)?,
            // Queued while another tray has it, as it may leave.
            Default::default(),
        )
        .await?;
    if reply == zbus::fdo::RequestNameReply::InQueue {
        tracing::warn!("another tray has {WATCHER}; no tray icons are shown");
    } else {
        tell_tray_clear();
    }
    while let Some(call) = calls.next().await {
        let Ok(call) = call else {
            continue;
        };
        if call.message_type() == zbus::message::Type::MethodCall {
            let answer = watcher_answer(&call, &dbus, sender, registered).await;
            outbox.reply(&call, answer);
        }
    }
    Ok(())
}

async fn watcher_answer(
    call: &zbus::Message,
    dbus: &zbus::fdo::DBusProxy<'_>,
    sender: &Sender<Message>,
    registered: &Rc<RefCell<Vec<(String, String)>>>,
) -> Result<Return, bus::Refusal> {
    let header = call.header();
    let member = header.member().map_or("", |member| member.as_str());
    let interface = header.interface().map_or("", |name| name.as_str());
    let at_watcher = header
        .path()
        .is_some_and(|path| path.as_str() == WATCHER_PATH);
    if at_watcher && interface == bus::PROPERTIES {
        return watcher_property(call, member, &registered.borrow());
    }
    if let Some(answer) = bus::standard(call, WATCHER_PATH, INTROSPECTION) {
        return answer;
    }
    match member {
        "RegisterStatusNotifierItem" => register_item(call, dbus, sender, registered).await,
        "RegisterStatusNotifierHost" => Ok(Return::empty()),
        member => Err((bus::error::UNKNOWN_METHOD, format!("no method {member}"))),
    }
}

fn watcher_property(
    call: &zbus::Message,
    member: &str,
    registered: &[(String, String)],
) -> Result<Return, bus::Refusal> {
    let property = |name: &str| match name {
        "RegisteredStatusNotifierItems" => {
            let keys: Vec<String> = registered.iter().map(|(key, _)| key.clone()).collect();
            Some(zvariant::Value::from(keys))
        }
        "IsStatusNotifierHostRegistered" => Some(zvariant::Value::from(true)),
        "ProtocolVersion" => Some(zvariant::Value::from(0i32)),
        _ => None,
    };
    match member {
        "Get" => {
            let (_, name) = bus::args::<(String, String)>(call)?;
            property(&name)
                .map(|value| Return::with((value,)))
                .ok_or((bus::error::UNKNOWN_PROPERTY, format!("no property {name}")))
        }
        "GetAll" => Ok(Return::with((std::collections::HashMap::from(
            [
                "RegisteredStatusNotifierItems",
                "IsStatusNotifierHostRegistered",
                "ProtocolVersion",
            ]
            .map(|name| (name, property(name).expect("a property of the watcher"))),
        ),))),
        _ => Err((
            bus::error::ACCESS_DENIED,
            "the watcher's properties are read only".to_owned(),
        )),
    }
}

async fn register_item(
    call: &zbus::Message,
    dbus: &zbus::fdo::DBusProxy<'_>,
    sender: &Sender<Message>,
    registered: &Rc<RefCell<Vec<(String, String)>>>,
) -> Result<Return, bus::Refusal> {
    let (item,) = bus::args::<(String,)>(call)?;
    let header = call.header();
    let caller = header.sender().map_or("", |caller| caller.as_str());
    let (service, _) = parse_item(caller, &item)?;
    let refused = refusal(&registered.borrow(), caller, &item);
    if let Some(refused) = refused {
        return Err(refused);
    }
    if !item.starts_with('/') && item != caller {
        verify_item_owner(dbus, caller, &service).await?;
    }
    reserve_registration(&mut registered.borrow_mut(), caller, &item)?;
    sender.send(Message::Tray(Event::Registered(caller.to_owned(), item)));
    Ok(Return::empty())
}

pub(super) fn parse_item(caller: &str, item: &str) -> Result<(String, String), bus::Refusal> {
    if caller.is_empty() || zbus::names::UniqueName::try_from(caller).is_err() {
        return Err((
            bus::error::ACCESS_DENIED,
            "missing or invalid bus sender".to_owned(),
        ));
    }
    if item.is_empty() || item.len() > MAX_ITEM_NAME_BYTES {
        return Err((
            bus::error::INVALID_ARGS,
            "invalid status notifier item".to_owned(),
        ));
    }
    if item.starts_with('/') {
        zvariant::ObjectPath::try_from(item).map_err(|_| {
            (
                bus::error::INVALID_ARGS,
                "invalid status notifier object path".to_owned(),
            )
        })?;
        Ok((caller.to_owned(), item.to_owned()))
    } else {
        zbus::names::BusName::try_from(item).map_err(|_| {
            (
                bus::error::INVALID_ARGS,
                "invalid status notifier bus name".to_owned(),
            )
        })?;
        Ok((item.to_owned(), ITEM_PATH.to_owned()))
    }
}

pub(super) fn refusal(
    registered: &[(String, String)],
    caller: &str,
    item: &str,
) -> Option<bus::Refusal> {
    let (service, path) = match parse_item(caller, item) {
        Ok(parsed) => parsed,
        Err(refused) => return Some(refused),
    };
    let key = key(&service, &path);
    if registered.iter().any(|(existing, _)| existing == &key) {
        return None;
    }
    if registered.len() >= MAX_ITEMS {
        return Some((
            bus::error::FAILED,
            format!("the tray holds {MAX_ITEMS} icons already"),
        ));
    }
    if registered
        .iter()
        .filter(|(_, owner)| owner == caller)
        .count()
        >= MAX_ITEMS_PER_SENDER
    {
        return Some((
            bus::error::LIMITS_EXCEEDED,
            format!("one sender may register at most {MAX_ITEMS_PER_SENDER} tray icons"),
        ));
    }
    None
}

pub(super) fn reserve_registration(
    registered: &mut Vec<(String, String)>,
    caller: &str,
    item: &str,
) -> Result<String, bus::Refusal> {
    let (service, path) = parse_item(caller, item)?;
    if let Some(refused) = refusal(registered, caller, item) {
        return Err(refused);
    }
    let key = key(&service, &path);
    if !registered.iter().any(|(existing, _)| existing == &key) {
        registered.push((key.clone(), caller.to_owned()));
    }
    Ok(key)
}

pub(super) fn item_owner_matches(
    caller: &str,
    owner: Option<&str>,
    caller_pid: Option<u32>,
    owner_pid: Option<u32>,
) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    if owner == caller {
        return true;
    }
    matches!((caller_pid, owner_pid), (Some(caller), Some(owner)) if caller == owner)
}

async fn connection_pid(dbus: &zbus::fdo::DBusProxy<'_>, name: &str) -> Option<u32> {
    let bus_name = zbus::names::BusName::try_from(name).ok()?;
    dbus.get_connection_unix_process_id(bus_name).await.ok()
}

async fn verify_item_owner(
    dbus: &zbus::fdo::DBusProxy<'_>,
    caller: &str,
    service: &str,
) -> Result<(), bus::Refusal> {
    if service == caller {
        return Ok(());
    }
    let owner = if service.starts_with(':') {
        Some(service.to_owned())
    } else {
        let Ok(name) = zbus::names::BusName::try_from(service) else {
            return Err((
                bus::error::INVALID_ARGS,
                "invalid status notifier bus name".to_owned(),
            ));
        };
        dbus.get_name_owner(name)
            .await
            .ok()
            .map(|unique| unique.as_str().to_owned())
    };
    if item_owner_matches(caller, owner.as_deref(), None, None) {
        return Ok(());
    }
    let (caller_pid, owner_pid) = match owner.as_deref() {
        Some(owner) => (
            connection_pid(dbus, caller).await,
            connection_pid(dbus, owner).await,
        ),
        None => (None, None),
    };
    if item_owner_matches(caller, owner.as_deref(), caller_pid, owner_pid) {
        Ok(())
    } else {
        Err((
            bus::error::ACCESS_DENIED,
            format!("{caller} does not own {service}"),
        ))
    }
}

pub(super) async fn follow_item(
    connection: &Connection,
    (service, path): (String, String),
    sender: &Sender<Message>,
    key: &str,
) {
    enum ItemEvent {
        Owner(Option<String>),
        Said(zbus::Message),
    }
    // The app can say as much as it likes while who owns its name is asked;
    // the icon is read again if it said anything then.
    let mut missed = false;
    let followed = async {
        let mut said = Box::pin(
            bus::signals_of(connection, &service)
                .await?
                .map(ItemEvent::Said),
        );
        let owners = bus::draining(bus::owners(connection, &service), &mut said, |_| {
            missed = true;
        });
        let owners = owners.await?.map(ItemEvent::Owner);
        zbus::Result::Ok(futures_util::stream::select(owners, said))
    };
    let Ok(told) = followed.await else {
        return;
    };
    if missed {
        sender.send(Message::Tray(Event::Changed(key.to_owned())));
    }
    let mut last_owner: Option<String> = None;
    let mut told = std::pin::pin!(told);
    while let Some(told) = told.next().await {
        match told {
            ItemEvent::Owner(None) => return,
            ItemEvent::Owner(Some(owner)) => {
                if last_owner.as_deref() != Some(owner.as_str()) {
                    last_owner = Some(owner.clone());
                    sender.send(Message::Tray(Event::OwnerChanged(key.to_owned(), owner)));
                }
            }
            ItemEvent::Said(signal) => {
                let header = signal.header();
                let news = header.path().is_some_and(|said| said.as_str() == path)
                    && header
                        .interface()
                        .is_some_and(|interface| interface.as_str() == ITEM)
                    && header
                        .member()
                        .is_some_and(|member| member.as_str().starts_with("New"));
                if news {
                    sender.send(Message::Tray(Event::Changed(key.to_owned())));
                }
            }
        }
    }
}

pub(super) async fn caller_of(proxy: &zbus::fdo::DBusProxy<'_>, service: &str) -> Caller {
    let denied = Caller {
        pid: None,
        app: None,
        scope: None,
        allow_host_paths: false,
    };
    let Ok(name) = zbus::names::BusName::try_from(service) else {
        return denied;
    };
    let Ok(pid) = proxy.get_connection_unix_process_id(name).await else {
        return denied;
    };
    meridian_loop::off_thread(move || Caller {
        pid: Some(pid),
        app: crate::apps::app_of(pid),
        scope: meridian_desktop::access::scope_unit(pid),
        allow_host_paths: !meridian_desktop::access::sandboxed(pid),
    })
    .await
    .unwrap_or(denied)
}

fn tell_compositor(words: &[&str]) {
    if std::env::var_os("MERIDIAN_SOCKET").is_some() {
        meridian_control::tell_words(words);
    }
}

pub(super) fn tell_tray_add(key: &str, caller: &Caller) {
    let pid = caller.pid.unwrap_or(0).to_string();
    let app = caller
        .app
        .as_deref()
        .filter(|app| !app.is_empty())
        .unwrap_or("-");
    let scope = caller
        .scope
        .as_deref()
        .filter(|scope| !scope.is_empty())
        .unwrap_or("-");
    tell_compositor(&["tray-item", "add", key, &pid, app, scope]);
}

pub(super) fn tell_tray_remove(key: &str) {
    tell_compositor(&["tray-item", "remove", key]);
}

fn tell_tray_clear() {
    tell_compositor(&["tray-item", "clear"]);
}
