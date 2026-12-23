use super::*;

// As VA-API writes them for a 256x128 Main picture.
const VPS: &[u8] = &[
    0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xb0, 0x00, 0x00, 0x03,
    0x00, 0x00, 0x03, 0x00, 0x1e, 0x2c, 0x0c, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00,
    0x07, 0xa0,
];
const SPS: &[u8] = &[
    0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xb0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03,
    0x00, 0x1e, 0xa0, 0x08, 0x08, 0x08, 0x16, 0x24, 0xb9, 0x24, 0x29, 0x5a, 0x30, 0x16, 0x80, 0x80,
    0x00, 0x00, 0x03, 0x00, 0x80, 0x00, 0x00, 0x03, 0x00, 0xe2,
];
const PPS: &[u8] = &[0x44, 0x01, 0xe0, 0x71, 0x81, 0x12];

fn annex_b(units: &[&[u8]]) -> Vec<u8> {
    units
        .iter()
        .flat_map(|unit| [&[0, 0, 0, 1][..], unit].concat())
        .collect()
}

#[test]
fn units_come_out_whole_whatever_the_start_codes() {
    let stream = [&[0, 0, 0, 1, 0x67, 1, 0][..], &[0, 0, 1, 0x68, 2, 3]].concat();
    let units: Vec<&[u8]> = units(&stream).collect();
    assert_eq!(units, [&[0x67, 1][..], &[0x68, 2, 3]]);
}

#[test]
fn a_sample_turns_back_into_the_units_it_came_from() {
    const PICTURE: &[u8] = &[0x26, 0x01, 0xaf];
    let mut stream = Vec::new();
    annex_b_into(
        &sample(Codec::H265, &annex_b(&[PICTURE, PICTURE])),
        &mut stream,
    );
    assert_eq!(units(&stream).collect::<Vec<_>>(), [PICTURE, PICTURE]);
}

#[test]
fn pictures_are_cut_where_each_starts_and_keep_their_sets() {
    // First slices of two pictures, the second with a second slice of
    // its own, then sets and a third.
    const FIRST: &[u8] = &[0x02, 0x01, 0x80];
    const NEXT: &[u8] = &[0x02, 0x01, 0x40];
    const SET: &[u8] = &[0x42, 0x01];
    let stream = annex_b(&[SET, FIRST, FIRST, NEXT, SET, FIRST]);
    let cut: Vec<Vec<&[u8]>> = h265_pictures(&stream)
        .into_iter()
        .map(|picture| units(picture).collect())
        .collect();
    assert_eq!(cut, [vec![SET, FIRST], vec![FIRST, NEXT], vec![SET, FIRST]]);
}

#[test]
fn h265_pictures_preserves_three_byte_start_code_boundaries() {
    const SET: &[u8] = &[0x42, 0x01, 0xab];
    const FIRST_A: &[u8] = &[0x02, 0x01, 0x80, 0xaa];
    const FIRST_B: &[u8] = &[0x02, 0x01, 0x80, 0xbb];
    const FIRST_C: &[u8] = &[0x02, 0x01, 0x80, 0xcc];

    let mut stream = Vec::new();
    for unit in [SET, FIRST_A, FIRST_B] {
        stream.extend_from_slice(&[0, 0, 1]);
        stream.extend_from_slice(unit);
    }
    stream.extend_from_slice(&START_CODE);
    stream.extend_from_slice(FIRST_C);

    let pictures = h265_pictures(&stream);
    assert_eq!(pictures.len(), 3);
    assert_eq!(
        pictures[0],
        [0, 0, 1, 0x42, 0x01, 0xab, 0, 0, 1, 0x02, 0x01, 0x80, 0xaa]
    );
    assert_eq!(pictures[1], [0, 0, 1, 0x02, 0x01, 0x80, 0xbb]);
    assert_eq!(pictures[2], [0, 0, 0, 1, 0x02, 0x01, 0x80, 0xcc]);

    let cut: Vec<Vec<&[u8]>> = pictures
        .into_iter()
        .map(|picture| units(picture).collect())
        .collect();
    assert_eq!(cut, [vec![SET, FIRST_A], vec![FIRST_B], vec![FIRST_C]]);
}

