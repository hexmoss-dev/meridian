use std::io::{Read, Write};

use zbus::OwnedFd;

use super::*;
use crate::{Bus, wait_until};

const NAME: &str = "org.hexmoss.meridian.Test";
const PATH: &str = "/org/hexmoss/meridian/Test";
const XML: &str = "<node><interface name='org.hexmoss.meridian.Test'>\
                   <method name='Echo'><arg type='s' direction='in'/><arg type='s' direction='out'/></method>\
                   <method name='Pipe'><arg type='h' direction='out'/></method>\
                   <method name='Fail'/>\
                   <property name='Shown' type='b' access='readwrite'/>\
                   </interface></node>";
const EXTRA_XML: &str = r#"<node><interface name="org.hexmoss.meridian.Extra">
                   <method name="PingExtra"/>
                   <property name="Count" type="u" access="read"/>
                   </interface></node>"#;

#[test]
fn a_change_once_the_bus_is_gone_is_kept_and_told_to_no_one() {
    let directory = tempfile::tempdir().expect("a directory for the bus");
    let bus = Bus::start(directory.path());
    let service = Service::builder(NAME)
        .properties(PATH, XML, [("Shown", value(false))])
        .start(bus.address());
    drop(bus);
    wait_until("the service's connection to close", || {
        service.connection().is_closed()
    });
    let properties = service.properties(PATH);
    properties.set("Shown", value(true));
    assert_eq!(properties.get("Shown"), Some(value(true)));
}

#[test]
fn multi_interface_introspect_properties_and_signals() {
    let directory = tempfile::tempdir().expect("temp dir");
    let bus = Bus::start(directory.path());
    let service = Service::builder(NAME)
        .properties(PATH, XML, [("Shown", value(false))])
        .object_with_properties(PATH, EXTRA_XML, [("Count", value(7u32))], |_, _| {
            Ok(Reply::empty())
        })
        .start(bus.address());
    let client = bus.connect();
    assert!(bus.has_owner(&client, NAME));

    let root_xml: String = zbus::block_on(client.call_method(
        Some(NAME),
        "/",
        Some(INTROSPECTABLE),
        "Introspect",
        &(),
    ))
    .expect("introspect root")
    .body()
    .deserialize()
    .expect("root xml");
    assert!(root_xml.contains("<node name=\"org\"/>"), "{root_xml}");

    let obj_xml: String = zbus::block_on(client.call_method(
        Some(NAME),
        PATH,
        Some(INTROSPECTABLE),
        "Introspect",
        &(),
    ))
    .expect("introspect object")
    .body()
    .deserialize()
    .expect("object xml");
    assert!(obj_xml.contains("org.hexmoss.meridian.Test"), "{obj_xml}");
    assert!(obj_xml.contains("org.hexmoss.meridian.Extra"), "{obj_xml}");

    let all: HashMap<String, OwnedVariant> =
        zbus::block_on(client.call_method(Some(NAME), PATH, Some(PROPERTIES), "GetAll", &(NAME,)))
            .expect("GetAll")
            .body()
            .deserialize()
            .expect("props");
    assert_eq!(all.get("Shown"), Some(&value(false)));

    let count: OwnedVariant = zbus::block_on(client.call_method(
        Some(NAME),
        PATH,
        Some(PROPERTIES),
        "Get",
        &("org.hexmoss.meridian.Extra", "Count"),
    ))
    .expect("Get Count")
    .body()
    .deserialize()
    .expect("count value");
    assert_eq!(u32::try_from(count), Ok(7));

    let rule = zbus::MatchRule::builder()
        .msg_type(message::Type::Signal)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .build()
        .expect("rule");
    let mut signals =
        zbus::block_on(MessageStream::for_match_rule(rule, &client, None)).expect("rule");

    zbus::block_on(client.call_method(
        Some(NAME),
        PATH,
        Some(PROPERTIES),
        "Set",
        &(NAME, "Shown", Variant::from(true)),
    ))
    .expect("Set Shown");
    assert_eq!(service.properties(PATH).get_as::<bool>("Shown"), Some(true));
    let set_calls = service.calls_to("Set");
    assert_eq!(set_calls.len(), 1);
    let (name, set_val): (String, OwnedVariant) = set_calls[0].args();
    assert_eq!(name, "Shown");
    assert_eq!(bool::try_from(set_val), Ok(true));

    let signal = zbus::block_on(signals.next())
        .expect("signal")
        .expect("valid signal");
    let (iface, changed, invalidated): (String, HashMap<String, OwnedVariant>, Vec<String>) =
        signal.body().deserialize().expect("PropertiesChanged body");
    assert_eq!(iface, NAME);
    assert_eq!(changed.get("Shown"), Some(&value(true)));
    assert_eq!(invalidated, [""; 0]);
}

