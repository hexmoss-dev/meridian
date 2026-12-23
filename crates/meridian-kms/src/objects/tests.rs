use std::num::NonZeroU32;

use drm::control::{connector, property};

use super::{Connector, ProbedConnector};
use crate::{Prop, Props};

fn blob_prop(handle: u32, name: &str, value: u64) -> Prop {
    Prop {
        name: name.to_owned(),
        handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
        value,
        kind: property::ValueType::Blob,
        mutable: false,
    }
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
