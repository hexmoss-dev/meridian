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
    let active = properties_signal(SESSION, HashMap::from([("Active".to_owned(), owned(true))]));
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
