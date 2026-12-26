use super::*;

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or_default())
        .collect()
}

fn signal_of(hex: &str) -> Signal {
    parse_sps(&bytes(hex))
        .map(|sps| sps.signal)
        .unwrap_or_default()
}

#[test]
fn a_slice_says_the_quantizer_it_starts_from() {
    // The sets the GPU's encoder wrote with sample adaptive offsets on, and
    // the start of a picture coded on its own and of three coded from the
    // one before.
    let sps = parse_sps(&bytes(
        "42010101400000030090000003000003007ba002e080391c233e593924295a26a02020c010",
    ))
    .unwrap();
    let pps = parse_pps(&bytes("4401e073c089")).unwrap();
    for (slice, quantizer) in [
        ("2601af582ad0a79b6dfffa86cc82c156c0609161f7c71d86", 27),
        ("0201d0097d15802db29b3e8e1b5d59f28f86db1c94c9fc2f", 31),
        ("0201d0297d36fbe143d85a4a7f340000079e7a4a64906b4b", 29),
        ("0201d1417d067847c281c5809b6164d61a69f53608f1c8e7", 1),
    ] {
        assert_eq!(slice_quantizer(&bytes(slice), &pps, &sps), Some(quantizer));
    }
}

#[test]
fn a_sequence_says_how_its_samples_stand_for_colours() {
    // As streams are coded here, in limited range and in full.
    let ours = "42010101400000030090000003000003007ba002e080391c233e5ae490a548";
    assert_eq!(
        signal_of(&format!("{ours}9a8080830040")),
        Signal {
            full_range: false,
            matrix: 6
        }
    );
    assert_eq!(
        signal_of(&format!("{ours}9b8080830040")),
        Signal {
            full_range: true,
            matrix: 6
        }
    );
    // In ten bits a sample.
    assert_eq!(
        signal_of("42010102200000030090000003000003007ba00808081365ae490a5489b808083004"),
        Signal {
            full_range: true,
            matrix: 6
        }
    );
    // From another encoder, which says more before it.
    assert_eq!(
        signal_of(
            "42010101600000030090000003000003001ea020810596566924caf016e040402080000003008000000c84"
        ),
        Signal {
            full_range: true,
            matrix: 1
        }
    );
}

fn header(lsb: u32, idr: bool) -> SliceHeader {
    SliceHeader {
        nal_type: if idr { IDR_W_RADL } else { 1 },
        temporal_id: 0,
        pps_id: 0,
        slice_type: if idr { 2 } else { 1 },
        poc_lsb: lsb,
        set: ShortTermSet {
            before: if idr { Vec::new() } else { vec![(-1, true)] },
            ..ShortTermSet::default()
        },
        set_index: None,
        set_bits: 0,
        long_term: Vec::new(),
    }
}

#[test]
fn each_picture_refers_to_the_one_before_it_in_its_slot() {
    let mut references = References::default();
    let first = references.picture(&header(0, true), 8, 2).unwrap();
    assert_eq!((first.poc, first.slot, first.missing), (0, 0, false));
    let second = references.picture(&header(1, false), 8, 2).unwrap();
    assert_eq!((second.poc, second.slot), (1, 1));
    assert_eq!(second.before, [Some(0)]);
    let third = references.picture(&header(2, false), 8, 2).unwrap();
    assert_eq!((third.poc, third.slot), (2, 0));
    assert_eq!(third.before, [Some(1)]);
    assert!(!third.missing);
}

#[test]
fn the_count_carries_past_its_low_bits() {
    let mut references = References::default();
    references.picture(&header(0, true), 4, 2);
    let mut last = 0;
    for at in 1..40_u32 {
        last = references
            .picture(&header(at % 16, false), 4, 2)
            .unwrap()
            .poc;
    }
    assert_eq!(last, 39);
}

#[test]
fn a_picture_whose_reference_was_lost_says_so() {
    let mut references = References::default();
    references.picture(&header(0, true), 8, 2);
    let skipped = references.picture(&header(5, false), 8, 2).unwrap();
    assert!(skipped.missing);
    assert_eq!(skipped.before, [None]);
}

