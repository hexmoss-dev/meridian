use super::*;

fn pod(bytes: &[u8]) -> &Pod {
    Pod::from_bytes(bytes).expect("a pod")
}

#[test]
fn a_format_says_how_its_modifiers_are_to_be_settled() {
    let size = (64, 48);
    let shared = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[], None);
    assert_eq!(modifiers(pod(&shared)), Modifiers::None);
    let settled = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[7], Some(1));
    assert_eq!(modifiers(pod(&settled)), Modifiers::Fixed(7));
    let open = format(sys::SPA_VIDEO_FORMAT_BGRx, size, &[7, 0], Some(1));
    assert_eq!(modifiers(pod(&open)), Modifiers::Choose(vec![7, 0]));
}

#[test]
fn a_peer_that_negotiates_devices_is_known_by_its_capabilities() {
    let peers = |dict: Option<Vec<u8>>| {
        let value = dict
            .and_then(|bytes| parse(pod(&bytes)))
            .unwrap_or(Value::None);
        serialize(&Value::Object(Object {
            type_: sys::SPA_TYPE_OBJECT_PeerParam,
            id: sys::SPA_PARAM_PeerCapability,
            properties: vec![Property::new(3, value)],
        }))
    };
    assert!(negotiates_devices(pod(&peers(Some(capability(Some(42)))))));
    assert!(!negotiates_devices(pod(&peers(None))));
}
