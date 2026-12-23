use std::time::Duration;

use crate::{
    container::VideoCodec,
    mp4::{AudioCodec, AudioTrack, Orientation, flac_stream_info, label, parse_avcc, parse_hvcc},
    nal::ParameterSets,
};

use super::{
    ID_AUDIO, ID_BIT_DEPTH, ID_CHANNELS, ID_CODEC_DELAY, ID_CODEC_ID, ID_CODEC_PRIVATE,
    ID_CONTENT_COMP_ALGO, ID_CONTENT_COMP_SETTINGS, ID_CONTENT_COMPRESSION, ID_CONTENT_ENCODING,
    ID_CONTENT_ENCODING_ORDER, ID_CONTENT_ENCODING_SCOPE, ID_CONTENT_ENCODING_TYPE,
    ID_CONTENT_ENCODINGS, ID_DEFAULT_DURATION, ID_DURATION, ID_LANGUAGE, ID_LANGUAGE_BCP47,
    ID_NAME, ID_PIXEL_HEIGHT, ID_PIXEL_WIDTH, ID_PROJECTION, ID_PROJECTION_POSE_ROLL,
    ID_SAMPLING_FREQUENCY, ID_TIMESTAMP_SCALE, ID_TRACK_ENTRY, ID_TRACK_NUMBER, ID_TRACK_TYPE,
    ID_VIDEO, MkvError, MkvVideoTrack,
    ebml::{SliceCursor, read_float_be, read_uint_be, read_xiph_size},
};

const MAX_TRACKS: usize = 64;
/// Maximum size of a `CodecPrivate` payload (1 MiB).
const MAX_CODEC_PRIVATE_BYTES: usize = 1 << 20;
/// Maximum combined header-removal prefix per track (16 KiB).
const MAX_HEADER_STRIP_BYTES: usize = 16 << 10;

pub(super) enum ContentEncodingState {
    None,
    HeaderStrip {
        frame_prefix: Vec<u8>,
        private_prefix: Vec<u8>,
    },
    Unsupported,
}

pub(super) struct RawTrack {
    pub(super) number: u64,
    pub(super) track_type: u64,
    pub(super) codec_id: String,
    pub(super) codec_private: Vec<u8>,
    pub(super) codec_delay_ns: u64,
    pub(super) default_duration_ns: u64,
    pub(super) encoding: ContentEncodingState,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) orientation: Orientation,
    pub(super) sample_rate: u32,
    pub(super) channels: u8,
    pub(super) bit_depth: u8,
    pub(super) language: Vec<u8>,
    pub(super) language_bcp47: Vec<u8>,
    pub(super) name: Vec<u8>,
}

impl Default for RawTrack {
    fn default() -> Self {
        Self {
            number: 0,
            track_type: 0,
            codec_id: String::new(),
            codec_private: Vec::new(),
            codec_delay_ns: 0,
            default_duration_ns: 0,
            encoding: ContentEncodingState::None,
            width: 0,
            height: 0,
            orientation: Orientation::Normal,
            sample_rate: 48_000,
            channels: 2,
            bit_depth: 0,
            // The Matroska specification's default for an absent Language.
            language: b"eng".to_vec(),
            language_bcp47: Vec::new(),
            name: Vec::new(),
        }
    }
}

pub(super) struct SelectedVideo {
    pub(super) number: u64,
    pub(super) default_duration: Duration,
    pub(super) header_prefix: Vec<u8>,
    pub(super) track: MkvVideoTrack,
}

pub(super) struct SelectedAudio {
    pub(super) number: u64,
    pub(super) default_duration: Duration,
    pub(super) header_prefix: Vec<u8>,
    pub(super) track: AudioTrack,
}