#[test]
fn the_size_of_a_sequence_is_read_cropped() {
    assert_eq!(h265_size(SPS), Some((256, 128)));
}

#[test]
fn only_the_sets_ahead_of_a_picture_are_heard_ahead() {
    let slice: &[u8] = &[0x26, 0x01, 0xaf];
    let later: &[u8] = &[0x42, 0x01, 0x07];
    let mut sets = ParameterSets::default();
    sets.hear_ahead(Codec::H265, &annex_b(&[VPS, PPS, slice, later]));
    assert_eq!(sets.vps.as_deref(), Some(VPS));
    assert_eq!(sets.pps.as_deref(), Some(PPS));
    assert_eq!(sets.sps, None);
}

#[test]
fn a_stream_starts_with_its_sets_in_order() {
    let sets = ParameterSets {
        vps: Some(vec![1]),
        sps: Some(vec![2]),
        pps: Some(vec![3]),
    };
    assert_eq!(
        units(&sets.annex_b()).collect::<Vec<_>>(),
        [&[1u8][..], &[2], &[3]]
    );
}

#[test]
fn a_sample_has_lengths_and_no_parameter_sets() {
    let slice: &[u8] = &[0x26, 0x01, 0xaf];
    let stream = annex_b(&[VPS, SPS, PPS, slice]);
    assert_eq!(sample(Codec::H265, &stream), [0, 0, 0, 3, 0x26, 0x01, 0xaf]);
}

#[test]
fn hevc_config_carries_the_profile_and_the_sets() {
    let mut sets = ParameterSets::default();
    sets.hear(Codec::H265, &annex_b(&[VPS, SPS, PPS]));
    let config = sets.config(Codec::H265).expect("a configuration record");
    // Main profile, main tier, level 1.
    assert_eq!(config[1], 0x01);
    assert_eq!(config[12], 30);
    // 4:2:0, eight bits.
    assert_eq!(config[16..19], [0xfd, 0xf8, 0xf8]);
    assert_eq!(config[22], 3);
    assert_eq!(config[23], 0x80 | 32);
    assert_eq!(config[26..28], [0, 34]);
}

#[test]
fn avc_config_of_high_profile_says_its_chroma() {
    let sps: &[u8] = &[0x67, 100, 0, 40, 0xac];
    let pps: &[u8] = &[0x68, 0xee];
    let mut sets = ParameterSets::default();
    sets.hear(Codec::H264, &annex_b(&[sps, pps]));
    let config = sets.config(Codec::H264).expect("a configuration record");
    assert_eq!(config[..6], [1, 100, 0, 40, 0xff, 0xe1]);
    assert_eq!(config[config.len() - 4..], [0xfd, 0xf8, 0xf8, 0]);
}

#[test]
fn unescaping_drops_only_the_prevention_bytes() {
    assert_eq!(unescape(&[0, 0, 3, 1, 0, 3]), [0, 0, 1, 0, 3]);
}

#[test]
fn h264_sps_size_is_parsed_with_cropping() {
    // Baseline 1920x1080 SPS (120x68 MBs = 1920x1088, bottom crop = 4 -> 8 px).
    let sps: &[u8] = &[
        0x67, 0x42, 0xc0, 0x28, 0xd9, 0x00, 0x78, 0x02, 0x27, 0xe5, 0x84, 0x00, 0x00, 0x03, 0x00,
        0x04, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x3c, 0x60, 0xc6, 0x58,
    ];
    assert_eq!(h264_size(sps), Some((1920, 1080)));
}

