//! `systemd-logind` session lookup and activity watching.

use futures_util::{Stream, StreamExt};
use meridian_loop::bus::{self, Properties};
use zbus::{
    Connection, Message,
    zvariant::{OwnedObjectPath, OwnedValue},
};

pub const SERVICE: &str = "org.freedesktop.login1";
pub const PATH: &str = "/org/freedesktop/login1";
pub const MANAGER: &str = "org.freedesktop.login1.Manager";
pub const SESSION: &str = "org.freedesktop.login1.Session";
pub const SELF_SESSION: &str = "/org/freedesktop/login1/session/auto";

/// Resolves the caller's session object path through `GetSession("auto")`.
///
/// # Errors
/// Returns the D-Bus error when logind is unavailable or has no session for the caller.
pub async fn session_path(bus: &Connection) -> zbus::Result<OwnedObjectPath> {
    bus.call_method(Some(SERVICE), PATH, Some(MANAGER), "GetSession", &("auto",))
        .await?
        .body()
        .deserialize()
}

/// Resolves the caller's logind session ID (`org.freedesktop.login1.Session.Id`).
///
/// # Errors
/// Returns a D-Bus error when the session path or `Id` property cannot be read.
pub async fn session_id(bus: &Connection) -> zbus::Result<String> {
    let path = session_path(bus).await?;
    let value: OwnedValue = bus
        .call_method(
            Some(SERVICE),
            path.as_str(),
            Some(bus::PROPERTIES),
            "Get",
            &(SESSION, "Id"),
        )
        .await?
        .body()
        .deserialize()?;
    parse_session_id(value)
}

fn parse_session_id(value: OwnedValue) -> zbus::Result<String> {
    let id = String::try_from(value)
        .map_err(|_| zbus::Error::Failure("login1 session Id is not a string".to_owned()))?;
    if id.is_empty() {
        return Err(zbus::Error::Failure(
            "login1 session Id is empty".to_owned(),
        ));
    }
    Ok(id)
}

/// Extracts the `Active` boolean from a `PropertiesChanged` signal on
/// `org.freedesktop.login1.Session`.
pub fn active_from_signal(signal: &Message) -> Option<bool> {
    let (interface, changed, _) = bus::body::<(String, Properties, Vec<String>)>(signal)?;
    (interface == SESSION)
        .then(|| bus::get::<bool>(&changed, "Active"))
        .flatten()
}

/// Watches `Active` property changes for the logind session at `session_path`.
///
/// # Errors
/// Returns a D-Bus error when the `PropertiesChanged` signal stream cannot be subscribed.
pub async fn watch_active(
    bus: &Connection,
    session_path: &str,
) -> zbus::Result<impl Stream<Item = bool> + use<>> {
    let changes = bus::signals(
        bus,
        (Some(SERVICE), session_path, bus::PROPERTIES),
        Some("PropertiesChanged"),
    )
    .await?;
    Ok(changes.filter_map(|signal| std::future::ready(active_from_signal(&signal))))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use meridian_loop::bus::{self, Properties, owned};
    use zbus::Message;

    use super::{MANAGER, SESSION, active_from_signal, parse_session_id};

    #[test]
    fn empty_or_non_string_session_id_is_rejected() {
        assert!(parse_session_id(owned(String::new())).is_err());
        assert!(parse_session_id(owned(42u32)).is_err());
        assert_eq!(
            parse_session_id(owned("c7".to_owned())).expect("valid session id"),
            "c7"
        );
    }

    fn properties_signal(interface: &str, props: Properties) -> Message {
        let invalidated: Vec<String> = Vec::new();
        Message::signal(
            "/org/freedesktop/login1/session/_31",
            bus::PROPERTIES,
            "PropertiesChanged",
        )
        .expect("valid signal")
        .build(&(interface, props, invalidated))
        .expect("valid body")
    }

    #[test]
    fn active_from_signal_reads_session_active_changes_only() {
        let active =
            properties_signal(SESSION, HashMap::from([("Active".to_owned(), owned(true))]));
        assert_eq!(active_from_signal(&active), Some(true));

        let inactive = properties_signal(
            SESSION,
            HashMap::from([("Active".to_owned(), owned(false))]),
        );
        assert_eq!(active_from_signal(&inactive), Some(false));

        let other_prop = properties_signal(
            SESSION,
            HashMap::from([("LockedHint".to_owned(), owned(true))]),
        );
        assert_eq!(active_from_signal(&other_prop), None);

        let other_interface =
            properties_signal(MANAGER, HashMap::from([("Active".to_owned(), owned(true))]));
        assert_eq!(active_from_signal(&other_interface), None);
    }
}