pub(super) fn select_tracks(
    tracks: Vec<RawTrack>,
    video_out: &mut Option<SelectedVideo>,
    audio_out: &mut Vec<SelectedAudio>,
) -> Result<(), MkvError> {
    for raw in tracks {
        if raw.number == 0 {
            continue;
        }
        let header_prefix = match &raw.encoding {
            ContentEncodingState::None => Vec::new(),
            ContentEncodingState::HeaderStrip { frame_prefix, .. } => frame_prefix.clone(),
            ContentEncodingState::Unsupported => continue,
        };
        let default_duration = Duration::from_nanos(raw.default_duration_ns);
        if raw.track_type == 1 && video_out.is_none() {
            if let Some(track) = build_video_track(&raw)? {
                *video_out = Some(SelectedVideo {
                    number: raw.number,
                    default_duration,
                    header_prefix,
                    track,
                });
            }
        } else if raw.track_type == 2
            && !audio_out
                .iter()
                .any(|selected| selected.number == raw.number)
            && let Some(track) = build_audio_track(&raw)?
        {
            audio_out.push(SelectedAudio {
                number: raw.number,
                default_duration,
                header_prefix,
                track,
            });
        }
    }
    // Blocks find their audio track by binary search on the track number.
    audio_out.sort_by_key(|selected| selected.number);
    Ok(())
}

fn build_video_track(raw: &RawTrack) -> Result<Option<MkvVideoTrack>, MkvError> {
    let codec = match raw.codec_id.as_str() {
        "V_MPEG4/ISO/AVC" => VideoCodec::H264,
        "V_MPEGH/ISO/HEVC" => VideoCodec::H265,
        "V_VP8" => VideoCodec::Vp8,
        "V_VP9" => VideoCodec::Vp9,
        "V_AV1" => VideoCodec::Av1,
        _ => return Ok(None),
    };
    let (nal_length_size, parameter_sets, parameter_sets_annex_b) = match codec {
        VideoCodec::H264 if !raw.codec_private.is_empty() => parse_avcc(&raw.codec_private)?,
        VideoCodec::H265 if !raw.codec_private.is_empty() => parse_hvcc(&raw.codec_private)?,
        _ => (0, ParameterSets::default(), Vec::new()),
    };
    let (width, height) = if raw.width == 0 || raw.height == 0 {
        codec
            .as_nal_codec()
            .and_then(|nal_codec| {
                parameter_sets
                    .sps
                    .as_deref()
                    .and_then(|sps| crate::nal::size(nal_codec, sps))
            })
            .unwrap_or((raw.width, raw.height))
    } else {
        (raw.width, raw.height)
    };
    Ok(Some(MkvVideoTrack {
        codec,
        width,
        height,
        orientation: raw.orientation,
        nal_length_size,
        parameter_sets,
        parameter_sets_annex_b,
        duration: Duration::ZERO,
        samples: Vec::new(),
    }))
}

fn build_audio_track(raw: &RawTrack) -> Result<Option<AudioTrack>, MkvError> {
    let Some(codec) = audio_codec(raw)? else {
        return Ok(None);
    };
    let pre_skip = if matches!(codec, AudioCodec::Opus | AudioCodec::OpusMultistream { .. }) {
        u16::try_from((raw.codec_delay_ns.saturating_mul(48_000)) / 1_000_000_000).unwrap_or(0)
    } else {
        0
    };
    let rate = raw.sample_rate.clamp(8_000, 384_000);
    Ok(Some(AudioTrack {
        codec,
        sample_rate: rate,
        channels: raw.channels.clamp(1, 8),
        pre_skip,
        timescale: rate,
        samples: Vec::new(),
        language: label(&raw.language_bcp47).or_else(|| label(&raw.language)),
        title: label(&raw.name),
    }))
}

