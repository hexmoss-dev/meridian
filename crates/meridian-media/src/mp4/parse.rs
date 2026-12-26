//! Parsing `moov` track tables, codec configuration records, and `moof`
//! fragments into flat sample indices.

#[cfg(test)]
pub(super) mod codecs;
#[cfg(not(test))]
mod codecs;
mod fragments;
mod sample_table;

use std::{collections::HashMap, time::Duration};

use crate::{container::VideoCodec, nal::ParameterSets};

#[cfg(test)]
use self::codecs::parse_audio_entry;
use self::sample_table::parse_stbl;
pub(crate) use self::{
    codecs::{parse_avcc, parse_hvcc},
    fragments::parse_moof,
};
use super::{
    AudioCodec, AudioSample, AudioTrack, Mp4Error, Orientation, VideoSample, VideoTrack,
    boxes::Cursor, label,
};

// Matches mkv::MAX_TRACKS; covers multi-angle, multi-audio, and subtitle tracks.
const MAX_TRACKS: usize = 64;
/// Maximum samples indexed per track (~9 hours at 60 fps).
const MAX_TRACK_SAMPLES: usize = 2_000_000;
// Caps aggregate indexed samples across video and audio tracks to bound memory.
const MAX_TOTAL_SAMPLES: usize = MAX_TRACK_SAMPLES * 2;

#[derive(Default, Clone, Copy)]
pub(crate) struct TrexDefaults {
    pub sample_duration: u32,
    pub sample_size: u32,
    pub sample_flags: u32,
}

pub(crate) struct ParsedTrack {
    pub id: u32,
    pub timescale: u32,
    pub orientation: Orientation,
    pub kind: TrackKind,
    pub stbl_samples: Vec<RawSample>,
    pub next_decode_time: u64,
    pub language: Option<String>,
    pub title: Option<String>,
}

struct MediaInfo {
    timescale: u32,
    language: Option<String>,
    kind: TrackKind,
    samples: Vec<RawSample>,
}

pub(crate) enum TrackKind {
    Video(VideoDescriptor),
    Audio(AudioDescriptor),
    Other,
}

pub(crate) struct VideoDescriptor {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub nal_length_size: u8,
    pub parameter_sets: ParameterSets,
    pub parameter_sets_annex_b: Vec<u8>,
}

pub(crate) struct AudioDescriptor {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    pub pre_skip: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct RawSample {
    pub offset: u64,
    pub size: u32,
    pub dts: i64,
    pub pts: i64,
    pub duration: u32,
    pub keyframe: bool,
}

pub(crate) fn parse_moov(
    body: &[u8],
    file_len: u64,
) -> Result<(Vec<ParsedTrack>, HashMap<u32, TrexDefaults>), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let mut tracks = Vec::new();
    let mut defaults = HashMap::new();
    let mut track_count = 0usize;
    let mut total_samples = 0usize;
    while let Some((kind, child)) = cursor.next_child()? {
        match &kind {
            b"trak" => {
                if track_count >= MAX_TRACKS {
                    return Err(Mp4Error::Limit("track count exceeds limit"));
                }
                track_count += 1;
                if let Some(track) = parse_trak(child, file_len, &mut total_samples)? {
                    tracks.push(track);
                }
            }
            b"mvex" => parse_mvex(child, &mut defaults)?,
            _ => {}
        }
    }
    Ok((tracks, defaults))
}

fn parse_mvex(body: &[u8], defaults: &mut HashMap<u32, TrexDefaults>) -> Result<(), Mp4Error> {
    let mut cursor = Cursor::new(body);
    while let Some((kind, child)) = cursor.next_child()? {
        if &kind == b"trex" {
            let mut trex = Cursor::new(child);
            let _ = trex.full_box()?;
            let track_id = trex.u32()?;
            let _desc = trex.u32()?;
            let sample_duration = trex.u32()?;
            let sample_size = trex.u32()?;
            let sample_flags = trex.u32()?;
            defaults.insert(
                track_id,
                TrexDefaults {
                    sample_duration,
                    sample_size,
                    sample_flags,
                },
            );
        }
    }
    Ok(())
}

