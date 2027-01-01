//! Objects on the bus. zbus serves their interfaces on a thread of its own,
//! while what they stand for lives on the loop's thread: a call is handed
//! over to that thread and answered from there, and what changes there goes
//! out in the order it changed.

mod connection;
mod proxy;
mod watch;

#[cfg(test)]
use std::collections::HashMap;

use serde::{Serialize, de::DeserializeOwned};
use zbus::{
    Connection, DynamicType, Type, fdo,
    message::{self, Header, Message},
};
#[cfg(test)]
use zbus::{OwnedVariant, Variant};

pub use self::{
    connection::{
        Answer, BackgroundTask, Calls, Cut, Outbox, draining, owners, presence, session, spawn,
        system, when_gone,
    },
    proxy::{
        PortalSettings, Properties, Watched, ask_authorized, call, caller_pid, flush, get, get_all,
        object_path, owned, path_of, paths_of, properties, properties_in, read_portal_settings,
        session_portal_settings, set_property, watch,
    },
    watch::{
        Objects, SignalEvent, signals, signals_of, signals_with_overflow,
        watch_activatable_properties, watch_objects, watch_properties,
    },
};

#[cfg(test)]
use self::{
    connection::Drained,
    watch::{WatchStep, merged, step_presence, step_presence_retained, step_signal},
};

/// The D-Bus errors an object answers with.
pub mod error {
    pub const FAILED: &str = "org.freedesktop.DBus.Error.Failed";
    pub const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
    pub const ACCESS_DENIED: &str = "org.freedesktop.DBus.Error.AccessDenied";
    pub const LIMITS_EXCEEDED: &str = "org.freedesktop.DBus.Error.LimitsExceeded";
    pub const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
    pub const UNKNOWN_INTERFACE: &str = "org.freedesktop.DBus.Error.UnknownInterface";
    pub const UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";
    pub const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";
}

pub const PEER: &str = "org.freedesktop.DBus.Peer";
pub const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// Why a call is refused: the D-Bus error's name, and its message.
pub type Refusal = (&'static str, String);

/// What a call is answered with, made into the reply as it is sent.
pub struct Return(Box<dyn FnOnce(message::Builder<'_>) -> zbus::Result<Message>>);

impl Return {
    pub fn empty() -> Self {
        Self::with(())
    }

    pub fn with<B: Serialize + DynamicType + 'static>(body: B) -> Self {
        Self(Box::new(move |builder| builder.build(&body)))
    }
}

/// The arguments of `call`, as `T`.
///
/// # Errors
/// `InvalidArgs` when they are not.
pub fn args<T: DeserializeOwned + Type>(call: &Message) -> Result<T, Refusal> {
    let body = call.body();
    body.deserialize::<T>().map_err(|_| {
        (
            error::INVALID_ARGS,
            format!("{} is not {}", body.signature(), T::SIGNATURE),
        )
    })
}

/// Whether `interface` in `introspection` has `method`.
///
/// # Errors
/// `UnknownInterface` or `UnknownMethod` when it does not.
pub fn has_method(introspection: &str, interface: &str, method: &str) -> Result<(), Refusal> {
    let start = format!("<interface name=\"{interface}\">");
    let Some((_, rest)) = introspection.split_once(&start) else {
        return Err((
            error::UNKNOWN_INTERFACE,
            format!("no interface {interface}"),
        ));
    };
    let described = rest
        .split_once("</interface>")
        .map_or(rest, |(described, _)| described);
    if described.contains(&format!("<method name=\"{method}\"")) {
        Ok(())
    } else {
        Err((
            error::UNKNOWN_METHOD,
            format!("no method {interface}.{method}"),
        ))
    }
}

/// How `path` introspects on a bus where one object is served, at
/// `served`, as `introspection`: the object itself, or the node leading
/// to it.
pub fn introspect(path: &str, served: &str, introspection: &str) -> String {
    if path == served {
        return introspection.to_owned();
    }
    let below = if path == "/" {
        Some(served.trim_start_matches('/'))
    } else {
        served
            .strip_prefix(path)
            .and_then(|rest| rest.strip_prefix('/'))
    };
    match below.and_then(|below| below.split('/').next()) {
        Some(child) => format!("<node><node name=\"{child}\"/></node>"),
        None => "<node/>".to_owned(),
    }
}

/// The answer to `call` made to a connection serving the one object at
/// `served`, described by `introspection`, when it is not one of the
/// object's own methods: the standard interfaces, other paths, methods it
/// does not have. None for a method of its own, with its interface.
pub fn standard(
    call: &Message,
    served: &str,
    introspection: &str,
) -> Option<Result<Return, Refusal>> {
    let header = call.header();
    let (path, member) = (header.path()?.as_str(), header.member()?.as_str());
    let interface = header.interface().map_or("", |name| name.as_str());
    Some(match interface {
        PEER => peer(member),
        INTROSPECTABLE if member == "Introspect" => {
            Ok(Return::with((introspect(path, served, introspection),)))
        }
        _ if path != served => Err((error::UNKNOWN_OBJECT, format!("no object {path}"))),
        interface => match has_method(introspection, interface, member) {
            Ok(()) => return None,
            Err(unknown) => Err(unknown),
        },
    })
}

/// The standard interface every peer answers.
///
/// # Errors
/// `UnknownMethod` for what it does not have.
pub fn peer(member: &str) -> Result<Return, Refusal> {
    match member {
        "Ping" => Ok(Return::empty()),
        "GetMachineId" => machine_id()
            .map(|id| Return::with((id,)))
            .ok_or_else(|| (error::FAILED, "no machine id".to_owned())),
        member => Err((error::UNKNOWN_METHOD, format!("no method {member}"))),
    }
}

/// `text` for a notification's body, which the server may read as
/// markup: escaped, so that it shows as written.
pub fn markup_escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' => escaped.push_str("&#39;"),
            '"' => escaped.push_str("&quot;"),
            character => escaped.push(character),
        }
    }
    escaped
}