pub(super) fn audio_codec(raw: &RawTrack) -> Result<Option<AudioCodec>, MkvError> {
    let pcm = |float, big_endian| {
        (raw.bit_depth > 0).then_some(AudioCodec::Pcm {
            bits: raw.bit_depth,
            float,
            big_endian,
        })
    };
    let codec = match raw.codec_id.as_str() {
        "A_OPUS" => {
            if (raw.channels > 2 || raw.codec_private.get(18).is_some_and(|&family| family != 0))
                && raw.codec_private.starts_with(b"OpusHead")
                && raw.codec_private.len() >= 19
            {
                AudioCodec::OpusMultistream {
                    head: raw.codec_private.clone(),
                }
            } else {
                AudioCodec::Opus
            }
        }
        "A_VORBIS" => AudioCodec::Vorbis {
            headers: parse_vorbis_codec_private(&raw.codec_private)?,
        },
        id if id == "A_AAC" || id.starts_with("A_AAC/") => AudioCodec::Aac {
            config: raw.codec_private.clone(),
        },
        "A_MPEG/L3" => AudioCodec::Mp3,
        "A_MPEG/L2" => AudioCodec::Mp2,
        "A_FLAC" => AudioCodec::Flac {
            stream_info: flac_stream_info(&raw.codec_private)
                .ok_or(MkvError::Malformed("FLAC CodecPrivate without STREAMINFO"))?,
        },
        "A_ALAC" => AudioCodec::Alac {
            config: raw.codec_private.clone(),
        },
        "A_AC3" => AudioCodec::Ac3,
        "A_EAC3" => AudioCodec::Eac3,
        "A_DTS" => AudioCodec::Dts,
        "A_TRUEHD" => AudioCodec::TrueHd,
        "A_PCM/INT/LIT" => return Ok(pcm(false, false)),
        "A_PCM/INT/BIG" => return Ok(pcm(false, true)),
        "A_PCM/FLOAT/IEEE" => return Ok(pcm(true, false)),
        _ => return Ok(None),
    };
    Ok(Some(codec))
}

fn parse_vorbis_codec_private(bytes: &[u8]) -> Result<[Vec<u8>; 3], MkvError> {
    if bytes.len() < 4 || bytes[0] != 2 {
        return Err(MkvError::Malformed(
            "invalid Vorbis CodecPrivate header count",
        ));
    }
    let mut pos = 1usize;
    let len0 = read_xiph_size(bytes, &mut pos)?;
    let len1 = read_xiph_size(bytes, &mut pos)?;
    let end0 = pos
        .checked_add(len0)
        .filter(|&e| e <= bytes.len())
        .ok_or(MkvError::Malformed("truncated Vorbis ident header"))?;
    let end1 = end0
        .checked_add(len1)
        .filter(|&e| e <= bytes.len())
        .ok_or(MkvError::Malformed("truncated Vorbis comment header"))?;
    Ok([
        bytes[pos..end0].to_vec(),
        bytes[end0..end1].to_vec(),
        bytes[end1..].to_vec(),
    ])
}

