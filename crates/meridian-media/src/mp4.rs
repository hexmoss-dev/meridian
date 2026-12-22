//! Pure-Rust MP4 / ISO BMFF demuxer supporting standard (`moov`/`stbl`) and
//! fragmented (`mvex`/`moof`/`mdat`) files with H.264/HEVC/AV1/VP9/VP8 video,
//! `tkhd` display orientation, and AAC, Opus, MP3, MP2, FLAC, ALAC, AC-3,
//! E-AC-3, DTS, `TrueHD` and PCM audio tracks.

mod boxes;
mod parse;

pub(crate) use parse::{orientation_from_matrix, parse_avcc, parse_hvcc};

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

use crate::{container::VideoCodec, nal::ParameterSets};

/// Maximum single video or audio sample read into memory (64 MiB).
const MAX_SAMPLE_BYTES: usize = 64 << 20;
/// Maximum total `moof` bytes buffered before `moov` appears (32 MiB).
const MAX_PENDING_MOOF_BYTES: usize = 32 << 20;
const ANNEX_B_START_CODE: [u8; 4] = [0, 0, 0, 1];

#[derive(Debug, thiserror::Error)]
pub enum Mp4Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("malformed MP4: {0}")]
    Malformed(&'static str),
    #[error("MP4 exceeds parser bound: {0}")]
    Limit(&'static str),
    #[error("MP4 has no supported video track")]
    NoVideoTrack,
}

/// Orthogonal display orientation parsed from a track's `tkhd` matrix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    #[default]
    Normal,
    /// 90 degrees clockwise in display coordinates.
    Rotate90,
    /// 180 degrees.
    Rotate180,
    /// 270 degrees clockwise (90 degrees counter-clockwise).
    Rotate270,
    /// Horizontal mirror.
    Flipped,
    /// Horizontal mirror + 90 degrees clockwise.
    Flipped90,
    /// Horizontal mirror + 180 degrees.
    Flipped180,
    /// Horizontal mirror + 270 degrees clockwise.
    Flipped270,
}

impl Orientation {
    /// Wire value matching `wl_output::Transform` / `meridian_canvas::Transform`.
    pub const fn transform_wire(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Rotate90 => 1,
            Self::Rotate180 => 2,
            Self::Rotate270 => 3,
            Self::Flipped => 4,
            Self::Flipped90 => 5,
            Self::Flipped180 => 6,
            Self::Flipped270 => 7,
        }
    }
}

/// One indexed video sample in an MP4 file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSample {
    pub offset: u64,
    pub size: u32,
    pub dts: Duration,
    pub pts: Duration,
    pub duration: Duration,
    pub keyframe: bool,
}

/// Decoded video track metadata and sample table.
#[derive(Debug, Clone)]
pub struct VideoTrack {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub orientation: Orientation,
    pub nal_length_size: u8,
    pub parameter_sets: ParameterSets,
    /// Full Annex B sequence of all parameter sets parsed from `avcC`/`hvcC`
    /// (preserving multiple SPS/PPS entries when present).
    pub parameter_sets_annex_b: Vec<u8>,
    pub timescale: u32,
    pub duration: Duration,
    pub samples: Vec<VideoSample>,
}

impl VideoTrack {
    /// Returns the index of the latest keyframe at or before `target` (or `0`).
    pub fn keyframe_index_at(&self, target: Duration) -> Option<usize> {
        if self.samples.is_empty() {
            return None;
        }
        let mut best: Option<(usize, Duration)> = None;
        for (index, sample) in self.samples.iter().enumerate() {
            if sample.keyframe
                && sample.pts <= target
                && best.is_none_or(|(_, best_pts)| sample.pts >= best_pts)
            {
                best = Some((index, sample.pts));
            }
        }
        Some(best.map_or(0, |(index, _)| index))
    }

    /// Largest single video sample size in bytes, plus parameter set overhead.
    pub fn largest_annex_b_bytes(&self) -> usize {
        let max_sample = self
            .samples
            .iter()
            .map(|s| s.size as usize)
            .max()
            .unwrap_or(0);
        let sets_len = if self.parameter_sets_annex_b.is_empty() {
            self.parameter_sets.annex_b().len()
        } else {
            self.parameter_sets_annex_b.len()
        };
        max_sample.saturating_add(sets_len).saturating_add(4096)
    }
}

