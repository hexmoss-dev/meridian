use super::*;

#[test]
fn reorder_queue_emits_b_frames_in_poc_order_and_drains_on_flush() {
    let mut queue = ReorderQueue::new(2);
    let mut out = VecDeque::new();
    // Decode order: I(0), P(3), B(1), B(2)
    queue.push(0, 0, 0, &mut out);
    queue.push(1, 90, 3, &mut out);
    assert_eq!(out, []);
    queue.push(2, 30, 1, &mut out);
    assert_eq!(out.pop_front(), Some((0, 0)));
    queue.push(3, 60, 2, &mut out);
    assert_eq!(out.pop_front(), Some((2, 30)));
    queue.drain_into(&mut out);
    assert_eq!(out.pop_front(), Some((3, 60)));
    assert_eq!(out.pop_front(), Some((1, 90)));
    assert_eq!(out, []);
}

#[test]
fn reorder_queue_preserves_order_across_mmco5_poc_reset() {
    let mut queue = ReorderQueue::new(2);
    let mut out = VecDeque::new();
    // Pre-reset frames POC 0 and POC 4.
    queue.push(0, 10, 0, &mut out);
    queue.push(1, 20, 4, &mut out);
    // MMCO5 frame: drain prior frames, then push with post-reset POC 0.
    queue.drain_into(&mut out);
    queue.push(2, 30, 0, &mut out);
    // Next frame after MMCO5 has POC 2.
    queue.push(3, 40, 2, &mut out);
    queue.drain_into(&mut out);
    let numbers: Vec<u64> = out.into_iter().map(|(_, n)| n).collect();
    assert_eq!(numbers, vec![10, 20, 30, 40]);
}

fn test_h265_sps(crop: Option<[u32; 4]>, log2_max_poc_lsb_minus4: u8) -> h265::Sps {
    h265::Sps {
        vps_id: 0,
        id: 0,
        sub_layers_minus1: 0,
        temporal_nesting: true,
        profile: h265::ProfileTierLevel::default(),
        chroma_format: 1,
        width: 1920,
        height: 1088,
        crop,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        log2_max_poc_lsb_minus4,
        ordering_info_present: false,
        buffering: h265::Buffering::default(),
        log2_min_cb_minus3: 0,
        log2_diff_cb: 3,
        log2_min_tb_minus2: 0,
        log2_diff_tb: 3,
        max_depth_inter: 0,
        max_depth_intra: 0,
        amp: false,
        sao: false,
        pcm: None,
        short_term_sets: Vec::new(),
        long_term_present: false,
        long_term_poc_lsb: Vec::new(),
        long_term_used: Vec::new(),
        temporal_mvp: false,
        strong_intra: false,
        signal: h265::Signal::default(),
    }
}

#[test]
fn h265_parameter_changes_detect_crop_and_update_poc_lsb() {
    let initial = test_h265_sps(Some([0, 4, 0, 4]), 4);
    let layout = Layout::of(&initial).expect("valid layout");
    let coded = (initial.width, initial.height);
    let depth = initial.depth();

    let mut told = ParameterSets::default();
    told.sps.insert(0, test_h265_sps(Some([0, 4, 0, 8]), 4));
    let mut state = CodecState::H265 {
        told,
        references: References::default(),
        log2_max_poc_lsb: 8,
    };
    assert!(
        matches!(
            state.apply_sps_changes(coded, depth, layout),
            Err(GpuError::SizeChanged)
        ),
        "changed H.265 conformance crop size must report SizeChanged"
    );

    let mut offset_told = ParameterSets::default();
    offset_told
        .sps
        .insert(0, test_h265_sps(Some([4, 0, 0, 4]), 4));
    let mut offset_codec = CodecState::H265 {
        told: offset_told,
        references: References::default(),
        log2_max_poc_lsb: 8,
    };
    assert!(
        matches!(
            offset_codec.apply_sps_changes(coded, depth, layout),
            Err(GpuError::SizeChanged)
        ),
        "changed H.265 crop offset at same shown size must report SizeChanged"
    );

    let mut poc_told = ParameterSets::default();
    poc_told.sps.insert(0, test_h265_sps(Some([0, 4, 0, 4]), 6));
    let mut poc_codec = CodecState::H265 {
        told: poc_told,
        references: References::default(),
        log2_max_poc_lsb: 8,
    };
    poc_codec
        .apply_sps_changes(coded, depth, layout)
        .expect("unchanged geometry succeeds");
    let CodecState::H265 {
        log2_max_poc_lsb, ..
    } = poc_codec
    else {
        unreachable!();
    };
    assert_eq!(log2_max_poc_lsb, 10);
}

#[test]
fn failed_decode_restores_output_slot() {
    let mut free = vec![0usize, 1, 2];
    let err = with_free_slot(
        &mut free,
        |slots| slots,
        |_slots, _output| Err(GpuError::Call("decode", vk::Result::ERROR_DEVICE_LOST)),
    );
    assert!(err.is_err());
    assert_eq!(
        free,
        vec![0, 1, 2],
        "failed decode must restore the popped output slot"
    );
}