fn parse_trak(
    body: &[u8],
    file_len: u64,
    total_samples: &mut usize,
) -> Result<Option<ParsedTrack>, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let mut id = 0u32;
    let mut orientation = Orientation::Normal;
    let mut mdia = None;
    let mut title = None;
    while let Some((kind, child)) = cursor.next_child()? {
        match &kind {
            b"tkhd" => (id, orientation) = parse_tkhd(child)?,
            b"mdia" => mdia = Some(child),
            b"udta" => title = parse_udta_name(child)?,
            _ => {}
        }
    }
    let Some(mdia) = mdia else {
        return Ok(None);
    };
    let info = parse_mdia(mdia, file_len, total_samples)?;
    if matches!(info.kind, TrackKind::Other) {
        return Ok(None);
    }
    let next_decode_time = info.samples.last().map_or(0, |s| {
        (s.dts.max(0) as u64).saturating_add(u64::from(s.duration))
    });
    Ok(Some(ParsedTrack {
        id,
        timescale: info.timescale,
        orientation,
        kind: info.kind,
        stbl_samples: info.samples,
        next_decode_time,
        language: info.language,
        title,
    }))
}

fn parse_udta_name(body: &[u8]) -> Result<Option<String>, Mp4Error> {
    let mut cursor = Cursor::new(body);
    while let Some((kind, child)) = cursor.next_child()? {
        if &kind == b"name" {
            return Ok(label(child));
        }
    }
    Ok(None)
}

fn parse_tkhd(body: &[u8]) -> Result<(u32, Orientation), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_box()?;
    let track_id = if version == 1 {
        cursor.skip(16)?;
        let id = cursor.u32()?;
        cursor.skip(12)?;
        id
    } else {
        cursor.skip(8)?;
        let id = cursor.u32()?;
        cursor.skip(8)?;
        id
    };
    cursor.skip(16)?;
    let mut matrix = [0i32; 9];
    for entry in &mut matrix {
        *entry = cursor.i32()?;
    }
    Ok((track_id, orientation_from_matrix(matrix)))
}

pub(crate) fn orientation_from_matrix(matrix: [i32; 9]) -> Orientation {
    let sign = |value: i32| -> i8 {
        if value > 0x4000 {
            1
        } else if value < -0x4000 {
            -1
        } else {
            0
        }
    };
    match (
        sign(matrix[0]),
        sign(matrix[1]),
        sign(matrix[3]),
        sign(matrix[4]),
    ) {
        (0, 1, -1, 0) => Orientation::Rotate90,
        (-1, 0, 0, -1) => Orientation::Rotate180,
        (0, -1, 1, 0) => Orientation::Rotate270,
        (-1, 0, 0, 1) => Orientation::Flipped,
        (0, 1, 1, 0) => Orientation::Flipped90,
        (1, 0, 0, -1) => Orientation::Flipped180,
        (0, -1, -1, 0) => Orientation::Flipped270,
        _ => Orientation::Normal,
    }
}

fn parse_mdia(
    body: &[u8],
    file_len: u64,
    total_samples: &mut usize,
) -> Result<MediaInfo, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let mut timescale = 0u32;
    let mut language = None;
    let mut extended_language = None;
    let mut handler = [0u8; 4];
    let mut minf = None;
    while let Some((kind, child)) = cursor.next_child()? {
        match &kind {
            b"mdhd" => (timescale, language) = parse_mdhd(child)?,
            b"elng" => extended_language = parse_elng(child)?,
            b"hdlr" => handler = parse_hdlr(child)?,
            b"minf" => minf = Some(child),
            _ => {}
        }
    }
    let mut media = MediaInfo {
        timescale: timescale.max(1),
        language: extended_language.or(language),
        kind: TrackKind::Other,
        samples: Vec::new(),
    };
    let Some(minf) = minf else {
        return Ok(media);
    };
    let mut minf_cursor = Cursor::new(minf);
    let mut stbl = None;
    while let Some((kind, child)) = minf_cursor.next_child()? {
        if &kind == b"stbl" {
            stbl = Some(child);
        }
    }
    let Some(stbl) = stbl else {
        return Ok(media);
    };
    (media.kind, media.samples) = parse_stbl(stbl, handler, file_len, total_samples)?;
    Ok(media)
}

