use crate::{container::VideoCodec, nal::ParameterSets};

use super::{
    super::{AudioCodec, Mp4Error, boxes::Cursor, flac_stream_info},
    AudioDescriptor, TrackKind, VideoDescriptor,
};

/// Maximum codec configuration payload (64 KiB).
const MAX_CONFIG_BYTES: usize = 64 << 10;
/// Maximum descriptor nesting depth in `esds` to prevent stack overflow.
const MAX_DESCRIPTOR_DEPTH: usize = 16;
const ANNEX_B_START_CODE: [u8; 4] = [0, 0, 0, 1];

fn parse_video_children(
    codec: VideoCodec,
    cursor: &mut Cursor<'_>,
) -> Result<(u8, ParameterSets, Vec<u8>), Mp4Error> {
    let mut nal_length_size = if codec.as_nal_codec().is_some() {
        4u8
    } else {
        0u8
    };
    let mut parameter_sets = ParameterSets::default();
    let mut parameter_sets_annex_b = Vec::new();
    while let Some((child_kind, child_body)) = cursor.next_child()? {
        match (codec, &child_kind) {
            (VideoCodec::H264, b"avcC") => {
                (nal_length_size, parameter_sets, parameter_sets_annex_b) = parse_avcc(child_body)?;
            }
            (VideoCodec::H265, b"hvcC") => {
                (nal_length_size, parameter_sets, parameter_sets_annex_b) = parse_hvcc(child_body)?;
            }
            _ => {}
        }
    }
    Ok((nal_length_size, parameter_sets, parameter_sets_annex_b))
}

pub(super) fn parse_video_entry(kind: [u8; 4], body: &[u8]) -> Result<TrackKind, Mp4Error> {
    let codec = match &kind {
        b"avc1" | b"avc3" => VideoCodec::H264,
        b"hvc1" | b"hev1" => VideoCodec::H265,
        b"av01" => VideoCodec::Av1,
        b"vp09" => VideoCodec::Vp9,
        b"vp08" => VideoCodec::Vp8,
        _ => return Ok(TrackKind::Other),
    };
    let mut cursor = Cursor::new(body);
    cursor.skip(24)?;
    let width = u32::from(cursor.u16()?);
    let height = u32::from(cursor.u16()?);
    cursor.skip(50)?;
    let (nal_length_size, parameter_sets, parameter_sets_annex_b) =
        parse_video_children(codec, &mut cursor)?;
    let (width, height) = if width == 0 || height == 0 {
        codec
            .as_nal_codec()
            .and_then(|nal_codec| {
                parameter_sets
                    .sps
                    .as_deref()
                    .and_then(|sps| crate::nal::size(nal_codec, sps))
            })
            .unwrap_or((width, height))
    } else {
        (width, height)
    };
    Ok(TrackKind::Video(VideoDescriptor {
        codec,
        width,
        height,
        nal_length_size,
        parameter_sets,
        parameter_sets_annex_b,
    }))
}

pub(crate) fn parse_avcc(body: &[u8]) -> Result<(u8, ParameterSets, Vec<u8>), Mp4Error> {
    let mut cursor = Cursor::new(body);
    cursor.skip(4)?;
    let length_size = (cursor.u8()? & 0x03) + 1;
    let sps_count = cursor.u8()? & 0x1f;
    let mut sets = ParameterSets::default();
    let mut annex_b = Vec::new();
    for _ in 0..sps_count {
        let len = usize::from(cursor.u16()?);
        let sps = cursor.take(len)?;
        if sets.sps.is_none() {
            sets.sps = Some(sps.to_vec());
        }
        append_param_unit(&mut annex_b, sps)?;
    }
    if cursor.remaining() > 0 {
        let pps_count = cursor.u8()?;
        for _ in 0..pps_count {
            let len = usize::from(cursor.u16()?);
            let pps = cursor.take(len)?;
            if sets.pps.is_none() {
                sets.pps = Some(pps.to_vec());
            }
            append_param_unit(&mut annex_b, pps)?;
        }
    }
    Ok((length_size, sets, annex_b))
}

