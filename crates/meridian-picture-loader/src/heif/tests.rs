use super::*;

fn boxed(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(8 + body.len()).expect("a small box");
    [&size.to_be_bytes()[..], &kind, body].concat()
}

fn located(offset_size: u8) -> Vec<u8> {
    let mut iloc = vec![0, 0, 0, 0, offset_size << 4 | 4, 0, 0, 1, 0, 1, 0, 0, 0, 1];
    iloc.extend(std::iter::repeat_n(0, usize::from(offset_size)));
    iloc.extend([0, 0, 0, 16]);
    boxed(
        *b"meta",
        &[&[0, 0, 0, 0], &boxed(*b"iloc", &iloc)[..]].concat(),
    )
}

#[test]
fn item_locations_take_numbers_of_no_size_but_0_4_and_8() {
    assert!(matches!(
        File::read(&located(9)).err(),
        Some(HeifError::FieldSize(9))
    ));
    assert!(matches!(
        File::read(&located(4)).err(),
        Some(HeifError::NoPrimary)
    ));
    assert!(matches!(
        Reader::new(&[0; 9]).number(9),
        Err(HeifError::FieldSize(9))
    ));
}

fn write_ue(bits: &mut Vec<u8>, value: u32) {
    let code = u64::from(value) + 1;
    let len = 64 - code.leading_zeros();
    for _ in 0..(len - 1) {
        bits.push(0);
    }
    for shift in (0..len).rev() {
        bits.push(((code >> shift) & 1) as u8);
    }
}

fn synthetic_sps(chroma_format: u32, width: u32, height: u32) -> Vec<u8> {
    let mut bits = Vec::new();
    // vps_id (4) + max_sub_layers_minus1 (3) + temporal_nesting (1)
    bits.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    // general_profile_tier_level: 11 bytes + general_level_idc (1 byte) = 96 bits
    bits.extend(std::iter::repeat_n(0u8, 96));
    write_ue(&mut bits, 0);
    write_ue(&mut bits, chroma_format);
    if chroma_format == 3 {
        bits.push(0);
    }
    write_ue(&mut bits, width);
    write_ue(&mut bits, height);
    let mut nal = vec![meridian_media::h265::SPS << 1, 1];
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for (i, &bit) in chunk.iter().enumerate() {
            byte |= bit << (7 - i);
        }
        nal.push(byte);
    }
    nal
}

#[test]
fn hevc_sps_precheck_refuses_oversized_and_allows_monochrome_within_budget() {
    let small_alpha = synthetic_sps(0, 512, 512);
    assert!(check_hevc_sps(&small_alpha, 1, 1_000_000).is_ok());

    let bomb = synthetic_sps(1, 32_768, 32_768);
    assert!(matches!(
        check_hevc_sps(&bomb, 1, 1_000_000),
        Err(HeifError::Size {
            width: 32_768,
            height: 32_768
        })
    ));
}

fn ispe_box(width: u32, height: u32) -> Vec<u8> {
    let mut body = vec![0, 0, 0, 0];
    body.extend(width.to_be_bytes());
    body.extend(height.to_be_bytes());
    boxed(*b"ispe", &body)
}

fn heif_with_ispe(width: u32, height: u32) -> Vec<u8> {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let infe = boxed(*b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'h', b'v', b'c', b'1']);
    let iinf = boxed(*b"iinf", &[&[0, 0, 0, 0, 0, 1][..], &infe].concat());
    let ipco = boxed(*b"ipco", &ispe_box(width, height));
    let ipma = boxed(*b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1]);
    let iprp = boxed(*b"iprp", &[ipco, ipma].concat());
    boxed(*b"meta", &[&[0, 0, 0, 0][..], &pitm, &iinf, &iprp].concat())
}