/// Supported container audio codecs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCodec {
    /// Raw AAC access units configured by the `esds` `AudioSpecificConfig` bytes.
    Aac { config: Vec<u8> },
    /// Opus packets (always decoded at 48 kHz).
    Opus,
    /// Multistream Opus packets configured by an RFC 7845 `OpusHead` header.
    OpusMultistream { head: Vec<u8> },
    /// Vorbis packets configured by the three Xiph header packets (ident, comment, setup).
    Vorbis { headers: [Vec<u8>; 3] },
    /// MPEG-1/2 Layer III frames.
    Mp3,
    /// MPEG-1/2 Layer II frames.
    Mp2,
    /// FLAC frames configured by the 34-byte `STREAMINFO` block body.
    Flac { stream_info: Vec<u8> },
    /// ALAC frames configured by the 24- or 48-byte `ALACSpecificConfig`.
    Alac { config: Vec<u8> },
    /// AC-3 frames.
    Ac3,
    /// E-AC-3 frames.
    Eac3,
    /// DTS (DCA) frames.
    Dts,
    /// Dolby `TrueHD` frames.
    TrueHd,
    /// Linear PCM frames of `bits`-wide samples.
    Pcm {
        bits: u8,
        float: bool,
        big_endian: bool,
    },
}

impl AudioCodec {
    /// The codec's common name, for messages.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Aac { .. } => "AAC",
            Self::Opus | Self::OpusMultistream { .. } => "Opus",
            Self::Vorbis { .. } => "Vorbis",
            Self::Mp3 => "MP3",
            Self::Mp2 => "MP2",
            Self::Flac { .. } => "FLAC",
            Self::Alac { .. } => "ALAC",
            Self::Ac3 => "AC-3",
            Self::Eac3 => "E-AC-3",
            Self::Dts => "DTS",
            Self::TrueHd => "TrueHD",
            Self::Pcm { .. } => "PCM",
        }
    }
}

/// One indexed audio sample in an MP4 file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSample {
    pub offset: u64,
    pub size: u32,
    pub pts: Duration,
    pub duration: Duration,
}

/// Decoded audio track metadata and sample table.
#[derive(Debug, Clone)]
pub struct AudioTrack {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    pub pre_skip: u16,
    pub timescale: u32,
    pub samples: Vec<AudioSample>,
    /// ISO 639-2 or BCP 47 language tag, when the container names one.
    pub language: Option<String>,
    /// The track's title, when the container names one.
    pub title: Option<String>,
}

impl AudioTrack {
    /// First audio sample whose presentation time is at or after `target`.
    pub fn sample_index_at(&self, target: Duration) -> usize {
        self.samples.partition_point(|sample| sample.pts < target)
    }
}

/// Parsed MP4 track index.
#[derive(Debug, Clone)]
pub struct Mp4Index {
    pub video: VideoTrack,
    /// Every supported audio track, in file order.
    pub audio: Vec<AudioTrack>,
}

impl Mp4Index {
    /// Parses an MP4 file from disk.
    ///
    /// # Errors
    /// When the file cannot be read, is malformed, or has no supported video track.
    pub fn open(path: impl AsRef<Path>) -> Result<(Self, File), Mp4Error> {
        let mut file = File::open(path)?;
        let index = Self::parse(&mut file)?;
        Ok((index, file))
    }

    /// Parses an MP4 container from any seekable reader.
    ///
    /// # Errors
    /// When the stream is malformed, exceeds bounds, or lacks a supported video track.
    pub fn parse<R: Read + Seek>(reader: &mut R) -> Result<Self, Mp4Error> {
        let (video, mut audio) = parse::finalize_tracks(parse_tracks(reader)?)?;
        refine_mpeg_audio_layers(reader, &mut audio);
        Ok(Self { video, audio })
    }

    /// Parses an audio-only (or mixed) MP4/M4A container, returning every
    /// supported audio track even when no video track is present.
    ///
    /// # Errors
    /// When the stream is malformed, exceeds bounds, or lacks a supported audio track.
    pub fn parse_audio<R: Read + Seek>(reader: &mut R) -> Result<Vec<AudioTrack>, Mp4Error> {
        let mut audio = parse::finalize_audio_tracks(parse_tracks(reader)?)?;
        refine_mpeg_audio_layers(reader, &mut audio);
        Ok(audio)
    }

    /// Overall presentation duration.
    pub fn duration(&self) -> Duration {
        self.video.duration
    }

    /// Reads video sample `index` from `reader` and converts its length-prefixed
    /// NAL units into Annex B bytes in `out`, prepending parameter sets when
    /// `include_parameter_sets` is true.
    ///
    /// # Errors
    /// When reading fails or the sample exceeds bounds.
    pub fn read_video_annex_b<R: Read + Seek>(
        &self,
        reader: &mut R,
        index: usize,
        include_parameter_sets: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), Mp4Error> {
        let sample = self
            .video
            .samples
            .get(index)
            .ok_or(Mp4Error::Malformed("video sample index out of range"))?;
        let raw = read_sample_bytes(reader, sample.offset, sample.size)?;
        out.clear();
        if self.video.codec.as_nal_codec().is_some() && self.video.nal_length_size > 0 {
            if include_parameter_sets {
                if self.video.parameter_sets_annex_b.is_empty() {
                    out.extend_from_slice(&self.video.parameter_sets.annex_b());
                } else {
                    out.extend_from_slice(&self.video.parameter_sets_annex_b);
                }
            }
            length_prefixed_to_annex_b(&raw, self.video.nal_length_size, out)?;
        } else {
            out.extend_from_slice(&raw);
        }
        Ok(())
    }

