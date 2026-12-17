//! What a display is sent for HDR: what its EDID says it takes, the
//! connector's `Colorspace` and `HDR_OUTPUT_METADATA` that switch it to HDR10,
//! and the CRTC's LUT that turns what is drawn, gamma 2.2 from the display's
//! black to its peak, into the PQ signal, night light and all.

use libdisplay_info::info::Info;
use meridian_kms::{Connector, Crtc, Device};

use crate::color::{Primaries, pq_encoded};

/// A display's HDR as its EDID tells it, in cd/m².
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrInfo {
    pub peak: f64,
    /// Whether the EDID reports the peak (false when assumed).
    pub peak_said: bool,
    pub frame_average: f64,
    frame_average_said: bool,
    pub black: f64,
    pub primaries: Option<Primaries>,
}

/// A peak for a display that takes PQ but says no peak, as most HDR
/// monitors sold reach at least.
const UNSAID_PEAK: f64 = 400.0;

/// What the EDID a connector's display sent says, if it sent one.
pub fn display_info(device: &Device, connector: &Connector) -> Option<Info> {
    Info::parse_edid(&device.edid(connector)?).ok()
}

/// Validated CIE 1931 display primaries and default white point from EDID.
pub fn display_primaries(info: &Info) -> Option<Primaries> {
    let colors = info.default_color_primaries();
    if !colors.has_primaries || !colors.has_default_white_point {
        return None;
    }
    let [red, green, blue] = colors.primary.map(|xy| (f64::from(xy.x), f64::from(xy.y)));
    let white = (
        f64::from(colors.default_white.x),
        f64::from(colors.default_white.y),
    );
    let primaries = Primaries {
        red,
        green,
        blue,
        white,
    };
    primaries.is_valid().then_some(primaries)
}

/// Its HDR, where the EDID lists the PQ curve, the connector can be
/// switched to BT.2020 with HDR metadata, and the CRTC has a gamma LUT.
pub fn hdr_info(info: &Info, connector: &Connector, crtc: &Crtc) -> Option<HdrInfo> {
    let connector_hdr = connector.props.get("HDR_OUTPUT_METADATA").is_some()
        && connector
            .props
            .get("Colorspace")
            .and_then(|prop| prop.enum_value("BT2020_RGB"))
            .is_some();
    hdr_info_for(info, connector_hdr, crtc)
}

fn crtc_has_pq_lut(crtc: &Crtc) -> bool {
    crtc.props.get("GAMMA_LUT").is_some()
        && crtc
            .props
            .value("GAMMA_LUT_SIZE")
            .and_then(|size| usize::try_from(size).ok())
            .is_some_and(|size| size >= 2)
}

fn hdr_info_for(info: &Info, connector_hdr: bool, crtc: &Crtc) -> Option<HdrInfo> {
    let hdr = info.hdr_static_metadata();
    if !hdr.pq || !hdr.type1 || !connector_hdr || !crtc_has_pq_lut(crtc) {
        return None;
    }
    let said = |value: f32| (value > 0.0).then_some(f64::from(value));
    let said_peak = said(hdr.desired_content_max_luminance);
    let peak = said_peak.unwrap_or(UNSAID_PEAK);
    let said_frame_average = said(hdr.desired_content_max_frame_avg_luminance);
    Some(HdrInfo {
        peak,
        peak_said: said_peak.is_some(),
        frame_average: said_frame_average.unwrap_or(peak),
        frame_average_said: said_frame_average.is_some(),
        black: said(hdr.desired_content_min_luminance).unwrap_or(0.0),
        primaries: display_primaries(info),
    })
}

/// Whether the connector was signaled as HDR10 when read, as whoever had
/// it last may have left it.
pub fn signalled(connector: &Connector) -> bool {
    let Some(colorspace) = connector.props.get("Colorspace") else {
        return false;
    };
    colorspace.enum_value("BT2020_RGB") == Some(colorspace.value)
        && connector
            .props
            .value("HDR_OUTPUT_METADATA")
            .is_some_and(|blob| blob != 0)
}

/// The `Colorspace` that signals HDR10, or SDR.
pub fn colorspace(connector: &Connector, hdr: bool) -> Option<u64> {
    connector
        .props
        .get("Colorspace")?
        .enum_value(if hdr { "BT2020_RGB" } else { "Default" })
}

