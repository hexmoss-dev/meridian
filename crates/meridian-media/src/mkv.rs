//! Pure-Rust EBML / Matroska / `WebM` demuxer supporting H.264, H.265, VP8, VP9,
//! and AV1 video tracks plus Opus, Vorbis, AAC, MP3, FLAC, ALAC, AC-3, E-AC-3
//! and PCM audio tracks.

use std::{
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

use crate::{
    container::VideoCodec,
    mp4::{
        AudioCodec, AudioSample, AudioTrack, Mp4Error, Orientation, VideoSample, flac_stream_info,
        label, parse_avcc, parse_hvcc,
    },
    nal::ParameterSets,
};

/// EBML magic header bytes (`0x1A 0x45 0xDF 0xA3`).
pub(crate) const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const ID_DURATION: u32 = 0x4489;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_TRACK_NUMBER: u32 = 0xD7;
const ID_TRACK_TYPE: u32 = 0x83;
const ID_DEFAULT_DURATION: u32 = 0x0023_E383;
const ID_CODEC_ID: u32 = 0x86;
const ID_CODEC_PRIVATE: u32 = 0x63A2;
const ID_CODEC_DELAY: u32 = 0x56AA;
const ID_LANGUAGE: u32 = 0x0022_B59C;
const ID_LANGUAGE_BCP47: u32 = 0x0022_B59D;
const ID_NAME: u32 = 0x536E;
const ID_CONTENT_ENCODINGS: u32 = 0x6D80;
const ID_CONTENT_ENCODING: u32 = 0x6240;
const ID_CONTENT_ENCODING_ORDER: u32 = 0x5031;
const ID_CONTENT_ENCODING_SCOPE: u32 = 0x5032;
const ID_CONTENT_ENCODING_TYPE: u32 = 0x5033;
const ID_CONTENT_COMPRESSION: u32 = 0x5034;
const ID_CONTENT_COMP_ALGO: u32 = 0x4254;
const ID_CONTENT_COMP_SETTINGS: u32 = 0x4255;
const ID_VIDEO: u32 = 0xE0;
const ID_PIXEL_WIDTH: u32 = 0xB0;
const ID_PIXEL_HEIGHT: u32 = 0xBA;
const ID_PROJECTION: u32 = 0x7670;
const ID_PROJECTION_POSE_ROLL: u32 = 0x7675;
const ID_AUDIO: u32 = 0xE1;
const ID_SAMPLING_FREQUENCY: u32 = 0xB5;
const ID_CHANNELS: u32 = 0x9F;
const ID_BIT_DEPTH: u32 = 0x6264;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_TIMESTAMP: u32 = 0xE7;
const ID_SIMPLE_BLOCK: u32 = 0xA3;
const ID_BLOCK_GROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;
const ID_REFERENCE_BLOCK: u32 = 0xFB;
const ID_BLOCK_DURATION: u32 = 0x9B;
const ID_CUES: u32 = 0x1C53_BB6B;
const ID_ATTACHMENTS: u32 = 0x1941_A469;
const ID_CHAPTERS: u32 = 0x1043_A770;
const ID_TAGS: u32 = 0x1254_C367;

const DEFAULT_TIMESTAMP_SCALE_NS: u64 = 1_000_000;
const MAX_TRACKS: usize = 64;
/// Maximum size of a single Info/Tracks header element read into memory (16 MiB).
const MAX_HEADER_ELEMENT_BYTES: usize = 16 << 20;
/// Maximum size of a `CodecPrivate` payload (1 MiB).
const MAX_CODEC_PRIVATE_BYTES: usize = 1 << 20;
/// Maximum combined header-removal prefix per track (16 KiB).
const MAX_HEADER_STRIP_BYTES: usize = 16 << 10;
/// Maximum number of indexed samples per track (2M samples ~= 9 hours at 60 fps).
const MAX_SAMPLES: usize = 2_000_000;
/// Maximum size of a single block payload (64 MiB).
const MAX_BLOCK_BYTES: u64 = 64 << 20;
/// Maximum frames inside one laced Matroska block.
const MAX_LACE_FRAMES: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum MkvError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("malformed Matroska/WebM stream: {0}")]
    Malformed(&'static str),
    #[error("Matroska/WebM exceeds parser bound: {0}")]
    Limit(&'static str),
    #[error("Matroska/WebM has no supported video track")]
    NoVideoTrack,
    #[error("invalid codec configuration: {0}")]
    CodecConfig(#[from] Mp4Error),
}

/// Parsed Matroska/WebM video track metadata and sample index.
#[derive(Debug, Clone)]
pub struct MkvVideoTrack {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub orientation: Orientation,
    pub nal_length_size: u8,
    pub parameter_sets: ParameterSets,
    pub parameter_sets_annex_b: Vec<u8>,
    pub duration: Duration,
    pub samples: Vec<VideoSample>,
}

/// Parsed Matroska/WebM index.
#[derive(Debug, Clone)]
pub struct MkvIndex {
    pub video: MkvVideoTrack,
    /// Every supported audio track, ordered by track number.
    pub audio: Vec<AudioTrack>,
    video_header_prefix: Vec<u8>,
    audio_header_prefixes: Vec<Vec<u8>>,
}

impl MkvIndex {
    /// Bytes stripped from every video frame by Matroska header-removal
    /// compression (`ContentCompAlgo = 3`), to prepend before decoding.
    #[must_use]
    pub fn video_header_prefix(&self) -> &[u8] {
        &self.video_header_prefix
    }

    /// Bytes stripped from every frame of audio track `track` by Matroska
    /// header-removal compression (`ContentCompAlgo = 3`).
    #[must_use]
    pub fn audio_header_prefix(&self, track: usize) -> &[u8] {
        self.audio_header_prefixes
            .get(track)
            .map_or(&[], Vec::as_slice)
    }
}

enum ContentEncodingState {
    None,
    HeaderStrip {
        frame_prefix: Vec<u8>,
        private_prefix: Vec<u8>,
    },
    Unsupported,
}

struct RawTrack {
    number: u64,
    track_type: u64,
    codec_id: String,
    codec_private: Vec<u8>,
    codec_delay_ns: u64,
    default_duration_ns: u64,
    encoding: ContentEncodingState,
    width: u32,
    height: u32,
    orientation: Orientation,
    sample_rate: u32,
    channels: u8,
    bit_depth: u8,
    language: Vec<u8>,
    language_bcp47: Vec<u8>,
    name: Vec<u8>,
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

struct SelectedVideo {
    number: u64,
    default_duration: Duration,
    header_prefix: Vec<u8>,
    track: MkvVideoTrack,
}

struct SelectedAudio {
    number: u64,
    default_duration: Duration,
    header_prefix: Vec<u8>,
    track: AudioTrack,
}

impl MkvIndex {
    /// Parses a Matroska or `WebM` container from any seekable reader.
    ///
    /// # Errors
    /// When the stream is malformed, exceeds bounds, or lacks a supported video track.
    pub fn parse<R: Read + Seek>(reader: &mut R) -> Result<Self, MkvError> {
        let seg_end = open_segment(reader)?;
        let (video, audio) = parse_segment(reader, seg_end)?;
        let Some(video) = video else {
            return Err(MkvError::NoVideoTrack);
        };
        let (audio_tracks, audio_header_prefixes) = unzip_audio(audio);
        Ok(Self {
            video: video.track,
            audio: audio_tracks,
            video_header_prefix: video.header_prefix,
            audio_header_prefixes,
        })
    }

    /// Parses an audio-only (or mixed) Matroska/`WebM` container, returning all
    /// supported audio tracks and their header-removal prefixes even without a
    /// video track.
    ///
    /// # Errors
    /// When the stream is malformed, exceeds bounds, or lacks a supported audio track.
    pub fn parse_audio<R: Read + Seek>(
        reader: &mut R,
    ) -> Result<(Vec<AudioTrack>, Vec<Vec<u8>>), MkvError> {
        let seg_end = open_segment(reader)?;
        let (_, audio) = parse_segment(reader, seg_end)?;
        if audio.is_empty() {
            return Err(MkvError::Malformed(
                "Matroska/WebM has no supported audio track",
            ));
        }
        Ok(unzip_audio(audio))
    }
}

fn unzip_audio(audio: Vec<SelectedAudio>) -> (Vec<AudioTrack>, Vec<Vec<u8>>) {
    let mut tracks = Vec::with_capacity(audio.len());
    let mut prefixes = Vec::with_capacity(audio.len());
    for selected in audio {
        tracks.push(selected.track);
        prefixes.push(selected.header_prefix);
    }
    (tracks, prefixes)
}

fn open_segment<R: Read + Seek>(reader: &mut R) -> Result<u64, MkvError> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(0))?;

    let (ebml_id, ebml_size) =
        read_element_header(reader, file_len)?.ok_or(MkvError::Malformed("empty file"))?;
    if ebml_id != ID_EBML {
        return Err(MkvError::Malformed("missing EBML header"));
    }
    skip_element(reader, ebml_size, file_len)?;

    let (seg_id, seg_size) = read_element_header(reader, file_len)?
        .ok_or(MkvError::Malformed("missing Segment element"))?;
    if seg_id != ID_SEGMENT {
        return Err(MkvError::Malformed("expected Segment after EBML header"));
    }
    let seg_end = seg_size
        .and_then(|s| reader.stream_position().ok()?.checked_add(s))
        .map_or(file_len, |end| end.min(file_len));
    Ok(seg_end)
}

fn parse_segment<R: Read + Seek>(
    reader: &mut R,
    seg_end: u64,
) -> Result<(Option<SelectedVideo>, Vec<SelectedAudio>), MkvError> {
    let mut timestamp_scale_ns = DEFAULT_TIMESTAMP_SCALE_NS;
    let mut info_duration_ticks: Option<f64> = None;
    let mut video_track: Option<SelectedVideo> = None;
    let mut audio_tracks: Vec<SelectedAudio> = Vec::new();

    while reader.stream_position()? < seg_end {
        let Some((id, size)) = read_element_header(reader, seg_end)? else {
            break;
        };
        let payload_start = reader.stream_position()?;
        let elem_end = size
            .and_then(|s| payload_start.checked_add(s))
            .map_or(seg_end, |end| end.min(seg_end));

        match id {
            ID_INFO => {
                if size.is_none() {
                    return Err(MkvError::Malformed("unknown-size Info element"));
                }
                let bytes =
                    read_bounded_bytes(reader, elem_end - payload_start, MAX_HEADER_ELEMENT_BYTES)?;
                parse_info(&bytes, &mut timestamp_scale_ns, &mut info_duration_ticks)?;
            }
            ID_TRACKS => {
                if size.is_none() {
                    return Err(MkvError::Malformed("unknown-size Tracks element"));
                }
                let bytes =
                    read_bounded_bytes(reader, elem_end - payload_start, MAX_HEADER_ELEMENT_BYTES)?;
                let tracks = parse_tracks(&bytes)?;
                select_tracks(tracks, &mut video_track, &mut audio_tracks)?;
            }
            ID_CLUSTER => {
                parse_cluster(
                    reader,
                    elem_end,
                    timestamp_scale_ns,
                    video_track.as_mut(),
                    &mut audio_tracks,
                )?;
            }
            _ => {
                if size.is_none() {
                    break;
                }
            }
        }
        if size.is_some() && reader.stream_position()? != elem_end {
            reader.seek(SeekFrom::Start(elem_end))?;
        }
    }

    if let Some(video) = &mut video_track {
        finalize_video_durations(
            &mut video.track,
            video.default_duration,
            info_duration_ticks,
            timestamp_scale_ns,
        );
    }
    Ok((video_track, audio_tracks))
}

fn finalize_video_durations(
    video: &mut MkvVideoTrack,
    default_duration: Duration,
    info_duration_ticks: Option<f64>,
    timestamp_scale_ns: u64,
) {
    let mut max_end = Duration::ZERO;
    for idx in 0..video.samples.len() {
        if video.samples[idx].duration.is_zero() {
            if let Some(next) = video.samples.get(idx + 1)
                && next.pts > video.samples[idx].pts
            {
                video.samples[idx].duration = next.pts.saturating_sub(video.samples[idx].pts);
            } else if !default_duration.is_zero() {
                video.samples[idx].duration = default_duration;
            }
        }
        let end = video.samples[idx]
            .pts
            .saturating_add(video.samples[idx].duration);
        if end > max_end {
            max_end = end;
        }
    }
    let info_dur = info_duration_ticks
        .filter(|d| d.is_finite() && *d > 0.0)
        .map_or(Duration::ZERO, |ticks| {
            let nanos = (ticks * timestamp_scale_ns as f64).clamp(0.0, u64::MAX as f64) as u64;
            Duration::from_nanos(nanos)
        });
    video.duration = max_end.max(info_dur);
}

fn select_tracks(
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

fn audio_codec(raw: &RawTrack) -> Result<Option<AudioCodec>, MkvError> {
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

fn read_xiph_size(bytes: &[u8], pos: &mut usize) -> Result<usize, MkvError> {
    let mut total = 0usize;
    loop {
        let &byte = bytes
            .get(*pos)
            .ok_or(MkvError::Malformed("truncated Xiph lace length"))?;
        *pos += 1;
        total = total
            .checked_add(usize::from(byte))
            .ok_or(MkvError::Limit("Xiph lace length overflow"))?;
        if byte != 255 {
            return Ok(total);
        }
    }
}

fn parse_info(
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

fn parse_tracks(bytes: &[u8]) -> Result<Vec<RawTrack>, MkvError> {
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

fn orientation_from_roll(degrees: f64) -> Orientation {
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

fn is_segment_child(id: u32) -> bool {
    matches!(
        id,
        ID_CLUSTER
            | ID_INFO
            | ID_TRACKS
            | ID_SEEK_HEAD
            | ID_CUES
            | ID_ATTACHMENTS
            | ID_CHAPTERS
            | ID_TAGS
    )
}

fn parse_cluster<R: Read + Seek>(
    reader: &mut R,
    cluster_end: u64,
    timestamp_scale_ns: u64,
    mut video: Option<&mut SelectedVideo>,
    audio: &mut [SelectedAudio],
) -> Result<(), MkvError> {
    let mut cluster_ts: u64 = 0;
    while reader.stream_position()? < cluster_end {
        let elem_start = reader.stream_position()?;
        let Some((id, size)) = read_element_header(reader, cluster_end)? else {
            break;
        };
        // Another Cluster or top-level Segment child terminates an unknown-size Cluster.
        if is_segment_child(id) {
            reader.seek(SeekFrom::Start(elem_start))?;
            break;
        }
        let payload_start = reader.stream_position()?;
        let Some(elem_size) = size else {
            break;
        };
        let elem_end = payload_start
            .checked_add(elem_size)
            .map_or(cluster_end, |end| end.min(cluster_end));

        match id {
            ID_TIMESTAMP => {
                let bytes = read_bounded_bytes(reader, elem_end - payload_start, 8)?;
                cluster_ts = read_uint_be(&bytes)?;
            }
            ID_SIMPLE_BLOCK => {
                let mut v_opt = video.as_deref_mut();
                index_block(
                    reader,
                    payload_start,
                    elem_end - payload_start,
                    cluster_ts,
                    timestamp_scale_ns,
                    None,
                    Duration::ZERO,
                    &mut v_opt,
                    audio,
                )?;
            }
            ID_BLOCK_GROUP => {
                parse_block_group(
                    reader,
                    elem_end,
                    cluster_ts,
                    timestamp_scale_ns,
                    video.as_deref_mut(),
                    audio,
                )?;
            }
            _ => {}
        }
        if size.is_some() && reader.stream_position()? != elem_end {
            reader.seek(SeekFrom::Start(elem_end))?;
        }
    }
    Ok(())
}

fn parse_block_group<R: Read + Seek>(
    reader: &mut R,
    group_end: u64,
    cluster_ts: u64,
    timestamp_scale_ns: u64,
    video: Option<&mut SelectedVideo>,
    audio: &mut [SelectedAudio],
) -> Result<(), MkvError> {
    let mut block_span: Option<(u64, u64)> = None;
    let mut has_reference = false;
    let mut duration_ticks: u64 = 0;

    while reader.stream_position()? < group_end {
        let Some((id, Some(elem_size))) = read_element_header(reader, group_end)? else {
            break;
        };
        let payload_start = reader.stream_position()?;
        let elem_end = payload_start
            .checked_add(elem_size)
            .map_or(group_end, |end| end.min(group_end));
        match id {
            ID_BLOCK => block_span = Some((payload_start, elem_end - payload_start)),
            ID_REFERENCE_BLOCK => has_reference = true,
            ID_BLOCK_DURATION => {
                let bytes = read_bounded_bytes(reader, elem_end - payload_start, 8)?;
                duration_ticks = read_uint_be(&bytes)?;
            }
            _ => {}
        }
        if reader.stream_position()? != elem_end {
            reader.seek(SeekFrom::Start(elem_end))?;
        }
    }

    if let Some((start, len)) = block_span {
        let block_duration = ticks_to_duration(duration_ticks, timestamp_scale_ns);
        let mut video = video;
        index_block(
            reader,
            start,
            len,
            cluster_ts,
            timestamp_scale_ns,
            Some(!has_reference),
            block_duration,
            &mut video,
            audio,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "block indexing state passed from Cluster/BlockGroup"
)]
fn index_block<R: Read + Seek>(
    reader: &mut R,
    payload_start: u64,
    payload_len: u64,
    cluster_ts: u64,
    timestamp_scale_ns: u64,
    explicit_keyframe: Option<bool>,
    duration: Duration,
    video: &mut Option<&mut SelectedVideo>,
    audio: &mut [SelectedAudio],
) -> Result<(), MkvError> {
    if !(4..=MAX_BLOCK_BYTES).contains(&payload_len) {
        return Ok(());
    }
    let payload_end = payload_start
        .checked_add(payload_len)
        .ok_or(MkvError::Limit("block offset overflow"))?;
    reader.seek(SeekFrom::Start(payload_start))?;

    let (track_num, track_len) = read_vint_reader(reader, payload_end)?;
    if payload_start + track_len as u64 + 3 > payload_end {
        return Err(MkvError::Malformed("truncated block header"));
    }
    let mut fixed = [0u8; 3];
    reader.read_exact(&mut fixed)?;
    let rel_ts = i16::from_be_bytes([fixed[0], fixed[1]]);
    let flags = fixed[2];
    let keyframe = explicit_keyframe.unwrap_or(flags & 0x80 != 0);
    let lacing = (flags >> 1) & 0x03;

    let want_video = video.as_ref().is_some_and(|v| v.number == track_num);
    let audio_slot = if want_video {
        None
    } else {
        audio
            .binary_search_by_key(&track_num, |selected| selected.number)
            .ok()
    };
    if !want_video && audio_slot.is_none() {
        return Ok(());
    }

    let abs_ticks_signed = (i128::from(cluster_ts) + i128::from(rel_ts)).max(0);
    let abs_ticks = u64::try_from(abs_ticks_signed).unwrap_or(u64::MAX);
    let base_pts = ticks_to_duration(abs_ticks, timestamp_scale_ns);

    let frames = parse_laced_frames_reader(reader, payload_end, lacing)?;
    let frame_count = u32::try_from(frames.len()).unwrap_or(1).max(1);

    if want_video && let Some(selected) = video {
        let per_frame_dur = if !duration.is_zero() {
            duration / frame_count
        } else if frames.len() > 1 {
            selected.default_duration
        } else {
            Duration::ZERO
        };
        for (i, (offset, size)) in frames.into_iter().enumerate() {
            if selected.track.samples.len() >= MAX_SAMPLES {
                return Err(MkvError::Limit("video sample count exceeds 2M"));
            }
            let pts = base_pts.saturating_add(per_frame_dur.saturating_mul(i as u32));
            selected.track.samples.push(VideoSample {
                offset,
                size,
                dts: pts,
                pts,
                duration: per_frame_dur,
                keyframe: keyframe && i == 0,
            });
        }
    } else if let Some(selected) = audio_slot.and_then(|slot| audio.get_mut(slot)) {
        let per_frame_dur = if duration.is_zero() {
            selected.default_duration
        } else {
            duration / frame_count
        };
        for (i, (offset, size)) in frames.into_iter().enumerate() {
            if selected.track.samples.len() >= MAX_SAMPLES {
                return Err(MkvError::Limit("audio sample count exceeds 2M"));
            }
            let pts = base_pts.saturating_add(per_frame_dur.saturating_mul(i as u32));
            selected.track.samples.push(AudioSample {
                offset,
                size,
                pts,
                duration: per_frame_dur,
            });
        }
    }
    Ok(())
}

fn parse_laced_frames_reader<R: Read + Seek>(
    reader: &mut R,
    payload_end: u64,
    lacing: u8,
) -> Result<Vec<(u64, u32)>, MkvError> {
    if lacing == 0 {
        let start = reader.stream_position()?;
        let size = u32::try_from(payload_end.saturating_sub(start))
            .map_err(|_| MkvError::Limit("block frame exceeds 4 GiB"))?;
        return Ok(vec![(start, size)]);
    }
    if reader.stream_position()? >= payload_end {
        return Err(MkvError::Malformed("missing lace frame count"));
    }
    let mut count_byte = [0u8; 1];
    reader.read_exact(&mut count_byte)?;
    let count = usize::from(count_byte[0]) + 1;
    if count > MAX_LACE_FRAMES {
        return Err(MkvError::Limit("laced frame count exceeds 256"));
    }
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        1 => {
            for _ in 0..(count - 1) {
                sizes.push(read_xiph_size_reader(reader, payload_end)?);
            }
        }
        2 => {
            let start = reader.stream_position()?;
            let body_len = payload_end.saturating_sub(start);
            let count_u64 = count as u64;
            if !body_len.is_multiple_of(count_u64) {
                return Err(MkvError::Malformed(
                    "fixed-size lace payload not divisible by frame count",
                ));
            }
            let frame_len = body_len / count_u64;
            let size_u32 =
                u32::try_from(frame_len).map_err(|_| MkvError::Limit("frame too large"))?;
            let mut offset = start;
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                out.push((offset, size_u32));
                offset += frame_len;
            }
            return Ok(out);
        }
        3 => {
            if count > 1 {
                let (first, _) = read_vint_reader(reader, payload_end)?;
                sizes.push(first);
                let mut prev = first.cast_signed();
                for _ in 1..(count - 1) {
                    let (delta, _) = read_signed_vint_reader(reader, payload_end)?;
                    prev = prev
                        .checked_add(delta)
                        .filter(|&v| v >= 0)
                        .ok_or(MkvError::Malformed("negative EBML lace frame size"))?;
                    sizes.push(prev.cast_unsigned());
                }
            }
        }
        _ => return Err(MkvError::Malformed("unknown lacing mode")),
    }
    let mut offset = reader.stream_position()?;
    let mut out = Vec::with_capacity(count);
    for sz in sizes {
        let size_u32 = u32::try_from(sz).map_err(|_| MkvError::Limit("frame too large"))?;
        if offset.saturating_add(sz) > payload_end {
            return Err(MkvError::Malformed("laced frame extends past block"));
        }
        out.push((offset, size_u32));
        offset += sz;
    }
    let last_size = u32::try_from(payload_end.saturating_sub(offset))
        .map_err(|_| MkvError::Limit("last laced frame too large"))?;
    out.push((offset, last_size));
    Ok(out)
}

fn read_xiph_size_reader<R: Read + Seek>(reader: &mut R, limit: u64) -> Result<u64, MkvError> {
    let mut total = 0u64;
    let mut byte = [0u8; 1];
    loop {
        if reader.stream_position()? >= limit {
            return Err(MkvError::Malformed("truncated Xiph lace length"));
        }
        reader.read_exact(&mut byte)?;
        total = total
            .checked_add(u64::from(byte[0]))
            .ok_or(MkvError::Limit("Xiph lace length overflow"))?;
        if byte[0] != 255 {
            return Ok(total);
        }
    }
}

fn read_vint_reader<R: Read + Seek>(reader: &mut R, limit: u64) -> Result<(u64, usize), MkvError> {
    let pos = reader.stream_position()?;
    if pos >= limit {
        return Err(MkvError::Malformed("unexpected EOF reading VINT"));
    }
    let mut buf = [0u8; 8];
    reader.read_exact(&mut buf[..1])?;
    let len = vint_len(buf[0], 8)?;
    if pos + len as u64 > limit {
        return Err(MkvError::Malformed("truncated VINT"));
    }
    if len > 1 {
        reader.read_exact(&mut buf[1..len])?;
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(buf[0] & mask);
    for &b in &buf[1..len] {
        val = (val << 8) | u64::from(b);
    }
    Ok((val, len))
}

fn read_signed_vint_reader<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<(i64, usize), MkvError> {
    let (unsigned, len) = read_vint_reader(reader, limit)?;
    let bias = (1i64 << (7 * len - 1)) - 1;
    Ok((unsigned.cast_signed() - bias, len))
}

fn ticks_to_duration(ticks: u64, scale_ns: u64) -> Duration {
    let nanos = u128::from(ticks).saturating_mul(u128::from(scale_ns));
    let secs = u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX);
    let subsec = (nanos % 1_000_000_000) as u32;
    Duration::new(secs, subsec)
}

fn read_element_header<R: Read + Seek>(
    reader: &mut R,
    limit: u64,
) -> Result<Option<(u32, Option<u64>)>, MkvError> {
    let pos = reader.stream_position()?;
    if pos >= limit {
        return Ok(None);
    }
    let mut first = [0u8; 1];
    reader.read_exact(&mut first)?;
    let id_len = vint_len(first[0], 4)?;
    if pos + id_len as u64 > limit {
        return Ok(None);
    }
    let mut id_bytes = [0u8; 4];
    id_bytes[0] = first[0];
    if id_len > 1 {
        reader.read_exact(&mut id_bytes[1..id_len])?;
    }
    let mut id = 0u32;
    for &b in &id_bytes[..id_len] {
        id = (id << 8) | u32::from(b);
    }

    let pos_after_id = reader.stream_position()?;
    if pos_after_id >= limit {
        return Ok(None);
    }
    reader.read_exact(&mut first)?;
    let size_len = vint_len(first[0], 8)?;
    if pos_after_id + size_len as u64 > limit {
        return Ok(None);
    }
    let mut size_bytes = [0u8; 8];
    size_bytes[0] = first[0];
    if size_len > 1 {
        reader.read_exact(&mut size_bytes[1..size_len])?;
    }
    let mask = (1u8 << (8 - size_len)) - 1;
    let mut value = u64::from(size_bytes[0] & mask);
    let mut all_ones = (size_bytes[0] & mask) == mask;
    for &b in &size_bytes[1..size_len] {
        value = (value << 8) | u64::from(b);
        all_ones &= b == 0xFF;
    }
    Ok(Some((id, (!all_ones).then_some(value))))
}

fn skip_element<R: Seek>(reader: &mut R, size: Option<u64>, limit: u64) -> Result<(), MkvError> {
    if let Some(len) = size {
        let next = reader.stream_position()?.saturating_add(len).min(limit);
        reader.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}

fn read_bounded_bytes<R: Read>(reader: &mut R, len: u64, max: usize) -> Result<Vec<u8>, MkvError> {
    let len_usize = usize::try_from(len).map_err(|_| MkvError::Limit("element size overflow"))?;
    if len_usize > max {
        return Err(MkvError::Limit("header element exceeds parser limit"));
    }
    let mut buf = vec![0u8; len_usize];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn vint_len(first: u8, max_len: usize) -> Result<usize, MkvError> {
    if first == 0 {
        return Err(MkvError::Malformed("zero VINT marker byte"));
    }
    let len = first.leading_zeros() as usize + 1;
    if len > max_len {
        return Err(MkvError::Malformed("VINT length exceeds maximum"));
    }
    Ok(len)
}

fn read_vint_value_slice(bytes: &[u8]) -> Result<(u64, usize), MkvError> {
    let &first = bytes
        .first()
        .ok_or(MkvError::Malformed("unexpected EOF reading VINT"))?;
    let len = vint_len(first, 8)?;
    if bytes.len() < len {
        return Err(MkvError::Malformed("truncated VINT"));
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(first & mask);
    for &b in &bytes[1..len] {
        val = (val << 8) | u64::from(b);
    }
    Ok((val, len))
}

fn read_uint_be(bytes: &[u8]) -> Result<u64, MkvError> {
    if bytes.len() > 8 {
        return Err(MkvError::Malformed("EBML integer wider than 8 bytes"));
    }
    let mut val = 0u64;
    for &b in bytes {
        val = (val << 8) | u64::from(b);
    }
    Ok(val)
}

fn read_float_be(bytes: &[u8]) -> Result<f64, MkvError> {
    match bytes.len() {
        4 => Ok(f64::from(f32::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3],
        ]))),
        8 => Ok(f64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])),
        0 => Ok(0.0),
        _ => Err(MkvError::Malformed("EBML float not 4 or 8 bytes")),
    }
}

struct SliceCursor<'a>(&'a [u8]);

impl<'a> SliceCursor<'a> {
    fn next_element(&mut self) -> Result<Option<(u32, &'a [u8])>, MkvError> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let id_len = vint_len(self.0[0], 4)?;
        if self.0.len() < id_len {
            return Err(MkvError::Malformed("truncated element ID"));
        }
        let mut id = 0u32;
        for &b in &self.0[..id_len] {
            id = (id << 8) | u32::from(b);
        }
        self.0 = &self.0[id_len..];
        let (size, size_len) = read_vint_value_slice(self.0)?;
        self.0 = &self.0[size_len..];
        let len = usize::try_from(size)
            .ok()
            .filter(|&l| l <= self.0.len())
            .ok_or(MkvError::Malformed("element extends past parent"))?;
        let (payload, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(Some((id, payload)))
    }
}

#[cfg(test)]
mod tests;