fn heif_with_grid(width: u32, height: u32, columns: u8, tile_size: (u32, u32)) -> Vec<u8> {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let grid_infe = boxed(*b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'g', b'r', b'i', b'd']);
    let tile_infe = boxed(*b"infe", &[2, 0, 0, 0, 0, 2, 0, 0, b'h', b'v', b'c', b'1']);
    let iinf = boxed(
        *b"iinf",
        &[&[0, 0, 0, 0, 0, 2][..], &grid_infe, &tile_infe].concat(),
    );
    let mut grid_body = vec![0, 1, 0, columns - 1];
    grid_body.extend(width.to_be_bytes());
    grid_body.extend(height.to_be_bytes());
    let idat = boxed(*b"idat", &grid_body);
    let iloc = boxed(
        *b"iloc",
        &[
            1, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 12,
        ],
    );
    let mut dimg_body = vec![0, 1];
    dimg_body.extend(u16::from(columns).to_be_bytes());
    for _ in 0..columns {
        dimg_body.extend([0, 2]);
    }
    let dimg = boxed(*b"dimg", &dimg_body);
    let iref = boxed(*b"iref", &[&[0, 0, 0, 0][..], &dimg].concat());
    let ipco = boxed(*b"ipco", &ispe_box(tile_size.0, tile_size.1));
    let ipma = boxed(*b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 1, 1]);
    let iprp = boxed(*b"iprp", &[ipco, ipma].concat());
    boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &iinf, &iloc, &idat, &iref, &iprp].concat(),
    )
}

#[test]
fn ispe_and_grid_reject_overflowing_and_zero_dimensions() {
    for (width, height) in [(0x8000_0000, 0x8000_0000), (0, 1), (1, 0)] {
        assert!(
            matches!(
                decode(&heif_with_ispe(width, height), 1),
                Err(DecodeError::Decode(HeifError::Size {
                    width: got_width,
                    height: got_height,
                })) if got_width == width && got_height == height
            ),
            "ispe {width}x{height} should be rejected"
        );
        assert!(
            matches!(
                decode(&heif_with_grid(width, height, 1, (64, 64)), 1),
                Err(DecodeError::Decode(HeifError::Size {
                    width: got_width,
                    height: got_height,
                })) if got_width == width && got_height == height
            ),
            "grid {width}x{height} should be rejected"
        );
    }
}

#[test]
fn grid_rejects_overflowing_tile_offset() {
    assert!(matches!(
        decode(&heif_with_grid(64, 64, 3, (0x8000_0000, 64)), 1),
        Err(DecodeError::Decode(HeifError::GridWidth))
    ));
}

#[test]
fn grid_rejects_zero_and_out_of_bounds_tile_dimensions() {
    assert!(matches!(
        decode(&heif_with_grid(64, 64, 2, (0x4000_0000, 64)), 1),
        Err(DecodeError::Decode(HeifError::GridWidth))
    ));
    assert!(matches!(
        decode(&heif_with_grid(64, 64, 2, (0, 64)), 1),
        Err(DecodeError::Decode(HeifError::Size {
            width: 0,
            height: 64,
        }))
    ));
}

#[test]
fn item_extents_cannot_amplify_past_source_size() {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let mut iloc = vec![0, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 0, 0, 4];
    for _ in 0..4 {
        iloc.extend([0, 0, 0, 0, 0, 0, 0, 0]);
    }
    let meta = boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &boxed(*b"iloc", &iloc)].concat(),
    );
    let file = File::read(&meta).expect("valid meta box");
    assert!(
        matches!(file.bytes(1), Err(HeifError::Bytes(_))),
        "repeated full-file extents should be rejected"
    );
}

#[test]
fn read_locations_rejects_zero_length_multiple_extents() {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    // version=0, offset_size=0, length_size=0, base_size=0, count=1,
    // item_id=1, data_ref=0, extent_count=4 (0 bytes per extent).
    let iloc = [0, 0, 0, 0, 0x00, 0x00, 0, 1, 0, 1, 0, 0, 0, 4];
    let meta = boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &boxed(*b"iloc", &iloc)].concat(),
    );
    assert!(
        matches!(File::read(&meta), Err(HeifError::ZeroLengthExtents)),
        "length_size=0 with multiple extents must be rejected"
    );
}

#[test]
fn read_locations_caps_total_extents() {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let item_count: u16 = 16_385;
    let mut iloc = vec![0, 0, 0, 0, 0x00, 0x00];
    iloc.extend(item_count.to_be_bytes());
    for id in 1..=item_count {
        iloc.extend(id.to_be_bytes());
        iloc.extend([0, 0]);
        iloc.extend(1_u16.to_be_bytes());
    }
    let meta = boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &boxed(*b"iloc", &iloc)].concat(),
    );
    assert!(
        matches!(File::read(&meta), Err(HeifError::TooManyExtents)),
        "total iloc extents above cap must be rejected"
    );
}