fn parse_mdhd(body: &[u8]) -> Result<(u32, Option<String>), Mp4Error> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_box()?;
    let timescale = if version == 1 {
        cursor.skip(16)?;
        let timescale = cursor.u32()?;
        cursor.skip(8)?;
        timescale
    } else {
        cursor.skip(8)?;
        let timescale = cursor.u32()?;
        cursor.skip(4)?;
        timescale
    };
    let language = if cursor.remaining() >= 2 {
        packed_language(cursor.u16()?)
    } else {
        None
    };
    Ok((timescale, language))
}

/// ISO 639-2/T code packed as three 5-bit letters offset from 0x60.
fn packed_language(packed: u16) -> Option<String> {
    let letters = [10u16, 5, 0].map(|shift| 0x60 + ((packed >> shift) & 0x1f) as u8);
    if !letters.iter().all(u8::is_ascii_lowercase) {
        return None;
    }
    label(&letters)
}

fn parse_elng(body: &[u8]) -> Result<Option<String>, Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    Ok(label(cursor.take(cursor.remaining())?))
}

fn parse_hdlr(body: &[u8]) -> Result<[u8; 4], Mp4Error> {
    let mut cursor = Cursor::new(body);
    let _ = cursor.full_box()?;
    cursor.skip(4)?;
    let bytes = cursor.take(4)?;
    Ok([bytes[0], bytes[1], bytes[2], bytes[3]])
}

pub(crate) fn finalize_tracks(
    tracks: Vec<ParsedTrack>,
) -> Result<(VideoTrack, Vec<AudioTrack>), Mp4Error> {
    let (video, audio) = split_tracks(tracks);
    let video = video.ok_or(Mp4Error::NoVideoTrack)?;
    // Use a single shared presentation origin across video and audio so any
    // start-time offset between the tracks is preserved for A/V sync.
    let origin_nanos = std::iter::once(min_pts_nanos(&video.samples, video.timescale))
        .chain(
            audio
                .iter()
                .map(|raw| min_pts_nanos(&raw.samples, raw.timescale)),
        )
        .flatten()
        .min()
        .unwrap_or(0);
    Ok((
        build_video_track(video, origin_nanos),
        audio
            .into_iter()
            .map(|raw| build_audio_track(raw, origin_nanos))
            .collect(),
    ))
}

pub(crate) fn finalize_audio_tracks(tracks: Vec<ParsedTrack>) -> Result<Vec<AudioTrack>, Mp4Error> {
    let (_, audio) = split_tracks(tracks);
    if audio.is_empty() {
        return Err(Mp4Error::Malformed("MP4 has no supported audio track"));
    }
    let origin_nanos = audio
        .iter()
        .filter_map(|raw| min_pts_nanos(&raw.samples, raw.timescale))
        .min()
        .unwrap_or(0);
    Ok(audio
        .into_iter()
        .map(|raw| build_audio_track(raw, origin_nanos))
        .collect())
}

/// Tracks with the times their samples state, for media segments placed
/// on a timeline by their container.
pub(crate) fn fragment_tracks(tracks: Vec<ParsedTrack>) -> (Option<VideoTrack>, Vec<AudioTrack>) {
    let (video, audio) = split_tracks(tracks);
    (
        video.map(|raw| build_video_track(raw, 0)),
        audio
            .into_iter()
            .map(|raw| build_audio_track(raw, 0))
            .collect(),
    )
}