#[test]
fn h264_size_rejects_overflowing_scaling_list_delta() {
    // High-profile SPS: profile=100, flags=0, level=40, sps_id=0 (1),
    // chroma=1 (010), bit_depth_luma=0 (1), bit_depth_chroma=0 (1),
    // qpprime=0 (0), scaling_matrix_present=1 (1), list0_present=1 (1),
    // then delta_scale = ue(0xFFFF_FFFD) -> se = i32::MAX (31 zeros + 1 + 30 ones + 0).
    let mut bits = Vec::new();
    for byte in [100u8, 0, 40] {
        for shift in (0..8).rev() {
            bits.push((byte >> shift) & 1 == 1);
        }
    }
    bits.extend([true, false, true, false, true, true, false, true, true]);
    bits.extend(std::iter::repeat_n(false, 31));
    bits.push(true);
    bits.extend(std::iter::repeat_n(true, 30));
    bits.push(false);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut sps = vec![0x67];
    let mut zeros = 0usize;
    for chunk in bits.chunks(8) {
        let byte = chunk
            .iter()
            .fold(0u8, |acc, &bit| (acc << 1) | u8::from(bit));
        if zeros >= 2 && byte <= 3 {
            sps.push(0x03);
            zeros = 0;
        }
        sps.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    assert_eq!(h264_size(&sps), None);
}

fn push_test_ue(out: &mut Vec<bool>, val: u32) {
    let code = val + 1;
    let width = 32 - code.leading_zeros();
    out.extend(std::iter::repeat_n(false, (width - 1) as usize));
    for shift in (0..width).rev() {
        out.push((code >> shift) & 1 == 1);
    }
}

fn pack_test_nal(header: &[u8], bits: &mut Vec<bool>) -> Vec<u8> {
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = header.to_vec();
    let mut zeros = 0usize;
    for chunk in bits.chunks(8) {
        let byte = chunk.iter().fold(0u8, |acc, &b| (acc << 1) | u8::from(b));
        if zeros >= 2 && byte <= 3 {
            out.push(0x03);
            zeros = 0;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

#[test]
fn h264_sps_8bit_420_distinguishes_8bit_from_10bit_and_422_444() {
    let baseline: &[u8] = &[0x67, 0x42, 0xc0, 0x28, 0xd9, 0x00, 0x78];
    assert_eq!(sps_is_8bit_420(Codec::H264, baseline), Some(true));

    let build_high = |profile: u8, chroma: u32, luma_m8: u32, chroma_m8: u32| -> Vec<u8> {
        let mut bits = Vec::new();
        for byte in [profile, 0u8, 40u8] {
            for shift in (0..8).rev() {
                bits.push((byte >> shift) & 1 == 1);
            }
        }
        push_test_ue(&mut bits, 0);
        push_test_ue(&mut bits, chroma);
        if chroma == 3 {
            bits.push(false);
        }
        push_test_ue(&mut bits, luma_m8);
        push_test_ue(&mut bits, chroma_m8);
        pack_test_nal(&[0x67], &mut bits)
    };
    assert_eq!(
        sps_is_8bit_420(Codec::H264, &build_high(100, 1, 0, 0)),
        Some(true)
    );
    let high10 = build_high(110, 1, 2, 2);
    assert_eq!(sps_is_8bit_420(Codec::H264, &high10), Some(false));
    assert_eq!(
        sps_is_8bit_420(Codec::H264, &build_high(122, 2, 0, 0)),
        Some(false)
    );
    assert_eq!(
        sps_is_8bit_420(Codec::H264, &build_high(244, 3, 0, 0)),
        Some(false)
    );

    let mut annex_b = vec![0, 0, 0, 1];
    annex_b.extend_from_slice(&high10);
    assert_eq!(annex_b_is_8bit_420(Codec::H264, &annex_b), Some(false));
}

#[test]
fn h265_sps_8bit_420_distinguishes_main_from_main10_and_422() {
    let build_h265 = |chroma: u32, luma_m8: u32, chroma_m8: u32| -> Vec<u8> {
        let mut bits = vec![false, false, false, false, false, false, false, true];
        bits.extend(std::iter::repeat_n(false, 96));
        push_test_ue(&mut bits, 0);
        push_test_ue(&mut bits, chroma);
        if chroma == 3 {
            bits.push(false);
        }
        push_test_ue(&mut bits, 64);
        push_test_ue(&mut bits, 48);
        bits.push(false);
        push_test_ue(&mut bits, luma_m8);
        push_test_ue(&mut bits, chroma_m8);
        pack_test_nal(&[0x42, 0x01], &mut bits)
    };
    assert_eq!(
        sps_is_8bit_420(Codec::H265, &build_h265(1, 0, 0)),
        Some(true)
    );
    assert_eq!(
        sps_is_8bit_420(Codec::H265, &build_h265(1, 2, 2)),
        Some(false)
    );
    assert_eq!(
        sps_is_8bit_420(Codec::H265, &build_h265(2, 0, 0)),
        Some(false)
    );
}