#[test]
fn blank_rejects_zero_and_overflowing_dimensions() {
    for (width, height) in [(0, 1), (1, 0), (0x8000_0000, 0x8000_0000)] {
        assert!(
            matches!(
                blank((width, height)),
                Err(HeifError::Size {
                    width: got_width,
                    height: got_height,
                }) if got_width == width && got_height == height
            ),
            "blank {width}x{height} should be rejected"
        );
    }
}
#[test]
fn iloc_rejects_excessive_zero_extent_items() {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let item_count: u32 = 16_385;
    // version=2, offset_size=0, length_size=0, base_size=0, index_size=0.
    let mut iloc = vec![2, 0, 0, 0, 0, 0];
    iloc.extend(item_count.to_be_bytes());
    for id in 1..=item_count {
        iloc.extend(id.to_be_bytes());
        iloc.extend([0, 0, 0, 0, 0, 0]);
    }
    let meta = boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &boxed(*b"iloc", &iloc)].concat(),
    );
    assert!(
        File::read(&meta).is_err(),
        "version-2 iloc with >16384 zero-extent items must be rejected"
    );
}

#[test]
fn ipma_rejects_repeated_transform_properties_on_primary() {
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let irot = boxed(*b"irot", &[1]);
    let ipco = boxed(*b"ipco", &irot);

    // 65 associations to item 1 must fail at container parse time.
    let mut many_ipma = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 65];
    many_ipma.extend(std::iter::repeat_n(1_u8, 65));
    let many_iprp = boxed(
        *b"iprp",
        &[ipco.clone(), boxed(*b"ipma", &many_ipma)].concat(),
    );
    let many_meta = boxed(*b"meta", &[&[0, 0, 0, 0][..], &pitm, &many_iprp].concat());
    assert!(
        File::read(&many_meta).is_err(),
        "item with >64 property associations must be rejected"
    );

    // Even two irot transforms on one item must be rejected when applying transforms.
    let dup_ipma = boxed(*b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 1, 1]);
    let dup_iprp = boxed(*b"iprp", &[ipco, dup_ipma].concat());
    let dup_meta = boxed(*b"meta", &[&[0, 0, 0, 0][..], &pitm, &dup_iprp].concat());
    let file = File::read(&dup_meta).expect("two associations parse");
    let picture = blank((2, 2)).expect("2x2 blank");
    assert!(
        file.apply_transforms(1, picture).is_err(),
        "duplicate irot transform on primary must be rejected"
    );
}

#[test]
fn grid_rejects_excessive_tile_count() {
    let rows: u8 = 65;
    let cols: u8 = 65;
    let count = u16::from(rows) * u16::from(cols);
    let pitm = boxed(*b"pitm", &[0, 0, 0, 0, 0, 1]);
    let grid_infe = boxed(*b"infe", &[2, 0, 0, 0, 0, 1, 0, 0, b'g', b'r', b'i', b'd']);
    let tile_infe = boxed(*b"infe", &[2, 0, 0, 0, 0, 2, 0, 0, b'h', b'v', b'c', b'1']);
    let iinf = boxed(
        *b"iinf",
        &[&[0, 0, 0, 0, 0, 2][..], &grid_infe, &tile_infe].concat(),
    );
    let mut grid_body = vec![0, 1, rows - 1, cols - 1];
    grid_body.extend(u32::from(cols).to_be_bytes());
    grid_body.extend(u32::from(rows).to_be_bytes());
    let idat = boxed(*b"idat", &grid_body);
    let iloc = boxed(
        *b"iloc",
        &[
            1, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 12,
        ],
    );
    let mut dimg_body = vec![0, 1];
    dimg_body.extend(count.to_be_bytes());
    for _ in 0..count {
        dimg_body.extend([0, 2]);
    }
    let dimg = boxed(*b"dimg", &dimg_body);
    let iref = boxed(*b"iref", &[&[0, 0, 0, 0][..], &dimg].concat());
    let ipco = boxed(*b"ipco", &ispe_box(1, 1));
    let ipma = boxed(*b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 1, 1]);
    let iprp = boxed(*b"iprp", &[ipco, ipma].concat());
    let data = boxed(
        *b"meta",
        &[&[0, 0, 0, 0][..], &pitm, &iinf, &iloc, &idat, &iref, &iprp].concat(),
    );

    let Err(err) = decode(&data, 1) else {
        panic!("65x65 grid must fail");
    };
    assert!(
        err.to_string().contains("tile limit"),
        "expected tile-limit rejection before decoding tiles, got: {err}"
    );
}
