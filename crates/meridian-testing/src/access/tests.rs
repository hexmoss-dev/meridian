use super::*;
use crate::{Reply, Service, value};

#[test]
#[should_panic(expected = "org.a11y.atspi.Registry has no owner on the accessibility bus")]
fn connect_fails_fast_when_registry_has_no_owner() {
    let dir = tempfile::tempdir().expect("temp dir");
    let session_bus = Bus::start(&dir.path().join("session"));
    let a11y_bus = Bus::start_typed(&dir.path().join("a11y"), "accessibility");
    let address = a11y_bus.address().to_owned();
    let _service = Service::builder(BUS)
        .object(
            BUS_PATH,
            "<node><interface name='org.a11y.Bus'>\
             <method name='GetAddress'><arg type='s' direction='out'/></method>\
             </interface></node>",
            move |_| Ok(Reply::with((address.clone(),))),
        )
        .properties(
            BUS_PATH,
            "<node><interface name='org.a11y.Status'>\
             <property name='IsEnabled' type='b' access='readwrite'/>\
             </interface></node>",
            [("IsEnabled", value(false))],
        )
        .start(session_bus.address());
    let _access = Access::connect(&session_bus);
}