    /// Reads raw packet `index` of audio track `track` from `reader` into `out`.
    ///
    /// # Errors
    /// When the file has no such audio track, reading fails, or the sample exceeds bounds.
    pub fn read_audio_packet<R: Read + Seek>(
        &self,
        reader: &mut R,
        track: usize,
        index: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), Mp4Error> {
        let audio = self
            .audio
            .get(track)
            .ok_or(Mp4Error::Malformed("MP4 has no such audio track"))?;
        let sample = audio
            .samples
            .get(index)
            .ok_or(Mp4Error::Malformed("audio sample index out of range"))?;
        let raw = read_sample_bytes(reader, sample.offset, sample.size)?;
        out.clear();
        out.extend_from_slice(&raw);
        Ok(())
    }
}

/// Distinguishes MPEG-1/2 Layer II (`MP2`) from Layer III (`MP3`) when an MP4
/// `mp4a` `esds` carries `objectTypeIndication` `0x69` or `0x6b`, which covers
/// all three MPEG audio layers.
fn refine_mpeg_audio_layers<R: Read + Seek>(reader: &mut R, tracks: &mut [AudioTrack]) {
    for track in tracks {
        if track.codec != AudioCodec::Mp3 {
            continue;
        }
        let Some(sample) = track.samples.first().filter(|sample| sample.size >= 2) else {
            continue;
        };
        let mut header = [0u8; 2];
        if reader.seek(SeekFrom::Start(sample.offset)).is_ok()
            && reader.read_exact(&mut header).is_ok()
            && is_mpeg_layer2_header(header)
        {
            track.codec = AudioCodec::Mp2;
        }
    }
}

fn is_mpeg_layer2_header(header: [u8; 2]) -> bool {
    header[0] == 0xff && (header[1] & 0xe0) == 0xe0 && ((header[1] >> 1) & 0x03) == 0b10
}

/// The tracks of an MP4 stream, from its `moov` and every `moof` fragment.
fn parse_tracks<R: Read + Seek>(reader: &mut R) -> Result<Vec<parse::ParsedTrack>, Mp4Error> {
    let limit = boxes::file_len(reader)?;
    let mut tracks = Vec::new();
    let mut defaults = std::collections::HashMap::new();
    let mut pending_moofs: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut pending_moof_bytes = 0usize;
    let mut seen_moov = false;

    while let Some(header) = boxes::read_box_header(reader, limit)? {
        match &header.kind {
            b"moov" => {
                let bytes = boxes::read_box_bytes(reader, header)?;
                let (parsed_tracks, parsed_defaults) = parse::parse_moov(&bytes, limit)?;
                tracks = parsed_tracks;
                defaults = parsed_defaults;
                seen_moov = true;
                pending_moof_bytes = 0;
                for (moof_offset, moof_bytes) in pending_moofs.drain(..) {
                    parse::parse_moof(&moof_bytes, moof_offset, limit, &mut tracks, &defaults)?;
                }
            }
            b"moof" => {
                let bytes = boxes::read_box_bytes(reader, header)?;
                if seen_moov {
                    parse::parse_moof(&bytes, header.start, limit, &mut tracks, &defaults)?;
                } else {
                    pending_moof_bytes = pending_moof_bytes.saturating_add(bytes.len());
                    if pending_moof_bytes > MAX_PENDING_MOOF_BYTES {
                        return Err(Mp4Error::Limit(
                            "moof fragments before moov exceed 32 MiB limit",
                        ));
                    }
                    pending_moofs.push((header.start, bytes));
                }
            }
            _ => {}
        }
        reader.seek(SeekFrom::Start(header.end))?;
    }
    Ok(tracks)
}

/// One fragmented MP4 media segment read with the initialization segment
/// that sets up its tracks, as HLS and similar segmented streams carry them.
/// Sample times are the ones the fragments state, not moved to start at
/// zero, and offsets point into the joined bytes.
#[derive(Debug, Clone)]
pub struct Fragment {
    pub video: Option<VideoTrack>,
    pub audio: Vec<AudioTrack>,
    bytes: Vec<u8>,
}