pub(super) fn parse_info(
    bytes: &[u8],
    timestamp_scale_ns: &mut u64,
    duration_ticks: &mut Option<f64>,
) -> Result<(), MkvError> {
    let mut cur = SliceCursor(bytes);
    while let Some((id, payload)) = cur.next_element()? {
        match id {
            ID_TIMESTAMP_SCALE => {
                let scale = read_uint_be(payload)?;
                if scale > 0 {
                    *timestamp_scale_ns = scale;
                }
            }
            ID_DURATION => {
                *duration_ticks = Some(read_float_be(payload)?);
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn parse_tracks(bytes: &[u8]) -> Result<Vec<RawTrack>, MkvError> {
    let mut cur = SliceCursor(bytes);
    let mut tracks = Vec::new();
    while let Some((id, payload)) = cur.next_element()? {
        if id != ID_TRACK_ENTRY {
            continue;
        }
        if tracks.len() >= MAX_TRACKS {
            return Err(MkvError::Limit("track count exceeds 64"));
        }
        tracks.push(parse_track_entry(payload)?);
    }
    Ok(tracks)
}

fn parse_track_entry(bytes: &[u8]) -> Result<RawTrack, MkvError> {
    let mut cur = SliceCursor(bytes);
    let mut track = RawTrack::default();
    while let Some((id, payload)) = cur.next_element()? {
        match id {
            ID_TRACK_NUMBER => track.number = read_uint_be(payload)?,
            ID_TRACK_TYPE => track.track_type = read_uint_be(payload)?,
            ID_DEFAULT_DURATION => track.default_duration_ns = read_uint_be(payload)?,
            ID_CODEC_ID => {
                track.codec_id = String::from_utf8_lossy(payload).into_owned();
            }
            ID_CODEC_PRIVATE => {
                if payload.len() > MAX_CODEC_PRIVATE_BYTES {
                    return Err(MkvError::Limit("CodecPrivate exceeds 1 MiB"));
                }
                track.codec_private = payload.to_vec();
            }
            ID_CODEC_DELAY => track.codec_delay_ns = read_uint_be(payload)?,
            ID_LANGUAGE => track.language = payload.to_vec(),
            ID_LANGUAGE_BCP47 => track.language_bcp47 = payload.to_vec(),
            ID_NAME => track.name = payload.to_vec(),
            ID_CONTENT_ENCODINGS => track.encoding = parse_content_encodings(payload)?,
            ID_VIDEO => parse_video_settings(payload, &mut track)?,
            ID_AUDIO => parse_audio_settings(payload, &mut track)?,
            _ => {}
        }
    }
    if let ContentEncodingState::HeaderStrip { private_prefix, .. } = &track.encoding
        && !private_prefix.is_empty()
    {
        if private_prefix
            .len()
            .saturating_add(track.codec_private.len())
            > MAX_CODEC_PRIVATE_BYTES
        {
            return Err(MkvError::Limit("CodecPrivate exceeds 1 MiB"));
        }
        let mut combined = Vec::with_capacity(private_prefix.len() + track.codec_private.len());
        combined.extend_from_slice(private_prefix);
        combined.extend_from_slice(&track.codec_private);
        track.codec_private = combined;
    }
    Ok(track)
}

struct ParsedEncoding<'a> {
    order: u64,
    scope: u64,
    settings: &'a [u8],
}

fn parse_content_encodings(bytes: &[u8]) -> Result<ContentEncodingState, MkvError> {
    let mut cur = SliceCursor(bytes);
    let mut entries: Vec<ParsedEncoding<'_>> = Vec::new();
    while let Some((id, payload)) = cur.next_element()? {
        if id != ID_CONTENT_ENCODING {
            continue;
        }
        let Some(entry) = parse_single_content_encoding(payload)? else {
            return Ok(ContentEncodingState::Unsupported);
        };
        entries.push(entry);
    }
    if entries.is_empty() {
        return Ok(ContentEncodingState::None);
    }
    // Matroska applies encodings in ascending ContentEncodingOrder during muxing;
    // demuxing reverses them from highest order down to 0.
    entries.sort_by_key(|a| std::cmp::Reverse(a.order));
    let mut frame_prefix = Vec::new();
    let mut private_prefix = Vec::new();
    for entry in entries {
        if entry.scope & 0x01 != 0 {
            append_strip_bytes(&mut frame_prefix, entry.settings)?;
        }
        if entry.scope & 0x02 != 0 {
            append_strip_bytes(&mut private_prefix, entry.settings)?;
        }
    }
    Ok(ContentEncodingState::HeaderStrip {
        frame_prefix,
        private_prefix,
    })
}

fn parse_single_content_encoding(bytes: &[u8]) -> Result<Option<ParsedEncoding<'_>>, MkvError> {
    let mut cur = SliceCursor(bytes);
    let mut order = 0u64;
    let mut scope = 1u64;
    let mut enc_type = 0u64;
    // Matroska defaults ContentCompAlgo to 0 (zlib) when omitted.
    let mut comp_algo = 0u64;
    let mut settings: &[u8] = &[];
    while let Some((id, payload)) = cur.next_element()? {
        match id {
            ID_CONTENT_ENCODING_ORDER => order = read_uint_be(payload)?,
            ID_CONTENT_ENCODING_SCOPE => scope = read_uint_be(payload)?,
            ID_CONTENT_ENCODING_TYPE => enc_type = read_uint_be(payload)?,
            ID_CONTENT_COMPRESSION => {
                let mut comp = SliceCursor(payload);
                while let Some((cid, cdata)) = comp.next_element()? {
                    match cid {
                        ID_CONTENT_COMP_ALGO => comp_algo = read_uint_be(cdata)?,
                        ID_CONTENT_COMP_SETTINGS => settings = cdata,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // Skip encrypted tracks (type = 1), unknown types, non-header-removal
    // compression (e.g. zlib = 0, bzlib = 1, lzo1x = 2), or unsupported scopes.
    if enc_type != 0 || comp_algo != 3 || scope == 0 || (scope & !0x03) != 0 {
        return Ok(None);
    }
    Ok(Some(ParsedEncoding {
        order,
        scope,
        settings,
    }))
}

fn append_strip_bytes(out: &mut Vec<u8>, prefix: &[u8]) -> Result<(), MkvError> {
    if out.len().saturating_add(prefix.len()) > MAX_HEADER_STRIP_BYTES {
        return Err(MkvError::Limit("ContentCompSettings exceeds 16 KiB"));
    }
    // Encodings arrive in descending ContentEncodingOrder, so each lower-order
    // removal (stripped earlier during muxing) restores in front of bytes from
    // higher-order removals.
    out.splice(0..0, prefix.iter().copied());
    Ok(())
}

fn parse_video_settings(bytes: &[u8], track: &mut RawTrack) -> Result<(), MkvError> {
    let mut cur = SliceCursor(bytes);
    while let Some((id, payload)) = cur.next_element()? {
        match id {
            ID_PIXEL_WIDTH => {
                track.width = u32::try_from(read_uint_be(payload)?).unwrap_or(0);
            }
            ID_PIXEL_HEIGHT => {
                track.height = u32::try_from(read_uint_be(payload)?).unwrap_or(0);
            }
            ID_PROJECTION => {
                let mut proj = SliceCursor(payload);
                while let Some((pid, pdata)) = proj.next_element()? {
                    if pid == ID_PROJECTION_POSE_ROLL {
                        let deg = read_float_be(pdata)?;
                        track.orientation = orientation_from_roll(deg);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn orientation_from_roll(degrees: f64) -> Orientation {
    if !degrees.is_finite() {
        return Orientation::Normal;
    }
    let normalized = ((degrees.round() as i64).rem_euclid(360)) as u32;
    match normalized {
        45..=134 => Orientation::Rotate90,
        135..=224 => Orientation::Rotate180,
        225..=314 => Orientation::Rotate270,
        _ => Orientation::Normal,
    }
}

fn parse_audio_settings(bytes: &[u8], track: &mut RawTrack) -> Result<(), MkvError> {
    let mut cur = SliceCursor(bytes);
    while let Some((id, payload)) = cur.next_element()? {
        match id {
            ID_SAMPLING_FREQUENCY => {
                let hz = read_float_be(payload)?;
                if hz.is_finite() && hz > 0.0 {
                    track.sample_rate = hz.clamp(8_000.0, 384_000.0).round() as u32;
                }
            }
            ID_CHANNELS => {
                track.channels = u8::try_from(read_uint_be(payload)?).unwrap_or(2);
            }
            ID_BIT_DEPTH => {
                track.bit_depth = u8::try_from(read_uint_be(payload)?).unwrap_or(0);
            }
            _ => {}
        }
    }
    Ok(())
}
