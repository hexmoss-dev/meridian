use libdisplay_info::info::Info;

use super::{connector_edid_or_caps_changed, takes_ten_bits};

fn edid_13_with_cta(blocks: &[u8]) -> Vec<u8> {
    let mut edid = vec![0_u8; 256];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x03]);
    edid[20] = 0x80;
    edid[126] = 1;
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

    let cta = &mut edid[128..256];
    cta[0..4].copy_from_slice(&[0x02, 0x03, (4 + blocks.len()) as u8, 0x00]);
    cta[4..4 + blocks.len()].copy_from_slice(blocks);
    cta[127] = 0_u8.wrapping_sub(cta[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

fn edid_14_with_depth(depth_bits: u8) -> Vec<u8> {
    let mut edid = vec![0_u8; 128];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x04]);
    edid[20] = 0x80 | (depth_bits << 4);
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

fn edid_13_with_displayid_10bit() -> Vec<u8> {
    let mut edid = vec![0_u8; 256];
    edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    edid[8..10].copy_from_slice(&[0x52, 0x74]);
    edid[18..20].copy_from_slice(&[0x01, 0x03]);
    edid[20] = 0x80;
    edid[126] = 1;
    edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

    let ext = &mut edid[128..256];
    let body = [
        0x01, 0x00, 12, 0x58, 0x02, 0x54, 0x01, 0x00, 0x0A, 0xA0, 0x05, 0x00, 120, 78, 0x79,
    ];
    ext[0] = 0x70;
    ext[1] = 0x13;
    ext[2] = body.len() as u8;
    ext[3] = 0x03;
    ext[4] = 0x00;
    ext[5..5 + body.len()].copy_from_slice(&body);
    ext[5 + body.len()] = 0_u8.wrapping_sub(
        ext[1..5 + body.len()]
            .iter()
            .copied()
            .fold(0_u8, u8::wrapping_add),
    );
    ext[127] = 0_u8.wrapping_sub(ext[..127].iter().copied().fold(0_u8, u8::wrapping_add));
    edid
}

#[test]
fn takes_ten_bits_detects_vsdb_hf_vsdb_hf_scdb_displayid_and_hdr_pq() {
    let sdr_8bit = edid_14_with_depth(2);
    let parsed = Info::parse_edid(&sdr_8bit).expect("8-bit EDID");
    assert!(!takes_ten_bits(&parsed, &sdr_8bit));

    let base_10bit = edid_14_with_depth(3);
    let parsed = Info::parse_edid(&base_10bit).expect("10-bit EDID");
    assert!(takes_ten_bits(&parsed, &base_10bit));

    let sdr_13 = edid_13_with_cta(&[]);
    let parsed = Info::parse_edid(&sdr_13).expect("EDID 1.3");
    assert!(!takes_ten_bits(&parsed, &sdr_13));

    // HDMI 1.4b VSDB with DC_30bit.
    let hdmi_vsdb = edid_13_with_cta(&[0x66, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x10]);
    let parsed = Info::parse_edid(&hdmi_vsdb).expect("HDMI VSDB EDID");
    assert!(takes_ten_bits(&parsed, &hdmi_vsdb));

    // HDMI Forum HF-VSDB with DC_30bit_420.
    let hf_vsdb = edid_13_with_cta(&[0x67, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x01]);
    let parsed = Info::parse_edid(&hf_vsdb).expect("HF-VSDB EDID");
    assert!(takes_ten_bits(&parsed, &hf_vsdb));

    // HDMI Forum HF-VSDB with DSC 1.2 + 10 bpc.
    let hf_vsdb_dsc = edid_13_with_cta(&[
        0x6D, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x81, 0x11, 0x00,
    ]);
    let parsed = Info::parse_edid(&hf_vsdb_dsc).expect("HF-VSDB DSC EDID");
    assert!(takes_ten_bits(&parsed, &hf_vsdb_dsc));

    // HDMI Forum HF-SCDB with DC_30bit_420.
    let hf_scdb = edid_13_with_cta(&[0xE8, 0x79, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00]);
    let parsed = Info::parse_edid(&hf_scdb).expect("HF-SCDB EDID");
    assert!(takes_ten_bits(&parsed, &hf_scdb));

    // CTA-861 HDR Static Metadata with PQ on an EDID 1.3 base block.
    let hdr_pq = edid_13_with_cta(&[0xE6, 0x06, 0x05, 0x01, 100, 96, 10]);
    let parsed = Info::parse_edid(&hdr_pq).expect("HDR PQ EDID");
    assert!(takes_ten_bits(&parsed, &hdr_pq));

    // DisplayID 1.3 Display Parameters reporting 10-bit native color depth.
    let displayid = edid_13_with_displayid_10bit();
    let parsed = Info::parse_edid(&displayid).expect("DisplayID EDID");
    assert!(takes_ten_bits(&parsed, &displayid));
}

#[test]
fn driven_connector_detects_edid_and_vrr_capability_changes() {
    use meridian_kms::{
        Prop, Props,
        drm::control::{from_u32, property},
    };

    let make = |edid: u64, vrr: u64| {
        Props::from(vec![
            Prop {
                name: "EDID".to_owned(),
                handle: from_u32(1).expect("prop handle"),
                value: edid,
                kind: property::ValueType::Blob,
                mutable: false,
            },
            Prop {
                name: "vrr_capable".to_owned(),
                handle: from_u32(2).expect("prop handle"),
                value: vrr,
                kind: property::ValueType::UnsignedRange(0, 1),
                mutable: false,
            },
        ])
    };
    assert!(!connector_edid_or_caps_changed(&make(10, 0), &make(10, 0)));
    assert!(connector_edid_or_caps_changed(&make(10, 0), &make(11, 0)));
    assert!(connector_edid_or_caps_changed(&make(10, 0), &make(10, 1)));
}
