use super::*;

#[test]
fn opus_voip_roundtrip_and_plc() {
    let mut enc = OpusEncoder::new(48_000, 1, OpusPreset::Voip, 32_000).expect("encoder");
    let mut dec = OpusDecoder::new(48_000, 1).expect("decoder");
    let pcm: Vec<f32> = (0..960).map(|i| (i as f32 * 0.05).sin() * 0.25).collect();
    let packet = enc.encode(&pcm).expect("encoded");
    assert_ne!(packet, [] as [u8; 0]);

    let mut decoded = Vec::new();
    let frames = dec.decode(&packet, &mut decoded).expect("decoded");
    assert_eq!(frames, 960);
    assert_eq!(decoded.len(), 960);

    let mut plc = Vec::new();
    let plc_frames = dec.decode_plc(960, &mut plc).expect("plc");
    assert_eq!(plc_frames, 960);
    assert_eq!(plc.len(), 960);

    let packet2 = enc.encode(&pcm).expect("encoded second");
    let mut fec = Vec::new();
    let fec_frames = dec.decode_fec(&packet2, 960, &mut fec).expect("fec");
    assert_eq!(fec_frames, 960);
    assert_eq!(fec.len(), 960);
}

#[test]
fn rejects_invalid_channel_count() {
    assert!(matches!(
        OpusEncoder::new(48_000, 6, OpusPreset::Voip, 32_000),
        Err(OpusError::Channels(6))
    ));
}