/// `hdr_output_metadata` of `drm_mode.h`, HDMI static metadata type 1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputMetadata {
    metadata_type: u32,
    eotf: u8,
    descriptor: u8,
    primaries: [[u16; 2]; 3],
    white: [u16; 2],
    max_mastering: u16,
    min_mastering: u16,
    max_cll: u16,
    max_fall: u16,
}

const EOTF_PQ: u8 = 2;

/// The metadata that switches the signal to HDR10, raising mastering peak
/// when `peak_override` exceeds the EDID peak.
pub fn metadata(info: &HdrInfo, peak_override: Option<f64>) -> OutputMetadata {
    let effective_peak =
        peak_override.map_or(info.peak, |override_peak| override_peak.max(info.peak));
    let frame_level = if info.frame_average_said {
        info.frame_average.min(effective_peak)
    } else {
        effective_peak
    };
    let units = |xy: (f64, f64)| [xy.0, xy.1].map(|v| (v * 50_000.0).round() as u16);
    let [red, green, blue, white] = info.primaries.map_or(
        [
            (0.708, 0.292),
            (0.170, 0.797),
            (0.131, 0.046),
            (0.3127, 0.3290),
        ],
        |primaries| {
            [
                primaries.red,
                primaries.green,
                primaries.blue,
                primaries.white,
            ]
        },
    );
    let nits = |value: f64| value.round().clamp(0.0, f64::from(u16::MAX)) as u16;
    OutputMetadata {
        metadata_type: 0,
        eotf: EOTF_PQ,
        descriptor: 0,
        primaries: [units(red), units(green), units(blue)],
        white: units(white),
        max_mastering: nits(effective_peak),
        min_mastering: (info.black * 10_000.0).round().min(f64::from(u16::MAX)) as u16,
        // A max_cll above what the display keeps up over a frame dims some
        // displays' backlight below SDR.
        max_cll: nits(frame_level),
        max_fall: nits(frame_level),
    }
}

/// The entries of a LUT the size of `crtc`'s `GAMMA_LUT` taking what is
/// drawn, gamma 2.2 from `black` to `peak` in cd/m², to the PQ signal, each
/// channel scaled by `gains` in light. A LUT of the legacy ramps' size, as
/// night light sets, would have amdgpu take the picture as sRGB before it;
/// one of the CRTC's own size is fed what is drawn as it is.
pub fn pq_lut(crtc: &Crtc, (black, peak): (f64, f64), gains: [f64; 3]) -> Option<Vec<u8>> {
    let size = usize::try_from(crtc.props.value("GAMMA_LUT_SIZE")?).ok()?;
    if size < 2 {
        return None;
    }
    let mut entries = Vec::with_capacity(size * 8);
    for index in 0..size {
        let drawn = index as f64 / (size - 1) as f64;
        let light = black + (peak - black) * drawn.powf(2.2);
        let rgb = gains.map(|gain| (pq_encoded(light * gain / 10_000.0) * 65535.0).round() as u16);
        put_entry(&mut entries, rgb);
    }
    Some(entries)
}

/// The entries of a LUT of gamma ramps, red, green and blue of a size.
pub fn ramps_lut([red, green, blue]: &[Vec<u16>; 3]) -> Vec<u8> {
    let mut entries = Vec::with_capacity(red.len() * 8);
    for ((&red, &green), &blue) in red.iter().zip(green).zip(blue) {
        put_entry(&mut entries, [red, green, blue]);
    }
    entries
}

fn put_entry(entries: &mut Vec<u8>, rgb: [u16; 3]) {
    for value in [rgb[0], rgb[1], rgb[2], 0] {
        entries.extend_from_slice(&value.to_ne_bytes());
    }
}