/// What `message` carries, as `T`.
pub fn body<T: DeserializeOwned + Type>(message: &Message) -> Option<T> {
    message.body().deserialize().ok()
}

/// The D-Bus error name of a remote error reply, covering both
/// [`zbus::Error::MethodError`] and [`zbus::Error::FDO`].
#[must_use]
pub fn error_name(error: &zbus::Error) -> Option<zbus::names::ErrorName<'_>> {
    match error {
        zbus::Error::MethodError(name, ..) => Some(name.as_ref()),
        zbus::Error::FDO(fdo) => Some(zbus::DBusError::name(fdo.as_ref())),
        _ => None,
    }
}

/// The detail message of a remote D-Bus error reply, covering both
/// [`zbus::Error::MethodError`] and [`zbus::Error::FDO`].
#[must_use]
pub fn error_message(error: &zbus::Error) -> Option<&str> {
    match error {
        zbus::Error::MethodError(_, message, _) => message.as_deref(),
        zbus::Error::FDO(fdo) => zbus::DBusError::description(fdo.as_ref()),
        _ => None,
    }
}

/// Checks that the D-Bus caller identified by `header` is not sandboxed,
/// running `is_sandboxed` off the main loop and failing closed on error.
///
/// # Errors
/// `AccessDenied` when the caller's process ID cannot be resolved or
/// `is_sandboxed` reports true.
pub async fn require_unsandboxed(
    connection: &Connection,
    header: &Header<'_>,
    is_sandboxed: fn(u32) -> bool,
) -> fdo::Result<()> {
    let pid = caller_pid(connection, header).await?;
    let sandboxed = crate::off_thread(move || is_sandboxed(pid))
        .await
        .unwrap_or(true);
    if sandboxed {
        return Err(fdo::Error::AccessDenied(
            "sandboxed callers are not permitted".to_owned(),
        ));
    }
    Ok(())
}

/// Whether `error` indicates the user dismissed a polkit authentication prompt.
#[must_use]
pub fn is_polkit_dismissed(error: &zbus::Error) -> bool {
    let Some(name) = error_name(error) else {
        return false;
    };
    if name.as_str().ends_with("NotAuthorizedDismissed") {
        return true;
    }
    error_message(error).is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("dismissed") || lower.contains("canceled") || lower.contains("cancelled")
    })
}

/// The machine's D-Bus id, as the Peer interface every object answers
/// tells it.
pub fn machine_id() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|file| std::fs::read_to_string(file).ok())
        .map(|id| id.trim().to_owned())
}

#[cfg(test)]
mod tests;
