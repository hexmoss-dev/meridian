use super::*;
use crate::{
    container::VideoCodec,
    live::{LiveEncoderConfig, LiveVideoEncoder, supported_live_encoders},
    nal,
};

#[test]
fn parses_openh264_sps_pps_and_idr_slice() {
    if !supported_live_encoders().contains(&VideoCodec::H264) {
        return;
    }
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec: VideoCodec::H264,
        width: 128,
        height: 96,
        fps: 30,
        bitrate_bps: 300_000,
    })
    .expect("encoder opens");
    let rgba = vec![128u8; 128 * 96 * 4];
    let packet = encoder
        .encode_rgba(&rgba, 128 * 4, std::time::Duration::ZERO)
        .expect("encode");

    let mut sps = None;
    let mut pps = None;
    let mut slice = None;
    for unit in nal::units(&packet.data) {
        match nal_type(unit) {
            Some(SPS) => sps = Some(parse_sps(unit).expect("parse SPS")),
            Some(PPS) => pps = Some(parse_pps(unit).expect("parse PPS")),
            Some(kind) if is_slice(kind) => {
                let pair = (pps.clone().expect("pps"), sps.clone().expect("sps"));
                slice = Some(parse_slice(unit, |_| Some(pair.clone())).expect("parse slice"));
            }
            _ => {}
        }
    }
    let sps = sps.expect("SPS present");
    let pps = pps.expect("PPS present");
    let slice = slice.expect("slice present");
    assert_eq!(sps.shown_size(), (128, 96));
    assert_eq!(pps.sps_id, sps.id);
    assert!(slice.is_idr);
    assert!(slice.is_reference());

    let mut refs = References::default();
    let pic = refs
        .picture(&slice, &sps, sps.dpb_slots())
        .expect("dpb slot");
    assert_eq!(pic.poc, 0);
    assert_eq!(pic.kept, []);
}

fn base_sps(poc_type: u8, max_refs: u8) -> Sps {
    Sps {
        id: 0,
        profile_idc: 100,
        constraint_flags: 0,
        level_idc: 31,
        chroma_format_idc: 1,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        qpprime_y_zero_transform_bypass: false,
        scaling_lists: None,
        log2_max_frame_num_minus4: 0,
        pic_order_cnt_type: poc_type,
        log2_max_pic_order_cnt_lsb_minus4: 2,
        delta_pic_order_always_zero: false,
        offset_for_non_ref_pic: -1,
        offset_for_top_to_bottom_field: 0,
        offset_for_ref_frame: vec![2, 2],
        max_num_ref_frames: max_refs,
        gaps_in_frame_num_allowed: false,
        pic_width_in_mbs_minus1: 7,
        pic_height_in_map_units_minus1: 3,
        frame_mbs_only: true,
        mb_adaptive_frame_field: false,
        direct_8x8_inference: true,
        crop: None,
        signal: Signal::default(),
        max_num_reorder_frames: None,
        max_dec_frame_buffering: None,
    }
}

fn make_slice(
    is_idr: bool,
    nal_ref_idc: u8,
    frame_num: u16,
    poc_lsb: u32,
    mmco: Vec<Mmco>,
) -> SliceHeader {
    SliceHeader {
        nal_ref_idc,
        is_idr,
        slice_type: if is_idr { 2 } else { 0 },
        pps_id: 0,
        frame_num,
        idr_pic_id: 0,
        pic_order_cnt_lsb: poc_lsb,
        delta_pic_order_cnt: [0, 0],
        long_term_reference_flag: false,
        mmco,
    }
}

#[test]
fn eviction_never_collides_setup_slot_with_active_refs() {
    // Stream announces 4 refs, but GPU only provides 2 DPB slots.
    let sps = base_sps(0, 4);
    let mut refs = References::default();
    let p0 = refs
        .picture(&make_slice(true, 3, 0, 0, vec![]), &sps, 2)
        .expect("slot 0");
    let p1 = refs
        .picture(&make_slice(false, 2, 1, 2, vec![]), &sps, 2)
        .expect("slot 1");
    let p2 = refs
        .picture(&make_slice(false, 2, 2, 4, vec![]), &sps, 2)
        .expect("evicted slot");
    assert_ne!(p0.slot, p1.slot);
    assert!(
        !p2.kept.iter().any(|entry| entry.slot == p2.slot),
        "setup slot {} must not also appear in active_refs {:?}",
        p2.slot,
        p2.kept
    );
}