#[cfg(test)]
pub(super) fn sample_hdr_info() -> HdrInfo {
    HdrInfo {
        peak: 427.0,
        peak_said: true,
        frame_average: 375.0,
        frame_average_said: true,
        black: 0.013,
        primaries: None,
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use libdisplay_info::info::Info;
    use meridian_kms::{
        Crtc, Prop, Props,
        drm::control::{crtc, property},
    };

    use super::{HdrInfo, display_primaries, hdr_info_for, metadata};

    fn hdr_edid_with_descriptor(descriptor: u8) -> Vec<u8> {
        let mut edid = vec![0_u8; 256];
        edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        edid[8..10].copy_from_slice(&[0x52, 0x74]);
        edid[18..20].copy_from_slice(&[0x01, 0x04]);
        edid[20] = 0xB0;
        edid[21..24].copy_from_slice(&[60, 34, 120]);
        edid[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
        edid[126] = 1;
        edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

        let cta = &mut edid[128..256];
        cta[0..4].copy_from_slice(&[0x02, 0x03, 11, 0x00]);
        cta[4..11].copy_from_slice(&[0xE6, 0x06, 0x05, descriptor, 100, 96, 10]);
        cta[127] = 0_u8.wrapping_sub(cta[..127].iter().copied().fold(0_u8, u8::wrapping_add));
        edid
    }

    fn hdr_edid() -> Vec<u8> {
        hdr_edid_with_descriptor(0x01)
    }

    fn crtc_with(props: Vec<Prop>) -> Crtc {
        Crtc {
            handle: crtc::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
            index: 0,
            mode: None,
            framebuffer: None,
            gamma_length: 256,
            props: Props::from(props),
        }
    }

    fn prop(handle: u32, name: &str, value: u64, kind: property::ValueType) -> Prop {
        Prop {
            name: name.to_owned(),
            handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
            value,
            kind,
            mutable: true,
        }
    }

    #[test]
    fn hdr_requires_crtc_gamma_lut_with_at_least_two_entries() {
        let info = Info::parse_edid(&hdr_edid()).expect("valid HDR EDID");
        assert!(info.hdr_static_metadata().pq);

        let no_lut = crtc_with(Vec::new());
        assert!(hdr_info_for(&info, true, &no_lut).is_none());

        let missing_size = crtc_with(vec![prop(1, "GAMMA_LUT", 0, property::ValueType::Blob)]);
        assert!(hdr_info_for(&info, true, &missing_size).is_none());

        let tiny_lut = crtc_with(vec![
            prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
            prop(
                2,
                "GAMMA_LUT_SIZE",
                1,
                property::ValueType::UnsignedRange(0, 1),
            ),
        ]);
        assert!(hdr_info_for(&info, true, &tiny_lut).is_none());

        let ready = crtc_with(vec![
            prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
            prop(
                2,
                "GAMMA_LUT_SIZE",
                4096,
                property::ValueType::UnsignedRange(0, 4096),
            ),
        ]);
        assert!(hdr_info_for(&info, true, &ready).is_some());
        assert!(hdr_info_for(&info, false, &ready).is_none());
    }

    #[test]
    fn hdr_requires_static_metadata_type1() {
        let info = Info::parse_edid(&hdr_edid_with_descriptor(0x00)).expect("valid EDID");
        assert!(info.hdr_static_metadata().pq);
        assert!(!info.hdr_static_metadata().type1);
        let ready = crtc_with(vec![
            prop(1, "GAMMA_LUT", 0, property::ValueType::Blob),
            prop(
                2,
                "GAMMA_LUT_SIZE",
                4096,
                property::ValueType::UnsignedRange(0, 4096),
            ),
        ]);
        assert!(hdr_info_for(&info, true, &ready).is_none());
    }

    #[test]
    fn metadata_uses_effective_peak_when_raised_above_edid_peak() {
        let unsaid = HdrInfo {
            peak: 400.0,
            peak_said: false,
            frame_average: 400.0,
            frame_average_said: false,
            black: 0.0,
            primaries: None,
        };
        let raised_unsaid = metadata(&unsaid, Some(1000.0));
        assert_eq!(raised_unsaid.max_mastering, 1000);
        assert_eq!(raised_unsaid.max_cll, 1000);
        assert_eq!(raised_unsaid.max_fall, 1000);

        let said = super::sample_hdr_info();
        let raised_said = metadata(&said, Some(1000.0));
        assert_eq!(raised_said.max_mastering, 1000);
        assert_eq!(raised_said.max_cll, 375);
        assert_eq!(raised_said.max_fall, 375);

        let lowered = metadata(&said, Some(300.0));
        assert_eq!(lowered.max_mastering, 427);
        assert_eq!(lowered.max_cll, 375);
        assert_eq!(lowered.max_fall, 375);
    }

    #[test]
    fn display_primaries_validates_edid_chromaticity() {
        let valid = Info::parse_edid(&hdr_edid()).expect("valid EDID");
        assert!(display_primaries(&valid).is_some());

        let mut zeroed = hdr_edid();
        zeroed[25..35].fill(0);
        zeroed[127] = 0_u8.wrapping_sub(zeroed[..127].iter().copied().fold(0_u8, u8::wrapping_add));
        let invalid = Info::parse_edid(&zeroed).expect("EDID with zeroed chromaticity");
        assert!(display_primaries(&invalid).is_none());
    }
}