pub(crate) fn parse_hvcc(body: &[u8]) -> Result<(u8, ParameterSets, Vec<u8>), Mp4Error> {
    let mut cursor = Cursor::new(body);
    cursor.skip(21)?;
    let length_size = (cursor.u8()? & 0x03) + 1;
    let arrays = cursor.u8()?;
    let mut sets = ParameterSets::default();
    let mut annex_b = Vec::new();
    for _ in 0..arrays {
        let nal_type = cursor.u8()? & 0x3f;
        let count = cursor.u16()?;
        for _ in 0..count {
            let len = usize::from(cursor.u16()?);
            let unit = cursor.take(len)?;
            match nal_type {
                32 => {
                    if sets.vps.is_none() {
                        sets.vps = Some(unit.to_vec());
                    }
                    append_param_unit(&mut annex_b, unit)?;
                }
                33 => {
                    if sets.sps.is_none() {
                        sets.sps = Some(unit.to_vec());
                    }
                    append_param_unit(&mut annex_b, unit)?;
                }
                34 => {
                    if sets.pps.is_none() {
                        sets.pps = Some(unit.to_vec());
                    }
                    append_param_unit(&mut annex_b, unit)?;
                }
                _ => {}
            }
        }
    }
    Ok((length_size, sets, annex_b))
}

fn append_param_unit(out: &mut Vec<u8>, unit: &[u8]) -> Result<(), Mp4Error> {
    if out.len().saturating_add(4 + unit.len()) > MAX_CONFIG_BYTES {
        return Err(Mp4Error::Limit("video parameter sets exceed 64 KiB limit"));
    }
    out.extend_from_slice(&ANNEX_B_START_CODE);
    out.extend_from_slice(unit);
    Ok(())
}

fn flac_sample_rate(stream_info: &[u8]) -> Option<u32> {
    if stream_info.len() < 13 {
        return None;
    }
    let rate = (u32::from(stream_info[10]) << 12)
        | (u32::from(stream_info[11]) << 4)
        | (u32::from(stream_info[12]) >> 4);
    (rate > 0).then_some(rate)
}

fn alac_sample_rate(config: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = config.get(20..24)?.try_into().ok()?;
    let rate = u32::from_be_bytes(bytes);
    (rate > 0).then_some(rate)
}

fn aac_sample_rate(config: &[u8]) -> Option<u32> {
    const AAC_RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    if config.len() < 2 {
        return None;
    }
    let sf_index = ((config[0] & 0x07) << 1) | (config[1] >> 7);
    if let Some(&rate) = AAC_RATES.get(usize::from(sf_index)) {
        return Some(rate);
    }
    if sf_index == 15 && config.len() >= 5 {
        let rate = (u32::from(config[1] & 0x7f) << 17)
            | (u32::from(config[2]) << 9)
            | (u32::from(config[3]) << 1)
            | u32::from(config[4] >> 7);
        return (rate > 0).then_some(rate);
    }
    None
}