#[test]
fn a_new_idr_lets_go_of_everything() {
    let mut references = References::default();
    references.picture(&header(0, true), 8, 2);
    references.picture(&header(1, false), 8, 2);
    let idr = references.picture(&header(0, true), 8, 2).unwrap();
    assert_eq!((idr.poc, idr.slot), (0, 0));
    assert_eq!(idr.kept, []);
}

#[test]
fn a_set_predicted_from_another_moves_its_pictures() {
    let earlier = [ShortTermSet {
        before: vec![(-1, true), (-3, true)],
        ..ShortTermSet::default()
    }];
    // predicted, delta sign 1 and magnitude 1 (ue 0): -1, all kept and used.
    let bytes = [0b1_1_1_1_1_1_1_1];
    let mut bits = Bits::new(&bytes);
    let set = short_term_set(&mut bits, 1, 2, &earlier).unwrap().unwrap();
    assert!(set.predicted);
    assert_eq!(set.before, [(-1, true), (-2, true), (-4, true)]);
}

#[derive(Default)]
struct Writer(Vec<bool>);

impl Writer {
    fn put(&mut self, value: u32, count: u32) -> &mut Self {
        for at in (0..count).rev() {
            self.0.push(at < 32 && (value >> at) & 1 == 1);
        }
        self
    }

    fn flag(&mut self, on: bool) -> &mut Self {
        self.put(u32::from(on), 1)
    }

    fn golomb(&mut self, value: u32) -> &mut Self {
        let coded = u64::from(value) + 1;
        let width = 64 - coded.leading_zeros();
        self.put(0, width - 1);
        for at in (0..width).rev() {
            self.0.push((coded >> at) & 1 == 1);
        }
        self
    }

    fn unit(&self, kind: u8) -> Vec<u8> {
        let mut bits = self.0.clone();
        bits.push(true);
        while !bits.len().is_multiple_of(8) {
            bits.push(false);
        }
        let mut unit = vec![kind << 1, 1];
        let mut zeros = 0;
        for byte in bits.chunks(8) {
            let byte = byte
                .iter()
                .fold(0_u8, |byte, &bit| byte << 1 | u8::from(bit));
            if zeros >= 2 && byte <= 3 {
                unit.push(3);
                zeros = 0;
            }
            unit.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        unit
    }
}

struct Fields {
    sub_layers_minus1: u32,
    id: u32,
    crop: Option<[u32; 4]>,
    log2_max_poc_lsb_minus4: u32,
    max_dec_minus1: u32,
    blocks: [u32; 4],
    sets: (u32, fn(&mut Writer)),
    long_term_present: bool,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            sub_layers_minus1: 0,
            id: 0,
            crop: None,
            log2_max_poc_lsb_minus4: 4,
            max_dec_minus1: 4,
            blocks: [0, 1, 0, 0],
            sets: (0, |_| {}),
            long_term_present: false,
        }
    }
}

impl Fields {
    fn sps(&self) -> Vec<u8> {
        let mut bits = Writer::default();
        bits.put(0, 4).put(self.sub_layers_minus1, 3).flag(true);
        // The profile, tier and level of a single layer.
        bits.put(0, 96);
        bits.golomb(self.id).golomb(1).golomb(64).golomb(64);
        if let Some([left, right, top, bottom]) = self.crop {
            bits.flag(true)
                .golomb(left)
                .golomb(right)
                .golomb(top)
                .golomb(bottom);
        } else {
            bits.flag(false);
        }
        bits.golomb(0)
            .golomb(0)
            .golomb(self.log2_max_poc_lsb_minus4);
        bits.flag(true)
            .golomb(self.max_dec_minus1)
            .golomb(0)
            .golomb(0);
        for size in self.blocks {
            bits.golomb(size);
        }
        bits.golomb(0).golomb(0);
        // No scaling lists, AMP, SAO or PCM.
        bits.put(0, 4);
        bits.golomb(self.sets.0);
        (self.sets.1)(&mut bits);
        bits.flag(self.long_term_present);
        if self.long_term_present {
            bits.golomb(0);
        }
        // No temporal prediction, smoothing, or usability information.
        bits.put(0, 3);
        bits.unit(SPS)
    }
}

