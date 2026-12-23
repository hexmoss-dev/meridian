use super::*;

fn caps_with_rate_modes(modes: vk::VideoEncodeRateControlModeFlagsKHR) -> Capabilities {
    Capabilities {
        alignment: 4096,
        granularity: vk::Extent2D {
            width: 16,
            height: 16,
        },
        smallest: vk::Extent2D {
            width: 16,
            height: 16,
        },
        largest: vk::Extent2D {
            width: 4096,
            height: 4096,
        },
        header_version: vk::ExtensionProperties::default(),
        rate_control: modes,
        quality_levels: 1,
        delta_maps: None,
        max_bitrate: 100_000_000,
        dpb_slots: 4,
        qp: (0, 51),
        ctb: 6,
        transform: (2, 5),
        h264_syntax: vk::VideoEncodeH264StdFlagsKHR::empty(),
        h265_syntax: vk::VideoEncodeH265StdFlagsKHR::empty(),
        level: 0,
    }
}

#[test]
fn vbr_caps_peak_at_asked_rate() {
    let (avg, max) = rate_bounds(70_000_000, vk::VideoEncodeRateControlModeFlagsKHR::VBR);
    assert_eq!(max, 70_000_000);
    assert_eq!(avg, 56_000_000);
    assert!(avg <= max);
}

#[test]
fn cbr_keeps_average_and_peak_equal() {
    let (avg, max) = rate_bounds(35_000_000, vk::VideoEncodeRateControlModeFlagsKHR::CBR);
    assert_eq!((avg, max), (35_000_000, 35_000_000));
}

#[test]
fn select_rate_mode_returns_disabled_for_constant_when_supported() {
    let caps = caps_with_rate_modes(
        vk::VideoEncodeRateControlModeFlagsKHR::VBR
            | vk::VideoEncodeRateControlModeFlagsKHR::CBR
            | vk::VideoEncodeRateControlModeFlagsKHR::DISABLED,
    );
    assert_eq!(
        select_rate_mode(&caps, Rate::Constant).expect("constant mode"),
        vk::VideoEncodeRateControlModeFlagsKHR::DISABLED
    );
}

#[test]
fn select_rate_mode_falls_back_to_vbr_when_disabled_is_absent() {
    let caps = caps_with_rate_modes(
        vk::VideoEncodeRateControlModeFlagsKHR::VBR | vk::VideoEncodeRateControlModeFlagsKHR::CBR,
    );
    let mode = select_rate_mode(&caps, Rate::Constant).expect("vbr fallback");
    assert_eq!(mode, vk::VideoEncodeRateControlModeFlagsKHR::VBR);
    let (rate, floor) = effective_rate_and_floor(Rate::Constant, mode, 20, &caps);
    assert_eq!(rate, Rate::Bits(CONSTANT_FALLBACK_MAX_BITRATE));
    assert_eq!(floor, 20);
    assert!(
        select_rate_mode(
            &caps_with_rate_modes(vk::VideoEncodeRateControlModeFlagsKHR::empty()),
            Rate::Constant,
        )
        .is_err()
    );
}