#[test]
fn methods_reply_with_values_fds_and_errors() {
    let directory = tempfile::tempdir().expect("temp dir");
    let bus = Bus::start(directory.path());
    let service = Service::builder(NAME)
        .object(PATH, XML, |call| match call.method.as_str() {
            "Echo" => {
                let text: String = call.args();
                Ok(Reply::with((format!("heard:{text}"),)))
            }
            "Pipe" => {
                let (reader, writer) = rustix::pipe::pipe().expect("pipe");
                let mut file = std::fs::File::from(writer);
                file.write_all(b"fd-ok").expect("write pipe");
                Ok(Reply::with((OwnedFd::from(reader),)))
            }
            "Fail" => Err((
                "org.hexmoss.meridian.Error.Refused".to_owned(),
                "nope".to_owned(),
            )),
            _ => Ok(Reply::empty()),
        })
        .start(bus.address());
    let client = bus.connect();

    zbus::block_on(client.call_method(Some(NAME), PATH, Some(PEER), "Ping", &()))
        .expect("Peer.Ping");

    let echoed: String =
        zbus::block_on(client.call_method(Some(NAME), PATH, Some(NAME), "Echo", &("hi",)))
            .expect("Echo")
            .body()
            .deserialize()
            .expect("echoed");
    assert_eq!(echoed, "heard:hi");

    let fd: OwnedFd = zbus::block_on(client.call_method(Some(NAME), PATH, Some(NAME), "Pipe", &()))
        .expect("Pipe")
        .body()
        .deserialize()
        .expect("fd reply");
    let mut received = String::new();
    std::fs::File::from(std::os::fd::OwnedFd::from(fd))
        .read_to_string(&mut received)
        .expect("read pipe");
    assert_eq!(received, "fd-ok");

    let err = zbus::block_on(client.call_method(Some(NAME), PATH, Some(NAME), "Fail", &()))
        .expect_err("Fail errors");
    assert!(
        err.to_string()
            .contains("org.hexmoss.meridian.Error.Refused"),
        "{err}"
    );

    let unknown = zbus::block_on(client.call_method(Some(NAME), PATH, Some(NAME), "Missing", &()))
        .expect_err("Missing errors");
    assert!(
        unknown.to_string().contains(error::UNKNOWN_METHOD),
        "{unknown}"
    );

    let cloned_conn = service.connection().clone();
    assert!(bus.has_owner(&cloned_conn, NAME));
    drop(service);
    assert!(cloned_conn.is_closed());
}

#[test]
fn setting_unchanged_property_skips_properties_changed() {
    let directory = tempfile::tempdir().expect("temp dir");
    let bus = Bus::start(directory.path());
    let service = Service::builder(NAME)
        .properties(PATH, XML, [("Shown", value(false))])
        .start(bus.address());
    let client = bus.connect();

    let rule = zbus::MatchRule::builder()
        .msg_type(message::Type::Signal)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .build()
        .expect("rule");
    let mut signals =
        zbus::block_on(MessageStream::for_match_rule(rule, &client, None)).expect("rule");

    for val in [true, true, false] {
        zbus::block_on(client.call_method(
            Some(NAME),
            PATH,
            Some(PROPERTIES),
            "Set",
            &(NAME, "Shown", Variant::from(val)),
        ))
        .expect("Set Shown");
    }
    assert_eq!(service.calls_to("Set").len(), 3);

    let first = zbus::block_on(signals.next())
        .expect("first signal")
        .expect("valid signal");
    let (_, changed, _): (String, HashMap<String, OwnedVariant>, Vec<String>) =
        first.body().deserialize().expect("first body");
    assert_eq!(changed.get("Shown"), Some(&value(true)));

    let second = zbus::block_on(signals.next())
        .expect("second signal")
        .expect("valid signal");
    let (_, changed, _): (String, HashMap<String, OwnedVariant>, Vec<String>) =
        second.body().deserialize().expect("second body");
    assert_eq!(changed.get("Shown"), Some(&value(false)));
}