fn pps(id: u32, sps_id: u32, tiles: Option<(u32, u32)>) -> Vec<u8> {
    let mut bits = Writer::default();
    bits.golomb(id).golomb(sps_id).put(0, 2 + 3 + 2);
    bits.golomb(0).golomb(0).golomb(0).put(0, 3);
    bits.golomb(0)
        .golomb(0)
        .put(0, 4)
        .flag(tiles.is_some())
        .flag(false);
    if let Some((columns, rows)) = tiles {
        bits.golomb(columns).golomb(rows).flag(true).flag(false);
    }
    bits.put(0, 4).golomb(0).flag(false);
    bits.unit(PPS)
}

fn sixteen_back(bits: &mut Writer) {
    bits.golomb(16).golomb(0);
    for _ in 0..16 {
        bits.golomb(0).flag(true);
    }
}

fn predicted_one_more(bits: &mut Writer) {
    bits.flag(true).flag(true).golomb(0);
    for _ in 0..=16 {
        bits.flag(true);
    }
}

fn out_of_range<T: std::fmt::Debug>(read: Result<T, H265Error>) -> &'static str {
    match read {
        Err(H265Error::OutOfRange(name)) => name,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_sets_made_up_here_read() {
    let sps = parse_sps(&Fields::default().sps()).unwrap();
    assert_eq!((sps.width, sps.log2_max_poc_lsb_minus4), (64, 4));
    let sps = parse_sps(
        &Fields {
            sets: (1, sixteen_back),
            ..Fields::default()
        }
        .sps(),
    )
    .unwrap();
    assert_eq!(sps.short_term_sets[0].before.len(), 16);
    assert_eq!(parse_pps(&pps(63, 15, Some((19, 21)))).unwrap().id, 63);
}

#[test]
fn more_sub_layers_than_seven_are_refused() {
    let mut vps = Writer::default();
    vps.put(0, 4)
        .put(3, 2)
        .put(0, 6)
        .put(7, 3)
        .flag(true)
        .put(0xffff, 16);
    vps.put(0, 96 + 14 + 2)
        .flag(false)
        .golomb(0)
        .golomb(0)
        .golomb(0);
    assert_eq!(
        out_of_range(parse_vps(&vps.unit(VPS))),
        "vps_max_sub_layers_minus1"
    );
    let sps = Fields {
        sub_layers_minus1: 7,
        ..Fields::default()
    };
    assert_eq!(
        out_of_range(parse_sps(&sps.sps())),
        "sps_max_sub_layers_minus1"
    );
}

#[test]
fn a_set_predicted_past_sixteen_pictures_is_refused() {
    let sps = Fields {
        sets: (2, |bits| {
            sixteen_back(bits);
            predicted_one_more(bits);
        }),
        ..Fields::default()
    };
    assert_eq!(out_of_range(parse_sps(&sps.sps())), "NumDeltaPocs");

    // The same, coded in a slice header.
    let sps = parse_sps(
        &Fields {
            sets: (1, sixteen_back),
            ..Fields::default()
        }
        .sps(),
    )
    .unwrap();
    let pps = parse_pps(&pps(0, 0, None)).unwrap();
    let mut slice = Writer::default();
    slice.flag(true).golomb(0).golomb(1).put(0, 8).flag(false);
    slice.flag(true).flag(true).golomb(0).golomb(0);
    for _ in 0..=16 {
        slice.flag(true);
    }
    let read = parse_slice(&slice.unit(1), |_| Some((pps.clone(), sps.clone())));
    assert_eq!(out_of_range(read), "NumDeltaPocs");

    let steps = Fields {
        sets: (1, |bits| {
            bits.golomb(1).golomb(0).golomb(1 << 15).flag(true);
        }),
        ..Fields::default()
    };
    assert_eq!(out_of_range(parse_sps(&steps.sps())), "delta_poc_s0_minus1");
    let moved = Fields {
        sets: (2, |bits| {
            bits.golomb(1).golomb(0).golomb(0).flag(true);
            bits.flag(true).flag(false).golomb(1 << 15);
        }),
        ..Fields::default()
    };
    assert_eq!(
        out_of_range(parse_sps(&moved.sps())),
        "abs_delta_rps_minus1"
    );
}

#[test]
fn more_tiles_than_a_decoder_holds_are_refused() {
    assert_eq!(
        out_of_range(parse_pps(&pps(0, 0, Some((20, 0))))),
        "num_tile_columns_minus1"
    );
    assert_eq!(
        out_of_range(parse_pps(&pps(0, 0, Some((0, 22))))),
        "num_tile_rows_minus1"
    );
}

#[test]
fn a_count_of_pictures_past_sixteen_bits_is_refused() {
    let sps = Fields {
        log2_max_poc_lsb_minus4: 13,
        ..Fields::default()
    };
    assert_eq!(
        out_of_range(parse_sps(&sps.sps())),
        "log2_max_pic_order_cnt_lsb_minus4"
    );
    let sps = Fields {
        max_dec_minus1: 16,
        ..Fields::default()
    };
    assert_eq!(
        out_of_range(parse_sps(&sps.sps())),
        "max_dec_pic_buffering_minus1"
    );
}

#[test]
fn ids_past_their_range_are_refused() {
    let sps = Fields {
        id: 16,
        ..Fields::default()
    };
    assert_eq!(
        out_of_range(parse_sps(&sps.sps())),
        "sps_seq_parameter_set_id"
    );
    assert_eq!(
        out_of_range(parse_pps(&pps(64, 0, None))),
        "pps_pic_parameter_set_id"
    );
    assert_eq!(
        out_of_range(parse_pps(&pps(0, 16, None))),
        "pps_seq_parameter_set_id"
    );
}

#[test]
fn block_sizes_out_of_range_are_refused() {
    for (blocks, name) in [
        ([0, 4, 0, 0], "log2_diff_max_min_luma_coding_block_size"),
        ([0, 0, 0, 0], "log2_diff_max_min_luma_coding_block_size"),
        ([0, 1, 1, 0], "log2_min_luma_transform_block_size_minus2"),
        ([1, 2, 0, 4], "log2_diff_max_min_luma_transform_block_size"),
    ] {
        let sps = Fields {
            blocks,
            ..Fields::default()
        };
        assert_eq!(out_of_range(parse_sps(&sps.sps())), name, "{blocks:?}");
    }
}

#[test]
fn steps_are_told_between_neighbours() {
    let steps = ShortTermSet::steps_minus1(&[(-1, true), (-3, true)]);
    assert_eq!(&steps[..2], [0, 1]);
    assert_eq!(ShortTermSet::used_bits(&[(-1, true), (-3, false)]), 1);
}

#[test]
fn conformance_crop_past_picture_size_is_refused() {
    for crop in [
        [20, 12, 0, 0],
        [0, 0, 16, 16],
        [u32::MAX - 1, 2, 0, 0],
        [0, 0, u32::MAX - 1, 2],
    ] {
        let sps = Fields {
            crop: Some(crop),
            ..Fields::default()
        };
        assert_eq!(
            out_of_range(parse_sps(&sps.sps())),
            "conformance_window",
            "{crop:?}"
        );
    }
}

#[test]
fn large_signed_golomb_and_long_term_cycle_do_not_overflow() {
    let sps = parse_sps(
        &Fields {
            long_term_present: true,
            ..Fields::default()
        }
        .sps(),
    )
    .expect("SPS parses");
    let pps = parse_pps(&pps(0, 0, None)).expect("PPS parses");

    // IDR I-slice with signed Golomb code 0x8000_0000 (se(v) = -1_073_741_824).
    let mut neg_qp = Writer::default();
    neg_qp
        .flag(true)
        .flag(false)
        .golomb(0)
        .golomb(2)
        .golomb(0x8000_0000);
    assert_eq!(
        slice_quantizer(&neg_qp.unit(IDR_W_RADL), &pps, &sps),
        Some(26 - 1_073_741_824)
    );

    // IDR I-slice with signed Golomb code 0xFFFF_FFFD (se(v) = i32::MAX) overflows 26 + delta.
    let mut max_qp = Writer::default();
    max_qp
        .flag(true)
        .flag(false)
        .golomb(0)
        .golomb(2)
        .golomb(0xFFFF_FFFD);
    assert_eq!(slice_quantizer(&max_qp.unit(IDR_W_RADL), &pps, &sps), None);

    // Non-IDR slice with two coded long-term entries whose MSB cycles overflow u32.
    let mut lt_slice = Writer::default();
    lt_slice
        .flag(true)
        .golomb(0)
        .golomb(1)
        .put(0, 8)
        .flag(false)
        .golomb(0)
        .golomb(0)
        .golomb(2)
        .put(0, 8)
        .flag(true)
        .flag(true)
        .golomb(0x8000_0000)
        .put(0, 8)
        .flag(true)
        .flag(true)
        .golomb(0x8000_0000);
    assert_eq!(
        out_of_range(parse_slice(&lt_slice.unit(1), |_| Some((
            pps.clone(),
            sps.clone()
        )))),
        "delta_poc_msb_cycle_lt"
    );

    // Extreme POC deltas and long-term MSB cycles in References::picture must not panic.
    let mut refs = References {
        previous_poc: i32::MAX - 10,
        kept: Vec::new(),
        started: true,
    };
    let header = SliceHeader {
        nal_type: 1,
        temporal_id: 0,
        pps_id: 0,
        slice_type: 1,
        poc_lsb: 1,
        set: ShortTermSet {
            before: vec![(i32::MIN, true)],
            after: vec![(i32::MAX, true)],
            ..ShortTermSet::default()
        },
        set_index: None,
        set_bits: 0,
        long_term: vec![LongTerm {
            poc_lsb: 0,
            used: true,
            msb_cycle: Some(u32::MAX),
        }],
    };
    assert_eq!(refs.picture(&header, 8, 4), None);

    let mut refs_ok = References {
        previous_poc: 100,
        kept: Vec::new(),
        started: true,
    };
    let pic = refs_ok
        .picture(&header, 8, 4)
        .expect("valid POC with overflowing ref deltas reports missing");
    assert!(pic.missing);
    assert_eq!(pic.before, vec![None]);
    assert_eq!(pic.after, vec![None]);
    assert_eq!(pic.long_term, vec![None]);
}

#[test]
fn parse_sps_rejects_zero_or_oversized_dimensions_and_slice_caps_long_term() {
    let build_sps_with_size = |width: u32, height: u32| {
        let mut bits = Writer::default();
        bits.put(0, 4).put(0, 3).flag(true).put(0, 96);
        bits.golomb(0)
            .golomb(1)
            .golomb(width)
            .golomb(height)
            .flag(false)
            .golomb(0)
            .golomb(0)
            .golomb(4)
            .flag(true)
            .golomb(4)
            .golomb(0)
            .golomb(0);
        for size in [0, 1, 0, 0] {
            bits.golomb(size);
        }
        bits.golomb(0)
            .golomb(0)
            .flag(false)
            .flag(false)
            .flag(false)
            .flag(false)
            .golomb(0)
            .flag(false)
            .flag(false)
            .flag(false)
            .flag(false);
        bits.unit(SPS)
    };

    for (width, height) in [
        (0, 64),
        (64, 0),
        (16385, 64),
        (64, 16385),
        (0xFFFF_FFF0, 64),
    ] {
        assert_eq!(
            out_of_range(parse_sps(&build_sps_with_size(width, height))),
            "pic_size_in_luma_samples",
            "dims=({width}, {height})"
        );
    }

    let sps = parse_sps(
        &Fields {
            long_term_present: true,
            ..Fields::default()
        }
        .sps(),
    )
    .expect("valid SPS");
    let pps = parse_pps(&pps(0, 0, None)).expect("valid PPS");
    let mut lt_slice = Writer::default();
    lt_slice
        .flag(true)
        .golomb(0)
        .golomb(1)
        .put(0, 8)
        .flag(false)
        .golomb(0)
        .golomb(0)
        .golomb(17);
    assert_eq!(
        out_of_range(parse_slice(&lt_slice.unit(1), |_| Some((
            pps.clone(),
            sps.clone()
        )))),
        "num_long_term_pics"
    );
}