#[test]
fn layout_and_bitstream_size_reject_zero_and_overflow() {
    assert!(Layout::of_parts((0, 64), (0, 0), 1).is_none());
    assert!(Layout::of_parts((64, 0), (0, 0), 1).is_none());
    assert!(Layout::of_parts((65536, 65536), (0, 0), 2).is_none());
    assert!(Layout::of_parts((0xFFFF_FFF0, 16), (0, 0), 1).is_none());
    assert!(Layout::of_parts((1920, 1080), (0, 0), 1).is_some());

    assert_eq!(checked_bitstream_size(usize::MAX, 4096), None);
    assert_eq!(checked_bitstream_size(100, 65536), Some(131_072));
}

#[test]
fn finish_after_decode_waits_for_decode_even_when_copy_fails() {
    let mut decode_waited = false;
    let err = finish_after_decode(
        &mut decode_waited,
        |_| Err(GpuError::Call("copy", vk::Result::ERROR_DEVICE_LOST)),
        |waited| {
            *waited = true;
            Ok(())
        },
    );
    assert!(matches!(err, Err(GpuError::Call("copy", _))));
    assert!(
        decode_waited,
        "decoding fence wait must run even if copying fails"
    );

    let mut both_failed_waited = false;
    let err = finish_after_decode(
        &mut both_failed_waited,
        |_| Err(GpuError::Call("copy", vk::Result::ERROR_OUT_OF_HOST_MEMORY)),
        |waited| {
            *waited = true;
            Err(GpuError::Call("decode", vk::Result::ERROR_DEVICE_LOST))
        },
    );
    assert!(both_failed_waited);
    assert!(matches!(err, Err(GpuError::Call("copy", _))));
}

#[test]
fn give_back_rejects_slots_queued_in_done_or_reorder() {
    let mut free = vec![2usize, 3];
    let mut done = VecDeque::from([(0usize, 10u64)]);
    let mut reorder = ReorderQueue::new(2);
    reorder.push(1, 20, 2, &mut done);

    assert!(
        !return_output_slot(0, 4, &mut free, &done, &reorder),
        "slot still in done queue must not be returned to free"
    );
    assert!(
        !return_output_slot(1, 4, &mut free, &done, &reorder),
        "slot still in reorder queue must not be returned to free"
    );
    assert_eq!(free, vec![2, 3]);

    assert_eq!(done.pop_front(), Some((0, 10)));
    assert!(return_output_slot(0, 4, &mut free, &done, &reorder));
    assert_eq!(free, vec![2, 3, 0]);
}

#[test]
fn h264_missing_reference_is_reported_on_frame_num_gap_or_empty_dpb() {
    let sps = h264::Sps {
        id: 0,
        profile_idc: 100,
        constraint_flags: 0,
        level_idc: 40,
        chroma_format_idc: 1,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
        qpprime_y_zero_transform_bypass: false,
        scaling_lists: None,
        log2_max_frame_num_minus4: 0,
        pic_order_cnt_type: 0,
        log2_max_pic_order_cnt_lsb_minus4: 0,
        delta_pic_order_always_zero: false,
        offset_for_non_ref_pic: 0,
        offset_for_top_to_bottom_field: 0,
        offset_for_ref_frame: Vec::new(),
        max_num_ref_frames: 4,
        gaps_in_frame_num_allowed: false,
        pic_width_in_mbs_minus1: 3,
        pic_height_in_map_units_minus1: 3,
        frame_mbs_only: true,
        mb_adaptive_frame_field: false,
        direct_8x8_inference: true,
        crop: None,
        signal: h265::Signal::default(),
        max_num_reorder_frames: None,
        max_dec_frame_buffering: None,
    };
    let slice = |is_idr: bool, slice_type: u8, frame_num: u16, poc_lsb: u32| h264::SliceHeader {
        nal_ref_idc: 3,
        is_idr,
        slice_type,
        pps_id: 0,
        frame_num,
        idr_pic_id: 0,
        pic_order_cnt_lsb: poc_lsb,
        delta_pic_order_cnt: [0, 0],
        long_term_reference_flag: false,
        mmco: Vec::new(),
    };

    // P-slice before any IDR (empty DPB) must report missing reference.
    let mut fresh = h264::References::default();
    let orphan = fresh
        .picture(&slice(false, 0, 1, 2), &sps, 5)
        .expect("orphan picture");
    assert!(orphan.missing, "P-slice with empty DPB must report missing");

    // IDR (frame_num=0) followed by P-slice with frame_num=2 (gap at 1) must report missing.
    let mut refs = h264::References::default();
    let idr = refs
        .picture(&slice(true, 2, 0, 0), &sps, 5)
        .expect("IDR picture");
    assert!(!idr.missing);
    let skipped_p = refs
        .picture(&slice(false, 0, 2, 4), &sps, 5)
        .expect("gap P picture");
    assert!(
        skipped_p.missing,
        "P-slice after frame_num gap must report missing"
    );
}
