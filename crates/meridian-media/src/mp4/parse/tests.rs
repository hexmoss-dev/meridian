use super::*;

fn boxed(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    [
        &u32::try_from(body.len() + 8).unwrap().to_be_bytes()[..],
        &kind,
        body,
    ]
    .concat()
}

fn entry_codec(kind: [u8; 4], children: &[u8]) -> Result<Option<AudioCodec>, Mp4Error> {
    let mut body = vec![0u8; 16];
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&16u16.to_be_bytes());
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&(44_100u32 << 16).to_be_bytes());
    body.extend_from_slice(children);
    Ok(match parse_audio_entry(kind, &body)? {
        TrackKind::Audio(descriptor) => Some(descriptor.codec),
        _ => None,
    })
}

fn esds(object_type: u8, specific: &[u8]) -> Vec<u8> {
    let mut config = vec![
        0x04,
        u8::try_from(13 + 2 + specific.len()).unwrap(),
        object_type,
    ];
    config.extend_from_slice(&[0; 12]);
    config.extend_from_slice(&[0x05, u8::try_from(specific.len()).unwrap()]);
    config.extend_from_slice(specific);
    let mut descriptor = vec![0x03, u8::try_from(3 + config.len()).unwrap(), 0, 1, 0];
    descriptor.extend_from_slice(&config);
    boxed(*b"esds", &[&[0u8; 4][..], &descriptor].concat())
}

#[test]
fn sample_entries_and_object_types_name_their_codecs() {
    assert_eq!(entry_codec(*b".mp3", &[]).unwrap(), Some(AudioCodec::Mp3));
    assert_eq!(entry_codec(*b"ac-3", &[]).unwrap(), Some(AudioCodec::Ac3));
    assert_eq!(
        entry_codec(*b"mp4a", &esds(0x6b, &[])).unwrap(),
        Some(AudioCodec::Mp3)
    );
    assert_eq!(
        entry_codec(*b"mp4a", &esds(0x40, &[0x12, 0x08])).unwrap(),
        Some(AudioCodec::Aac {
            config: vec![0x12, 0x08],
        })
    );
    assert_eq!(entry_codec(*b"mp4a", &esds(0x20, &[])).unwrap(), None);
    let dfla = boxed(
        *b"dfLa",
        &[&[0u8; 4][..], &[0x80, 0, 0, 34], &[5; 34]].concat(),
    );
    assert_eq!(
        entry_codec(*b"fLaC", &dfla).unwrap(),
        Some(AudioCodec::Flac {
            stream_info: vec![5; 34],
        })
    );
    assert!(matches!(
        entry_codec(*b"fLaC", &[]),
        Err(Mp4Error::Malformed(_))
    ));
    assert!(matches!(
        entry_codec(*b"alac", &[]),
        Err(Mp4Error::Malformed(_))
    ));
}

#[test]
fn dops_multistream_builds_little_endian_opus_head() {
    let mut dops = vec![0u8, 6];
    dops.extend_from_slice(&312u16.to_be_bytes());
    dops.extend_from_slice(&48_000u32.to_be_bytes());
    dops.extend_from_slice(&(-128i16).to_be_bytes());
    dops.extend_from_slice(&[1, 4, 2, 0, 4, 1, 2, 3, 5]);
    let box_bytes = boxed(*b"dOps", &dops);
    let Some(AudioCodec::OpusMultistream { head }) =
        entry_codec(*b"Opus", &box_bytes).expect("dOps parses")
    else {
        panic!("expected OpusMultistream");
    };
    assert_eq!(&head[..8], b"OpusHead");
    assert_eq!(head[8], 1);
    assert_eq!(head[9], 6);
    assert_eq!(u16::from_le_bytes([head[10], head[11]]), 312);
    assert_eq!(
        u32::from_le_bytes([head[12], head[13], head[14], head[15]]),
        48_000
    );
    assert_eq!(i16::from_le_bytes([head[16], head[17]]), -128);
    assert_eq!(&head[18..], &[1, 4, 2, 0, 4, 1, 2, 3, 5]);
}
