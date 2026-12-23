use super::*;
use crate::h265::parse_sps;

#[test]
fn a_sequence_of_ten_bits_is_told_to_the_decoder_as_ten_bits() {
    // As the encoder here writes Main 10, 256 by 128.
    let hex = "42010102200000030090000003000003007ba00808081365ae490a5489b808083004";
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or_default())
        .collect();
    let read = parse_sps(&bytes).expect("the sequence parses");
    let told = std_sps(
        &read,
        &tier_level(read.profile),
        &buffer_manager(&read.buffering),
        &[],
        &long_term(&read),
    );
    assert_eq!(
        (told.bit_depth_luma_minus8, told.bit_depth_chroma_minus8),
        (2, 2)
    );
}
