//! Pure-Rust EBML / Matroska / `WebM` demuxer supporting H.264, H.265, VP8, VP9,
//! and AV1 video tracks plus Opus, Vorbis, AAC, MP3, FLAC, ALAC, AC-3, E-AC-3
//! and PCM audio tracks.

mod ebml;
mod tracks;

use std::{
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

#[cfg(test)]
use self::tracks::{RawTrack, audio_codec, orientation_from_roll};
use self::{
    ebml::{
        read_bounded_bytes, read_element_header, read_signed_vint_reader, read_uint_be,
        read_vint_reader, read_xiph_size_reader, skip_element, ticks_to_duration,
    },
    tracks::{SelectedAudio, SelectedVideo, parse_info, parse_tracks, select_tracks},
};
#[cfg(test)]
use crate::mp4::AudioCodec;
use crate::{
    container::VideoCodec,
    mp4::{AudioSample, AudioTrack, Mp4Error, Orientation, VideoSample},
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
/// Maximum size of a single Info/Tracks header element read into memory (16 MiB).
const MAX_HEADER_ELEMENT_BYTES: usize = 16 << 20;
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

/// Maximum total samples indexed across all tracks combined.
const MAX_TOTAL_SAMPLES: usize = 4_000_000;

fn parse_segment<R: Read + Seek>(
    reader: &mut R,
    seg_end: u64,
) -> Result<(Option<SelectedVideo>, Vec<SelectedAudio>), MkvError> {
    parse_segment_with_limit(reader, seg_end, MAX_TOTAL_SAMPLES)
}

struct SampleIndex<'a> {
    video: Option<&'a mut SelectedVideo>,
    audio: &'a mut [SelectedAudio],
    total_samples: usize,
    max_total_samples: usize,
}

fn parse_segment_with_limit<R: Read + Seek>(
    reader: &mut R,
    seg_end: u64,
    max_total_samples: usize,
) -> Result<(Option<SelectedVideo>, Vec<SelectedAudio>), MkvError> {
    let mut timestamp_scale_ns = DEFAULT_TIMESTAMP_SCALE_NS;
    let mut info_duration_ticks: Option<f64> = None;
    let mut video_track: Option<SelectedVideo> = None;
    let mut audio_tracks: Vec<SelectedAudio> = Vec::new();
    let mut total_samples = 0usize;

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
                let mut index = SampleIndex {
                    video: video_track.as_mut(),
                    audio: &mut audio_tracks,
                    total_samples,
                    max_total_samples,
                };
                parse_cluster(reader, elem_end, timestamp_scale_ns, &mut index)?;
                total_samples = index.total_samples;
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
    index: &mut SampleIndex<'_>,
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
                index_block(
                    reader,
                    payload_start,
                    elem_end - payload_start,
                    cluster_ts,
                    timestamp_scale_ns,
                    None,
                    Duration::ZERO,
                    index,
                )?;
            }
            ID_BLOCK_GROUP => {
                parse_block_group(reader, elem_end, cluster_ts, timestamp_scale_ns, index)?;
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
    index: &mut SampleIndex<'_>,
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
        index_block(
            reader,
            start,
            len,
            cluster_ts,
            timestamp_scale_ns,
            Some(!has_reference),
            block_duration,
            index,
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
    index: &mut SampleIndex<'_>,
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

    let want_video = index.video.as_ref().is_some_and(|v| v.number == track_num);
    let audio_slot = if want_video {
        None
    } else {
        index
            .audio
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

    if want_video && let Some(selected) = index.video.as_deref_mut() {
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
            if index.total_samples >= index.max_total_samples {
                return Err(MkvError::Limit("total sample count exceeds 4M"));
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
            index.total_samples += 1;
        }
    } else if let Some(selected) = audio_slot.and_then(|slot| index.audio.get_mut(slot)) {
        let per_frame_dur = if duration.is_zero() {
            selected.default_duration
        } else {
            duration / frame_count
        };
        for (i, (offset, size)) in frames.into_iter().enumerate() {
            if selected.track.samples.len() >= MAX_SAMPLES {
                return Err(MkvError::Limit("audio sample count exceeds 2M"));
            }
            if index.total_samples >= index.max_total_samples {
                return Err(MkvError::Limit("total sample count exceeds 4M"));
            }
            let pts = base_pts.saturating_add(per_frame_dur.saturating_mul(i as u32));
            selected.track.samples.push(AudioSample {
                offset,
                size,
                pts,
                duration: per_frame_dur,
            });
            index.total_samples += 1;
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

#[cfg(test)]
mod tests;