pub(in crate::mp4) fn parse_audio_entry(kind: [u8; 4], body: &[u8]) -> Result<TrackKind, Mp4Error> {
    let mut cursor = Cursor::new(body);
    cursor.skip(8)?;
    let version = cursor.u16()?;
    cursor.skip(6)?;
    let mut channels = u8::try_from(cursor.u16()?.clamp(1, 8)).unwrap_or(2);
    cursor.skip(6)?;
    let mut sample_rate = cursor.u32()? >> 16;
    match version {
        1 => cursor.skip(16)?,
        2 => {
            // QuickTime SoundDescription v2 carries an IEEE 754 f64 sample rate
            // and 32-bit channel count past the 4-byte struct size field.
            cursor.skip(4)?;
            let v2_rate = f64::from_bits(cursor.u64()?);
            let v2_channels = cursor.u32()?;
            cursor.skip(20)?;
            if v2_rate.is_finite() && (1.0..=384_000.0).contains(&v2_rate) {
                sample_rate = v2_rate.round() as u32;
            }
            if (1..=8).contains(&v2_channels) {
                channels = v2_channels as u8;
            }
        }
        _ => {}
    }
    let codec = match &kind {
        b"mp4a" => return parse_mp4a_children(&mut cursor, sample_rate, channels),
        b"Opus" => return parse_opus_children(&mut cursor, sample_rate, channels),
        b".mp3" => AudioCodec::Mp3,
        b"ac-3" => AudioCodec::Ac3,
        b"ec-3" => AudioCodec::Eac3,
        b"dtsc" | b"dtse" | b"dtsh" | b"dtsl" => AudioCodec::Dts,
        b"mlpa" => AudioCodec::TrueHd,
        b"fLaC" => {
            let stream_info = child_full_box(&mut cursor, *b"dfLa")?
                .and_then(flac_stream_info)
                .ok_or(Mp4Error::Malformed("FLAC entry without STREAMINFO"))?;
            if let Some(rate) = flac_sample_rate(&stream_info) {
                sample_rate = rate;
            }
            AudioCodec::Flac { stream_info }
        }
        b"alac" => {
            let config = child_full_box(&mut cursor, *b"alac")?
                .ok_or(Mp4Error::Malformed("ALAC entry without configuration"))?
                .to_vec();
            if let Some(rate) = alac_sample_rate(&config) {
                sample_rate = rate;
            }
            AudioCodec::Alac { config }
        }
        b"sowt" | b"twos" => AudioCodec::Pcm {
            bits: 16,
            float: false,
            big_endian: &kind == b"twos",
        },
        _ => return Ok(TrackKind::Other),
    };
    Ok(TrackKind::Audio(AudioDescriptor {
        codec,
        sample_rate,
        channels,
        pre_skip: 0,
    }))
}

/// The body after the version and flags of the first child box `kind`.
fn child_full_box<'a>(
    cursor: &mut Cursor<'a>,
    kind: [u8; 4],
) -> Result<Option<&'a [u8]>, Mp4Error> {
    while let Some((child_kind, child_body)) = cursor.next_child()? {
        if child_kind == kind {
            return Ok(child_body.get(4..));
        }
    }
    Ok(None)
}

fn parse_mp4a_children(
    cursor: &mut Cursor<'_>,
    sample_rate: u32,
    channels: u8,
) -> Result<TrackKind, Mp4Error> {
    let mut esds = None;
    while let Some((child_kind, child_body)) = cursor.next_child()? {
        if &child_kind == b"esds" {
            esds = parse_esds(child_body)?;
        }
    }
    // ISO/IEC 14496-1 objectTypeIndication values.
    let mut resolved_rate = sample_rate;
    let codec = match esds {
        Some(Esds {
            object_type: 0x40 | 0x66..=0x68,
            specific: Some(config),
        }) => {
            if let Some(rate) = aac_sample_rate(&config) {
                resolved_rate = rate;
            }
            AudioCodec::Aac { config }
        }
        Some(Esds {
            object_type: 0x69 | 0x6b,
            ..
        }) => AudioCodec::Mp3,
        Some(Esds {
            object_type: 0xa5, ..
        }) => AudioCodec::Ac3,
        Some(Esds {
            object_type: 0xa6, ..
        }) => AudioCodec::Eac3,
        _ => return Ok(TrackKind::Other),
    };
    Ok(TrackKind::Audio(AudioDescriptor {
        codec,
        sample_rate: resolved_rate,
        channels,
        pre_skip: 0,
    }))
}

struct Esds {
    object_type: u8,
    specific: Option<Vec<u8>>,
}

fn opus_head_from_dops(dops_body: &[u8]) -> Result<(u8, u16, Option<Vec<u8>>), Mp4Error> {
    let mut dops = Cursor::new(dops_body);
    let _version = dops.u8()?;
    let raw_channels = dops.u8()?;
    let out_channels = raw_channels.clamp(1, 8);
    let pre_skip = dops.u16()?;
    let input_rate = dops.u32()?;
    let output_gain = dops.u16()?.cast_signed();
    let mapping_family = dops.u8()?;
    if mapping_family == 0 {
        return Ok((out_channels, pre_skip, None));
    }
    let count = usize::from(raw_channels);
    if count == 0 || dops.remaining() < 2 + count {
        return Ok((out_channels, pre_skip, None));
    }
    let stream_count = dops.u8()?;
    let coupled_count = dops.u8()?;
    let mapping = dops.take(count)?;
    // Convert big-endian ISOBMFF `dOps` fields into little-endian RFC 7845 `OpusHead`.
    let mut head = Vec::with_capacity(21 + count);
    head.extend_from_slice(b"OpusHead");
    head.push(1);
    head.push(raw_channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&input_rate.to_le_bytes());
    head.extend_from_slice(&output_gain.to_le_bytes());
    head.push(mapping_family);
    head.push(stream_count);
    head.push(coupled_count);
    head.extend_from_slice(mapping);
    Ok((out_channels, pre_skip, Some(head)))
}