#[test]
fn mmco_and_poc_types_1_and_2_track_dpb_cleanly() {
    let sps0 = base_sps(0, 4);
    let mut refs = References::default();
    let _ = refs
        .picture(&make_slice(true, 3, 0, 0, vec![]), &sps0, 5)
        .expect("idr");
    // Mark frame 0 as long-term index 1 and current frame 1 as long-term index 0.
    let p1 = refs
        .picture(
            &make_slice(
                false,
                2,
                1,
                2,
                vec![
                    Mmco::MaxLongTerm {
                        max_long_term_frame_idx_plus1: 2,
                    },
                    Mmco::AssignLongTerm {
                        difference_of_pic_nums_minus1: 0,
                        long_term_frame_idx: 1,
                    },
                    Mmco::MarkCurrentLongTerm {
                        long_term_frame_idx: 0,
                    },
                ],
            ),
            &sps0,
            5,
        )
        .expect("mmco lt");
    assert!(p1.long_term);
    assert_eq!(p1.long_term_frame_idx, 0);

    // MMCO5 clears prior refs and resets POC/frame_num for subsequent frames.
    let p2 = refs
        .picture(&make_slice(false, 2, 2, 4, vec![Mmco::ClearAll]), &sps0, 5)
        .expect("mmco5");
    assert_eq!(p2.poc, 4);
    assert_eq!(p2.kept.len(), 2);
    assert!(p2.kept.iter().all(|r| r.long_term));

    let p3 = refs
        .picture(&make_slice(false, 2, 1, 2, vec![]), &sps0, 5)
        .expect("post-mmco5");
    assert_eq!(p3.poc, 2);
    assert_eq!(p3.kept.len(), 1);
    assert_eq!(p3.kept[0].poc, 0);
    assert_eq!(p3.kept[0].frame_num, 0);

    // POC type 1
    let sps1 = base_sps(1, 2);
    let mut refs1 = References::default();
    let poc1_idr = refs1
        .picture(&make_slice(true, 3, 0, 0, vec![]), &sps1, 3)
        .expect("poc1 idr");
    let poc1_ref = refs1
        .picture(&make_slice(false, 2, 1, 0, vec![]), &sps1, 3)
        .expect("poc1 ref");
    let poc1_non_ref = refs1
        .picture(&make_slice(false, 0, 2, 0, vec![]), &sps1, 3)
        .expect("poc1 non-ref");
    assert_eq!((poc1_idr.poc, poc1_ref.poc, poc1_non_ref.poc), (0, 2, 1));

    // POC type 2
    let sps2 = base_sps(2, 2);
    let mut refs2 = References::default();
    let poc2_idr = refs2
        .picture(&make_slice(true, 3, 0, 0, vec![]), &sps2, 3)
        .expect("poc2 idr");
    let poc2_ref = refs2
        .picture(&make_slice(false, 2, 1, 0, vec![]), &sps2, 3)
        .expect("poc2 ref");
    let poc2_non_ref = refs2
        .picture(&make_slice(false, 0, 2, 0, vec![]), &sps2, 3)
        .expect("poc2 non-ref");
    assert_eq!((poc2_idr.poc, poc2_ref.poc, poc2_non_ref.poc), (0, 2, 3));
}

#[test]
fn parse_sps_and_pps_reject_invalid_headers() {
    assert!(matches!(parse_sps(&[]), Err(H264Error::Short(_))));
    assert!(matches!(parse_sps(&[0x67, 0x42]), Err(H264Error::Short(_))));
    assert!(matches!(parse_pps(&[0x68]), Err(H264Error::Short(_))));
    assert!(matches!(
        parse_slice(&[0x65], |_| None),
        Err(H264Error::Short(_))
    ));

    // High 4:4:4 profile (profile_idc=244, chroma_format_idc=3) is rejected as Unsupported.
    // RBSP: profile=244, flags=0, level=31, sps_id=0 (1), chroma=3 (00100), separate=0 (0)
    // Bits after 3 header bytes: 1_00100_0_0 = 0x90
    assert!(matches!(
        parse_sps(&[0x67, 244, 0, 31, 0x90]),
        Err(H264Error::Unsupported("4:4:4 chroma"))
    ));

    // High 10 profile (profile_idc=110, chroma=1, bit_depth_luma_minus8=2) is rejected.
    // Bits: sps_id=0 (1), chroma=1 (010), luma_minus8=2 (011), chroma_minus8=0 (1) => 1010_0111 = 0xa7
    assert!(matches!(
        parse_sps(&[0x67, 110, 0, 31, 0xa7]),
        Err(H264Error::Unsupported("more than 8-bit H.264"))
    ));

    // PPS with num_slice_groups_minus1 = 1 (FMO) is rejected as Unsupported.
    // Bits: pps_id=0 (1), sps_id=0 (1), cabac=0 (0), pic_order=0 (0), slice_groups_m1=1 (010), pad (0) => 1100_0100 = 0xc4
    assert!(matches!(
        parse_pps(&[0x68, 0xc4]),
        Err(H264Error::Unsupported("slice groups (FMO)"))
    ));
}

#[test]
fn poc_type1_large_cycle_offsets_do_not_overflow() {
    let mut sps = base_sps(1, 2);
    sps.offset_for_ref_frame = vec![i32::MAX, i32::MAX];
    let mut refs = References::default();
    let _ = refs
        .picture(&make_slice(true, 3, 0, 0, vec![]), &sps, 3)
        .expect("idr");
    let next = refs
        .picture(&make_slice(false, 2, 1, 0, vec![]), &sps, 3)
        .expect("ref frame with extreme cycle offsets");
    assert_eq!(next.poc, i32::MAX);
    let second = refs
        .picture(&make_slice(false, 2, 2, 0, vec![]), &sps, 3)
        .expect("second ref frame wraps cycle sum without panicking");
    assert_eq!(second.poc, i32::MAX.wrapping_add(i32::MAX));
}