/// The first video track and every audio track.
fn split_tracks(tracks: Vec<ParsedTrack>) -> (Option<RawVideo>, Vec<RawAudio>) {
    let mut video = None;
    let mut audio = Vec::new();
    for track in tracks {
        match track.kind {
            TrackKind::Video(desc) if video.is_none() => {
                video = Some(RawVideo {
                    desc,
                    timescale: track.timescale,
                    orientation: track.orientation,
                    samples: track.stbl_samples,
                });
            }
            TrackKind::Audio(desc) => audio.push(RawAudio {
                desc,
                timescale: track.timescale,
                samples: track.stbl_samples,
                language: track.language,
                title: track.title,
            }),
            _ => {}
        }
    }
    (video, audio)
}

struct RawVideo {
    desc: VideoDescriptor,
    timescale: u32,
    orientation: Orientation,
    samples: Vec<RawSample>,
}

struct RawAudio {
    desc: AudioDescriptor,
    timescale: u32,
    samples: Vec<RawSample>,
    language: Option<String>,
    title: Option<String>,
}

fn min_pts_nanos(raw: &[RawSample], timescale: u32) -> Option<i128> {
    raw.iter()
        .map(|s| signed_ticks_to_nanos(s.pts, timescale))
        .min()
}

fn build_video_track(raw: RawVideo, origin_nanos: i128) -> VideoTrack {
    let timescale = raw.timescale;
    let samples: Vec<VideoSample> = raw
        .samples
        .iter()
        .map(|s| VideoSample {
            offset: s.offset,
            size: s.size,
            dts: shifted_duration(s.dts, timescale, origin_nanos),
            pts: shifted_duration(s.pts, timescale, origin_nanos),
            duration: ticks_to_duration(u64::from(s.duration), timescale),
            keyframe: s.keyframe,
        })
        .collect();
    let duration = samples
        .iter()
        .map(|s| s.pts.saturating_add(s.duration))
        .max()
        .unwrap_or(Duration::ZERO);
    let desc = raw.desc;
    VideoTrack {
        codec: desc.codec,
        width: desc.width,
        height: desc.height,
        orientation: raw.orientation,
        nal_length_size: desc.nal_length_size,
        parameter_sets: desc.parameter_sets,
        parameter_sets_annex_b: desc.parameter_sets_annex_b,
        timescale,
        duration,
        samples,
    }
}

fn build_audio_track(raw: RawAudio, origin_nanos: i128) -> AudioTrack {
    let samples: Vec<AudioSample> = raw
        .samples
        .iter()
        .map(|s| AudioSample {
            offset: s.offset,
            size: s.size,
            pts: shifted_duration(s.pts, raw.timescale, origin_nanos),
            duration: ticks_to_duration(u64::from(s.duration), raw.timescale),
        })
        .collect();
    AudioTrack {
        codec: raw.desc.codec,
        sample_rate: raw.desc.sample_rate,
        channels: raw.desc.channels,
        pre_skip: raw.desc.pre_skip,
        timescale: raw.timescale,
        samples,
        language: raw.language,
        title: raw.title,
    }
}

fn signed_ticks_to_nanos(ticks: i64, timescale: u32) -> i128 {
    let scale = i128::from(timescale.max(1));
    (i128::from(ticks) * 1_000_000_000) / scale
}

fn shifted_duration(ticks: i64, timescale: u32, origin_nanos: i128) -> Duration {
    let nanos = signed_ticks_to_nanos(ticks, timescale)
        .saturating_sub(origin_nanos)
        .max(0);
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

fn ticks_to_duration(ticks: u64, timescale: u32) -> Duration {
    let scale = u128::from(timescale.max(1));
    let nanos = (u128::from(ticks) * 1_000_000_000) / scale;
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests;