fn parse_opus_children(
    cursor: &mut Cursor<'_>,
    sample_rate: u32,
    channels: u8,
) -> Result<TrackKind, Mp4Error> {
    let mut out_channels = channels;
    let mut pre_skip = 0u16;
    let mut multistream_head = None;
    while let Some((child_kind, child_body)) = cursor.next_child()? {
        if &child_kind == b"dOps" && child_body.len() >= 11 {
            (out_channels, pre_skip, multistream_head) = opus_head_from_dops(child_body)?;
        }
    }
    let codec = match multistream_head {
        Some(head) => AudioCodec::OpusMultistream { head },
        None => AudioCodec::Opus,
    };
    Ok(TrackKind::Audio(AudioDescriptor {
        codec,
        sample_rate: if sample_rate == 0 {
            48_000
        } else {
            sample_rate
        },
        channels: out_channels,
        pre_skip,
    }))
}

fn parse_esds(body: &[u8]) -> Result<Option<Esds>, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    extract_decoder_config(&mut cursor, 0, None)
}

fn read_descriptor_len(cursor: &mut Cursor<'_>) -> Result<usize, Mp4Error> {
    let mut len = 0usize;
    for _ in 0..4 {
        let byte = cursor.u8()?;
        len = (len << 7) | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    Ok(len)
}

/// Walks the `ES_Descriptor` tree for the `DecoderConfigDescriptor` (tag 4)
/// and the `DecoderSpecificInfo` (tag 5) inside it; `object_type` is the
/// enclosing tag 4's `objectTypeIndication`.
fn extract_decoder_config(
    cursor: &mut Cursor<'_>,
    depth: usize,
    object_type: Option<u8>,
) -> Result<Option<Esds>, Mp4Error> {
    if depth >= MAX_DESCRIPTOR_DEPTH {
        return Err(Mp4Error::Limit("esds descriptor nesting exceeds limit"));
    }
    while cursor.remaining() >= 2 {
        let tag = cursor.u8()?;
        let len = read_descriptor_len(cursor)?;
        let payload = cursor.take(len.min(cursor.remaining()))?;
        let mut inner = Cursor::new(payload);
        match tag {
            0x03 => {
                skip_es_descriptor_header(&mut inner)?;
                if let Some(config) = extract_decoder_config(&mut inner, depth + 1, object_type)? {
                    return Ok(Some(config));
                }
            }
            0x04 => {
                let indication = inner.u8()?;
                inner.skip(12)?;
                let nested = extract_decoder_config(&mut inner, depth + 1, Some(indication))?;
                return Ok(Some(nested.unwrap_or(Esds {
                    object_type: indication,
                    specific: None,
                })));
            }
            0x05 => {
                let Some(object_type) = object_type else {
                    continue;
                };
                if payload.len() > MAX_CONFIG_BYTES {
                    return Err(Mp4Error::Limit("AAC AudioSpecificConfig too large"));
                }
                return Ok(Some(Esds {
                    object_type,
                    specific: Some(payload.to_vec()),
                }));
            }
            _ => {}
        }
    }
    Ok(None)
}

fn skip_es_descriptor_header(cursor: &mut Cursor<'_>) -> Result<(), Mp4Error> {
    cursor.skip(2)?;
    let flags = cursor.u8()?;
    if flags & 0x80 != 0 {
        cursor.skip(2)?;
    }
    if flags & 0x40 != 0 {
        let url_len = usize::from(cursor.u8()?);
        cursor.skip(url_len)?;
    }
    if flags & 0x20 != 0 {
        cursor.skip(2)?;
    }
    Ok(())
}