impl Fragment {
    /// Parses `segment` (`moof` and `mdat` boxes) against `init` (`moov`).
    ///
    /// # Errors
    /// When either is malformed or exceeds a parser bound.
    pub fn parse(init: &[u8], segment: &[u8]) -> Result<Self, Mp4Error> {
        let bytes = [init, segment].concat();
        let mut cursor = io::Cursor::new(&bytes);
        let tracks = parse_tracks(&mut cursor)?;
        let (video, mut audio) = parse::fragment_tracks(tracks);
        refine_mpeg_audio_layers(&mut cursor, &mut audio);
        Ok(Self {
            video,
            audio,
            bytes,
        })
    }

    /// Video sample `index` as Annex B, led by the parameter sets when
    /// `include_parameter_sets` is true.
    ///
    /// # Errors
    /// When there is no video track or no such sample.
    pub fn video_annex_b(
        &self,
        index: usize,
        include_parameter_sets: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), Mp4Error> {
        let video = self.video.as_ref().ok_or(Mp4Error::NoVideoTrack)?;
        let sample = video
            .samples
            .get(index)
            .ok_or(Mp4Error::Malformed("video sample index out of range"))?;
        let raw = self.sample_bytes(sample.offset, sample.size)?;
        out.clear();
        if video.codec.as_nal_codec().is_some() && video.nal_length_size > 0 {
            if include_parameter_sets {
                if video.parameter_sets_annex_b.is_empty() {
                    out.extend_from_slice(&video.parameter_sets.annex_b());
                } else {
                    out.extend_from_slice(&video.parameter_sets_annex_b);
                }
            }
            length_prefixed_to_annex_b(raw, video.nal_length_size, out)
        } else {
            out.extend_from_slice(raw);
            Ok(())
        }
    }

    /// The bytes of packet `index` of audio track `track`.
    ///
    /// # Errors
    /// When there is no such track or packet.
    pub fn audio_packet(&self, track: usize, index: usize) -> Result<&[u8], Mp4Error> {
        let sample = self
            .audio
            .get(track)
            .and_then(|audio| audio.samples.get(index))
            .ok_or(Mp4Error::Malformed("audio sample index out of range"))?;
        self.sample_bytes(sample.offset, sample.size)
    }

    fn sample_bytes(&self, offset: u64, size: u32) -> Result<&[u8], Mp4Error> {
        usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..start.checked_add(size as usize)?))
            .ok_or(Mp4Error::Malformed("sample outside the segment"))
    }
}

fn read_sample_bytes<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    size: u32,
) -> Result<Vec<u8>, Mp4Error> {
    let len = size as usize;
    if len > MAX_SAMPLE_BYTES {
        return Err(Mp4Error::Limit("sample exceeds 64 MiB limit"));
    }
    reader.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0u8; len];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A language or title label from container metadata, without padding and
/// with the "undetermined" language code read as no label.
pub(crate) fn label(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!trimmed.is_empty() && trimmed != "und").then(|| trimmed.to_owned())
}

/// The body of the `STREAMINFO` block in a run of FLAC metadata blocks,
/// optionally led by the `fLaC` stream marker.
pub(crate) fn flac_stream_info(metadata: &[u8]) -> Option<Vec<u8>> {
    const STREAM_INFO_BYTES: usize = 34;
    let mut rest = metadata.strip_prefix(b"fLaC").unwrap_or(metadata);
    while let [header, l0, l1, l2, body @ ..] = rest {
        let len = usize::from(*l0) << 16 | usize::from(*l1) << 8 | usize::from(*l2);
        let block = body.get(..len)?;
        let block_type = header & 0x7f;
        if block_type == 0 {
            return (len == STREAM_INFO_BYTES).then(|| block.to_vec());
        }
        if header & 0x80 != 0 {
            return None;
        }
        rest = &body[len..];
    }
    None
}

/// Converts ISO BMFF length-prefixed NAL units (`1..=4` byte lengths) into
/// Annex B start-code delimited units.
///
/// # Errors
/// When `length_size` is outside `1..=4`.
pub fn length_prefixed_to_annex_b(
    sample: &[u8],
    length_size: u8,
    out: &mut Vec<u8>,
) -> Result<(), Mp4Error> {
    let width = usize::from(length_size);
    if !(1..=4).contains(&width) {
        return Err(Mp4Error::Malformed("invalid NAL length size"));
    }
    let mut rest = sample;
    while rest.len() >= width {
        let (len_bytes, tail) = rest.split_at(width);
        let nal_len = len_bytes
            .iter()
            .fold(0usize, |acc, &b| (acc << 8) | usize::from(b));
        if nal_len == 0 {
            rest = tail;
            continue;
        }
        if nal_len > tail.len() {
            return Err(Mp4Error::Malformed("NAL unit extends past sample"));
        }
        let (unit, after) = tail.split_at(nal_len);
        out.extend_from_slice(&ANNEX_B_START_CODE);
        out.extend_from_slice(unit);
        rest = after;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
