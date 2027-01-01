use std::time::Duration;

use pipewire::spa::{
    pod::{Object, Pod, Property, Value, serialize::PodSerializer},
    sys as spa_sys,
    utils::Fraction,
};

use super::{
    CapabilityAction, ChosenFormat, checked_shm_layout, parse_chosen_format, update_peer_capability,
};
use crate::params;

fn format_pod(properties: Vec<Property>) -> Vec<u8> {
    PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(Object {
            type_: spa_sys::SPA_TYPE_OBJECT_Format,
            id: spa_sys::SPA_PARAM_Format,
            properties,
        }),
    )
    .map(|(written, _)| written.into_inner())
    .expect("format pod serializes")
}

#[test]
fn checked_shm_layout_rejects_non_positive_and_overflow() {
    assert_eq!(checked_shm_layout(0, 100), None);
    assert_eq!(checked_shm_layout(100, -1), None);
    assert_eq!(checked_shm_layout(i32::MAX, 1), None);
    assert_eq!(checked_shm_layout(65536, 65536), None);
    assert_eq!(checked_shm_layout(1920, 1080), Some((7680, 8_294_400)));
}

#[test]
fn peer_capability_reannounces_when_device_negotiation_flips() {
    let mut known = false;
    let mut negotiates = false;

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::AnnounceAndActivate
    );
    assert!(known);
    assert!(negotiates);

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::None
    );

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, false),
        CapabilityAction::Announce
    );
    assert!(!negotiates);

    assert_eq!(
        update_peer_capability(&mut known, &mut negotiates, true),
        CapabilityAction::Announce
    );
    assert!(negotiates);
}

#[test]
fn parse_chosen_format_gates_on_capabilities_modifier_fixation_and_rate() {
    let unfixated = params::format(spa_sys::SPA_VIDEO_FORMAT_BGRx, (640, 480), &[7, 0], Some(1));
    let unfixated_pod = Pod::from_bytes(&unfixated).expect("valid pod");
    assert_eq!(
        parse_chosen_format(false, unfixated_pod),
        ChosenFormat::Ignore
    );
    assert_eq!(
        parse_chosen_format(true, unfixated_pod),
        ChosenFormat::ChooseModifier(vec![7, 0])
    );

    let settled_30 = format_pod(vec![
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 30, denom: 1 }),
        ),
    ]);
    assert_eq!(
        parse_chosen_format(true, Pod::from_bytes(&settled_30).expect("valid pod")),
        ChosenFormat::Settled {
            modifier: None,
            frame_interval: Some(Duration::from_nanos(33_333_334)),
        }
    );

    let settled_variable = format_pod(vec![
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 0, denom: 1 }),
        ),
        Property::new(spa_sys::SPA_FORMAT_VIDEO_modifier, Value::Long(0)),
    ]);
    assert_eq!(
        parse_chosen_format(true, Pod::from_bytes(&settled_variable).expect("valid pod")),
        ChosenFormat::Settled {
            modifier: Some(0),
            frame_interval: None,
        }
    );

    let settled_fixed_rate = format_pod(vec![
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(Fraction { num: 25, denom: 1 }),
        ),
        Property::new(
            spa_sys::SPA_FORMAT_VIDEO_maxFramerate,
            Value::Fraction(Fraction { num: 60, denom: 1 }),
        ),
    ]);
    assert_eq!(
        parse_chosen_format(
            true,
            Pod::from_bytes(&settled_fixed_rate).expect("valid pod")
        ),
        ChosenFormat::Settled {
            modifier: None,
            frame_interval: Some(Duration::from_millis(40)),
        }
    );

    let settled_invalid = format_pod(vec![Property::new(
        spa_sys::SPA_FORMAT_VIDEO_maxFramerate,
        Value::Fraction(Fraction { num: 60, denom: 0 }),
    )]);
    assert_eq!(
        parse_chosen_format(true, Pod::from_bytes(&settled_invalid).expect("valid pod")),
        ChosenFormat::Settled {
            modifier: None,
            frame_interval: None,
        }
    );
}
