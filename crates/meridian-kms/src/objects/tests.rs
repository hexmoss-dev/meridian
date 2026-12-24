use std::{ffi::c_char, num::NonZeroU32};

use drm::control::{connector, property};

use super::{Connector, PanelOrientation, ProbedConnector};
use crate::{Prop, Props};

fn blob_prop(handle: u32, name: &str, value: u64) -> Prop {
    Prop {
        name: name.to_owned(),
        handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
        value,
        kind: property::ValueType::Blob,
        mutable: false,
        test_enum: None,
    }
}

fn enum_prop(handle: u32, name: &str, value: u64, entries: &[(u64, &str)]) -> Prop {
    let raw = entries
        .iter()
        .map(|&(entry_value, _)| entry_value)
        .collect();
    let enums = entries
        .iter()
        .map(|&(entry_value, label)| {
            let mut buf = [0 as c_char; 32];
            for (dst, &byte) in buf.iter_mut().zip(label.as_bytes()) {
                *dst = c_char::try_from(byte).expect("ASCII DRM enum name");
            }
            property::EnumValue::from(drm_ffi::drm_mode_property_enum {
                value: entry_value,
                name: buf,
            })
        })
        .collect();
    Prop {
        name: name.to_owned(),
        handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
        value,
        kind: property::ValueType::Unknown,
        mutable: false,
        test_enum: Some((raw, enums)),
    }
}

fn connector_with_props(props: Props) -> Connector {
    Connector {
        handle: connector::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
        name: "DSI-1".to_owned(),
        connected: true,
        modes: Vec::new(),
        possible_crtcs: 1,
        crtc: None,
        size: None,
        subpixel: connector::SubPixel::Unknown,
        props,
    }
}

#[test]
fn prop_enum_name_returns_active_entry_and_none_when_unmatched_or_non_enum() {
    let entries = [(0, "Normal"), (1, "Upside Down"), (3, "Right Side Up")];
    assert_eq!(
        enum_prop(1, "panel orientation", 0, &entries).enum_name(),
        Some("Normal")
    );
    assert_eq!(
        enum_prop(1, "panel orientation", 3, &entries).enum_name(),
        Some("Right Side Up")
    );
    assert_eq!(
        enum_prop(1, "panel orientation", 2, &entries).enum_name(),
        None
    );
    assert_eq!(blob_prop(2, "EDID", 0).enum_name(), None);
}

#[test]
fn connector_panel_orientation_maps_all_drm_variants_and_fallbacks() {
    let entries = [
        (0, "Normal"),
        (1, "Upside Down"),
        (2, "Left Side Up"),
        (3, "Right Side Up"),
        (4, "Sideways"),
    ];
    let with_value = |value| {
        connector_with_props(Props::from(vec![enum_prop(
            12,
            "panel orientation",
            value,
            &entries,
        )]))
        .panel_orientation()
    };
    assert_eq!(with_value(0), PanelOrientation::Normal);
    assert_eq!(with_value(1), PanelOrientation::UpsideDown);
    assert_eq!(with_value(2), PanelOrientation::LeftSideUp);
    assert_eq!(with_value(3), PanelOrientation::RightSideUp);
    assert_eq!(with_value(4), PanelOrientation::Normal);
    assert_eq!(with_value(99), PanelOrientation::Normal);
    assert_eq!(
        connector_with_props(Props::default()).panel_orientation(),
        PanelOrientation::Normal
    );
    assert_eq!(
        connector_with_props(Props::from(vec![blob_prop(12, "panel orientation", 3)]))
            .panel_orientation(),
        PanelOrientation::Normal
    );
}

#[test]
fn probing_a_connector_refreshes_props_size_subpixel_and_connection() {
    let mut connector = Connector {
        handle: connector::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
        name: "DP-1".to_owned(),
        connected: true,
        modes: Vec::new(),
        possible_crtcs: 1,
        crtc: None,
        size: None,
        subpixel: connector::SubPixel::Unknown,
        props: Props::from(vec![blob_prop(10, "EDID", 0)]),
    };

    connector.apply_probe(ProbedConnector {
        connected: true,
        modes: Vec::new(),
        size: Some((600, 340)),
        subpixel: connector::SubPixel::HorizontalRgb,
        props: Props::from(vec![
            blob_prop(10, "EDID", 177),
            blob_prop(11, "HDR_OUTPUT_METADATA", 0),
        ]),
    });

    assert!(connector.connected);
    assert_eq!(connector.size, Some((600, 340)));
    assert_eq!(connector.subpixel, connector::SubPixel::HorizontalRgb);
    assert_eq!(connector.props.value("EDID"), Some(177));
    assert!(connector.props.get("HDR_OUTPUT_METADATA").is_some());

    connector.apply_probe(ProbedConnector {
        connected: false,
        modes: Vec::new(),
        size: None,
        subpixel: connector::SubPixel::Unknown,
        props: Props::default(),
    });
    assert!(!connector.connected);
}
