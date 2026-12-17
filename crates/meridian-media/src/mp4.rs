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
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;

    fn box_of(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let size = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&kind);
        out.extend_from_slice(body);
        out
    }

    fn full_box(kind: [u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
        let mut inner = Vec::with_capacity(4 + body.len());
        inner.push(version);
        inner.push(((flags >> 16) & 0xff) as u8);
        inner.push(((flags >> 8) & 0xff) as u8);
        inner.push((flags & 0xff) as u8);
        inner.extend_from_slice(body);
        box_of(kind, &inner)
    }

    fn tkhd_with_matrix(track_id: u32, matrix: [i32; 9], width: u32, height: u32) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&track_id.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&[0u8; 16]);
        for entry in matrix {
            body.extend_from_slice(&entry.to_be_bytes());
        }
        body.extend_from_slice(&(width << 16).to_be_bytes());
        body.extend_from_slice(&(height << 16).to_be_bytes());
        full_box(*b"tkhd", 0, 3, &body)
    }

    fn build_standard_mp4(matrix: [i32; 9]) -> Vec<u8> {
        let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isommp41");
        let sps = [0x67, 0x42, 0xc0, 0x1e, 0xd9];
        let pps = [0x68, 0xce, 0x38, 0x80];
        let mut avc_cfg = vec![1, 0x42, 0xc0, 0x1e, 0xff, 0xe1];
        avc_cfg.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avc_cfg.extend_from_slice(&sps);
        avc_cfg.push(1);
        avc_cfg.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avc_cfg.extend_from_slice(&pps);
        let avc_cfg_box = box_of(*b"avcC", &avc_cfg);

        let mut visual_entry = vec![0u8; 24];
        visual_entry.extend_from_slice(&1280u16.to_be_bytes());
        visual_entry.extend_from_slice(&720u16.to_be_bytes());
        visual_entry.extend_from_slice(&[0u8; 50]);
        visual_entry.extend_from_slice(&avc_cfg_box);
        let visual_box = box_of(*b"avc1", &visual_entry);

        let mut stsd_body = Vec::new();
        stsd_body.extend_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&visual_box);
        let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

        // Two video samples: 1 keyframe + 1 P-frame, 3000 ticks each at 90 kHz.
        let sample0 = [0, 0, 0, 3, 0x65, 0xaa, 0xbb];
        let sample1 = [0, 0, 0, 2, 0x41, 0xcc];
        let mut mdat_body = Vec::new();
        mdat_body.extend_from_slice(&sample0);
        mdat_body.extend_from_slice(&sample1);
        let mdat = box_of(*b"mdat", &mdat_body);
        let sample_offset = (ftyp.len() + 8) as u32;

        let mut time_table = Vec::new();
        time_table.extend_from_slice(&1u32.to_be_bytes());
        time_table.extend_from_slice(&2u32.to_be_bytes());
        time_table.extend_from_slice(&3000u32.to_be_bytes());
        let time_box = full_box(*b"stts", 0, 0, &time_table);

        let mut sync_table = Vec::new();
        sync_table.extend_from_slice(&1u32.to_be_bytes());
        sync_table.extend_from_slice(&1u32.to_be_bytes());
        let sync_box = full_box(*b"stss", 0, 0, &sync_table);

        let mut chunk_map = Vec::new();
        chunk_map.extend_from_slice(&1u32.to_be_bytes());
        chunk_map.extend_from_slice(&1u32.to_be_bytes());
        chunk_map.extend_from_slice(&2u32.to_be_bytes());
        chunk_map.extend_from_slice(&1u32.to_be_bytes());
        let chunk_map_box = full_box(*b"stsc", 0, 0, &chunk_map);

        let mut size_table = Vec::new();
        size_table.extend_from_slice(&0u32.to_be_bytes());
        size_table.extend_from_slice(&2u32.to_be_bytes());
        size_table.extend_from_slice(&(sample0.len() as u32).to_be_bytes());
        size_table.extend_from_slice(&(sample1.len() as u32).to_be_bytes());
        let size_box = full_box(*b"stsz", 0, 0, &size_table);

        let mut offset_table = Vec::new();
        offset_table.extend_from_slice(&1u32.to_be_bytes());
        offset_table.extend_from_slice(&sample_offset.to_be_bytes());
        let offset_box = full_box(*b"stco", 0, 0, &offset_table);

        let stbl = box_of(
            *b"stbl",
            &[
                sample_desc,
                time_box,
                sync_box,
                chunk_map_box,
                size_box,
                offset_box,
            ]
            .concat(),
        );
        let minf = box_of(*b"minf", &stbl);
        let mut mdhd = Vec::new();
        mdhd.extend_from_slice(&[0u8; 8]);
        mdhd.extend_from_slice(&90_000u32.to_be_bytes());
        mdhd.extend_from_slice(&6000u32.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 4]);
        let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
        let tkhd = tkhd_with_matrix(1, matrix, 1280, 720);
        let trak = box_of(*b"trak", &[tkhd, mdia].concat());

        // Add AAC audio track with esds ASC [0x11, 0x90] (48 kHz stereo AAC-LC).
        let audio_trak = build_aac_track(sample_offset, 0);
        let moov = box_of(*b"moov", &[trak, audio_trak].concat());
        [ftyp, mdat, moov].concat()
    }

    fn build_aac_track(offset: u32, sample_size: u32) -> Vec<u8> {
        build_labeled_aac_track(offset, sample_size, &AacLabels::default())
    }

    #[derive(Default)]
    struct AacLabels<'a> {
        track_id: u32,
        packed_language: u16,
        extended_language: Option<&'a str>,
        name: Option<&'a str>,
    }

    fn build_labeled_aac_track(offset: u32, sample_size: u32, labels: &AacLabels<'_>) -> Vec<u8> {
        let asc = [0x11u8, 0x90];
        let dsi = [0x05, asc.len() as u8, asc[0], asc[1]];
        let mut dec_cfg = vec![0x04, (13 + dsi.len()) as u8, 0x40, 0x15];
        dec_cfg.extend_from_slice(&[0u8; 11]);
        dec_cfg.extend_from_slice(&dsi);
        let mut es_desc = vec![0x03, (3 + dec_cfg.len()) as u8, 0, 2, 0];
        es_desc.extend_from_slice(&dec_cfg);
        let esds = full_box(*b"esds", 0, 0, &es_desc);

        let mut mp4a = vec![0u8; 16];
        mp4a.extend_from_slice(&2u16.to_be_bytes());
        mp4a.extend_from_slice(&16u16.to_be_bytes());
        mp4a.extend_from_slice(&0u32.to_be_bytes());
        mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
        mp4a.extend_from_slice(&esds);
        let mp4a_box = box_of(*b"mp4a", &mp4a);

        let mut stsd_body = Vec::new();
        stsd_body.extend_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&mp4a_box);
        let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

        let time_box = full_box(*b"stts", 0, 0, &0u32.to_be_bytes());
        let chunk_map = full_box(*b"stsc", 0, 0, &0u32.to_be_bytes());
        let mut size_table = Vec::new();
        size_table.extend_from_slice(&sample_size.to_be_bytes());
        size_table.extend_from_slice(&0u32.to_be_bytes());
        let size_box = full_box(*b"stsz", 0, 0, &size_table);
        let offset_box = full_box(
            *b"stco",
            0,
            0,
            &[0u32.to_be_bytes(), offset.to_be_bytes()].concat()[..4],
        );
        let stbl = box_of(
            *b"stbl",
            &[sample_desc, time_box, chunk_map, size_box, offset_box].concat(),
        );
        let minf = box_of(*b"minf", &stbl);
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&48_000u32.to_be_bytes());
        mdhd.extend_from_slice(&0u32.to_be_bytes());
        mdhd.extend_from_slice(&labels.packed_language.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 2]);
        let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
        let elng = labels.extended_language.map_or_else(Vec::new, |tag| {
            full_box(*b"elng", 0, 0, &[tag.as_bytes(), b"\0"].concat())
        });
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let mdia = box_of(*b"mdia", &[mdhd, elng, hdlr, minf].concat());
        let tkhd = tkhd_with_matrix(
            labels.track_id.max(2),
            [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000],
            0,
            0,
        );
        let udta = labels.name.map_or_else(Vec::new, |name| {
            box_of(*b"udta", &box_of(*b"name", name.as_bytes()))
        });
        box_of(*b"trak", &[tkhd, mdia, udta].concat())
    }

    #[test]
    fn parses_standard_mp4_orientation_samples_and_aac_config() {
        // 90-degree clockwise tkhd rotation matrix.
        let rotate90 = [0, 0x0001_0000, 0, -0x0001_0000, 0, 0, 0, 0, 0x4000_0000];
        let bytes = build_standard_mp4(rotate90);
        let mut cursor = Cursor::new(bytes);
        let index = Mp4Index::parse(&mut cursor).expect("parses standard MP4");

        assert_eq!(index.video.codec, VideoCodec::H264);
        assert_eq!((index.video.width, index.video.height), (1280, 720));
        assert_eq!(index.video.orientation, Orientation::Rotate90);
        assert_eq!(index.video.orientation.transform_wire(), 1);
        assert_eq!(index.video.samples.len(), 2);
        assert!(index.video.samples[0].keyframe);
        assert!(!index.video.samples[1].keyframe);
        assert_eq!(
            index.video.keyframe_index_at(Duration::from_millis(50)),
            Some(0)
        );

        let mut annex_b = Vec::new();
        index
            .read_video_annex_b(&mut cursor, 0, true, &mut annex_b)
            .expect("reads keyframe with parameter sets");
        let units: Vec<&[u8]> = crate::nal::units(&annex_b).collect();
        assert_eq!(units.len(), 3);
        assert_eq!(units[0][0], 0x67);
        assert_eq!(units[1][0], 0x68);
        assert_eq!(units[2], &[0x65, 0xaa, 0xbb]);

        let [audio] = index.audio.as_slice() else {
            panic!("one AAC audio track expected");
        };
        assert_eq!(audio.sample_rate, 48_000);
        assert_eq!(audio.channels, 2);
        assert_eq!(
            audio.codec,
            AudioCodec::Aac {
                config: vec![0x11, 0x90]
            }
        );
    }

    #[test]
    fn every_audio_track_is_listed_with_its_language_and_name() {
        let standard =
            build_standard_mp4([0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]);
        let moov_at = standard
            .windows(4)
            .position(|kind| kind == b"moov")
            .expect("moov")
            - 4;
        let (head, moov) = standard.split_at(moov_at);
        // "fra" packed as three 5-bit letters offset from 0x60.
        let french = (6u16 << 10) | (18 << 5) | 1;
        let extra = [
            build_labeled_aac_track(
                0,
                0,
                &AacLabels {
                    track_id: 3,
                    packed_language: french,
                    ..AacLabels::default()
                },
            ),
            build_labeled_aac_track(
                0,
                0,
                &AacLabels {
                    track_id: 4,
                    packed_language: french,
                    extended_language: Some("en-US"),
                    name: Some("Director"),
                },
            ),
        ]
        .concat();
        let moov = box_of(*b"moov", &[&moov[8..], &extra].concat());
        let index = Mp4Index::parse(&mut Cursor::new([head, &moov].concat())).expect("parses");

        let labels: Vec<_> = index
            .audio
            .iter()
            .map(|track| (track.language.as_deref(), track.title.as_deref()))
            .collect();
        assert_eq!(
            labels,
            [
                (None, None),
                (Some("fra"), None),
                (Some("en-US"), Some("Director")),
            ]
        );
        assert!(matches!(
            index.read_audio_packet(&mut Cursor::new(Vec::new()), 3, 0, &mut Vec::new()),
            Err(Mp4Error::Malformed(_))
        ));
    }

    #[test]
    fn flac_stream_info_is_found_among_metadata_blocks() {
        let stream_info = [3u8; 34];
        let padding_then_info = [&[0x01, 0, 0, 2, 0, 0, 0x80, 0, 0, 34][..], &stream_info].concat();
        assert_eq!(
            flac_stream_info(&padding_then_info),
            Some(stream_info.to_vec())
        );
        assert_eq!(
            flac_stream_info(&[&b"fLaC"[..], &padding_then_info].concat()),
            Some(stream_info.to_vec())
        );
        assert_eq!(flac_stream_info(&[0x81, 0, 0, 0]), None);
        assert_eq!(flac_stream_info(&[0x80, 0, 0, 2, 0, 0]), None);
        assert_eq!(flac_stream_info(&[0x80, 0, 0, 34, 0]), None);
    }

    fn build_fragmented_moov() -> Vec<u8> {
        let mut dops = vec![0u8, 2];
        dops.extend_from_slice(&312u16.to_be_bytes());
        dops.extend_from_slice(&48_000u32.to_be_bytes());
        dops.extend_from_slice(&0i16.to_be_bytes());
        dops.push(0);
        let dops_box = box_of(*b"dOps", &dops);
        let mut opus_entry = vec![0u8; 16];
        opus_entry.extend_from_slice(&2u16.to_be_bytes());
        opus_entry.extend_from_slice(&16u16.to_be_bytes());
        opus_entry.extend_from_slice(&0u32.to_be_bytes());
        opus_entry.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
        opus_entry.extend_from_slice(&dops_box);
        let opus_box = box_of(*b"Opus", &opus_entry);
        let stsd = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &opus_box].concat(),
        );
        let minf = box_of(*b"minf", &box_of(*b"stbl", &stsd));
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&48_000u32.to_be_bytes());
        mdhd.extend_from_slice(&0u32.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 4]);
        let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let audio_trak = box_of(
            *b"trak",
            &[
                tkhd_with_matrix(2, identity, 0, 0),
                box_of(*b"mdia", &[mdhd, hdlr, minf].concat()),
            ]
            .concat(),
        );

        let mut hevc_cfg = vec![0u8; 21];
        hevc_cfg.push(0x03);
        hevc_cfg.push(1);
        hevc_cfg.push(0x80 | 0x21);
        hevc_cfg.extend_from_slice(&1u16.to_be_bytes());
        hevc_cfg.extend_from_slice(&2u16.to_be_bytes());
        hevc_cfg.extend_from_slice(&[0x42, 0x01]);
        let hevc_cfg_box = box_of(*b"hvcC", &hevc_cfg);
        let mut visual_entry = vec![0u8; 24];
        visual_entry.extend_from_slice(&640u16.to_be_bytes());
        visual_entry.extend_from_slice(&480u16.to_be_bytes());
        visual_entry.extend_from_slice(&[0u8; 50]);
        visual_entry.extend_from_slice(&hevc_cfg_box);
        let visual_box = box_of(*b"hvc1", &visual_entry);
        let v_stsd = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &visual_box].concat(),
        );
        let v_minf = box_of(*b"minf", &box_of(*b"stbl", &v_stsd));
        let mut v_mdhd = vec![0u8; 8];
        v_mdhd.extend_from_slice(&90_000u32.to_be_bytes());
        v_mdhd.extend_from_slice(&0u32.to_be_bytes());
        v_mdhd.extend_from_slice(&[0u8; 4]);
        let v_mdhd = full_box(*b"mdhd", 0, 0, &v_mdhd);
        let mut v_hdlr = vec![0u8; 4];
        v_hdlr.extend_from_slice(b"vide");
        v_hdlr.extend_from_slice(&[0u8; 12]);
        let v_hdlr = full_box(*b"hdlr", 0, 0, &v_hdlr);
        let video_trak = box_of(
            *b"trak",
            &[
                tkhd_with_matrix(1, identity, 640, 480),
                box_of(*b"mdia", &[v_mdhd, v_hdlr, v_minf].concat()),
            ]
            .concat(),
        );
        box_of(*b"moov", &[video_trak, audio_trak].concat())
    }

    pub(crate) fn build_fragmented_mp4(v_sample: &[u8], a_sample: &[u8]) -> Vec<u8> {
        let ftyp = box_of(*b"ftyp", b"iso5\0\0\x02\0iso5");
        let moov = build_fragmented_moov();
        let mdat = box_of(*b"mdat", &[v_sample, a_sample].concat());

        let build_moof = |v_data_off: i32, a_data_off: i32| {
            let v_tfhd = full_box(*b"tfhd", 0, 0x02_0000, &1u32.to_be_bytes());
            let v_tfdt = full_box(*b"tfdt", 1, 0, &0u64.to_be_bytes());
            let mut v_trun = Vec::new();
            v_trun.extend_from_slice(&1u32.to_be_bytes());
            v_trun.extend_from_slice(&v_data_off.to_be_bytes());
            v_trun.extend_from_slice(&3000u32.to_be_bytes());
            v_trun.extend_from_slice(&(v_sample.len() as u32).to_be_bytes());
            v_trun.extend_from_slice(&0x0200_0000u32.to_be_bytes());
            let v_trun = full_box(*b"trun", 0, 0x000701, &v_trun);
            let v_traf = box_of(*b"traf", &[v_tfhd, v_tfdt, v_trun].concat());

            let a_tfhd = full_box(*b"tfhd", 0, 0x02_0000, &2u32.to_be_bytes());
            let a_tfdt = full_box(*b"tfdt", 1, 0, &0u64.to_be_bytes());
            let mut a_trun = Vec::new();
            a_trun.extend_from_slice(&1u32.to_be_bytes());
            a_trun.extend_from_slice(&a_data_off.to_be_bytes());
            a_trun.extend_from_slice(&960u32.to_be_bytes());
            a_trun.extend_from_slice(&(a_sample.len() as u32).to_be_bytes());
            let a_trun = full_box(*b"trun", 0, 0x000301, &a_trun);
            let a_traf = box_of(*b"traf", &[a_tfhd, a_tfdt, a_trun].concat());
            box_of(*b"moof", &[v_traf, a_traf].concat())
        };
        let moof_len = i32::try_from(build_moof(0, 0).len()).unwrap();
        let v_len = i32::try_from(v_sample.len()).unwrap();
        let fragment = build_moof(moof_len + 8, moof_len + 8 + v_len);
        [ftyp, moov, fragment, mdat].concat()
    }

    #[test]
    fn parses_fragmented_mp4_trun_samples_and_opus_dops() {
        let v_sample = [0, 0, 0, 3, 0x26, 0x01, 0xaf];
        let a_sample = [0xf8, 0xff, 0xfe];
        let file_bytes = build_fragmented_mp4(&v_sample, &a_sample);
        let mut cursor = Cursor::new(file_bytes);
        let index = Mp4Index::parse(&mut cursor).expect("parses fragmented MP4");

        assert_eq!(index.video.codec, VideoCodec::H265);
        assert_eq!(index.video.samples.len(), 1);
        assert!(index.video.samples[0].keyframe);
        let mut packet = Vec::new();
        index
            .read_video_annex_b(&mut cursor, 0, false, &mut packet)
            .expect("reads fragmented video sample");
        assert_eq!(packet, [0, 0, 0, 1, 0x26, 0x01, 0xaf]);

        let audio = index.audio.first().expect("Opus audio track present");
        assert_eq!(audio.codec, AudioCodec::Opus);
        assert_eq!(audio.pre_skip, 312);
        assert_eq!(audio.samples.len(), 1);
        let mut audio_pkt = Vec::new();
        index
            .read_audio_packet(&mut cursor, 0, 0, &mut audio_pkt)
            .expect("reads fragmented audio packet");
        assert_eq!(audio_pkt, a_sample);
    }

    /// `bytes` split before its first `moof`: the initialization segment and
    /// the media segment.
    pub(crate) fn split_at_moof(bytes: &[u8]) -> (&[u8], &[u8]) {
        let moof = bytes
            .windows(4)
            .position(|kind| kind == b"moof")
            .expect("a moof box")
            - 4;
        bytes.split_at(moof)
    }

    #[test]
    fn a_media_segment_parses_against_its_init_segment_with_stated_times() {
        let v_sample = [0, 0, 0, 3, 0x26, 0x01, 0xaf];
        let a_sample = [0xf8, 0xff, 0xfe];
        let file = build_fragmented_mp4(&v_sample, &a_sample);
        let (init, segment) = split_at_moof(&file);
        let fragment = Fragment::parse(init, segment).expect("parses");
        let video = fragment.video.as_ref().expect("video track");
        assert_eq!(video.codec, VideoCodec::H265);
        assert_eq!(video.samples.len(), 1);
        let mut annex_b = Vec::new();
        fragment
            .video_annex_b(0, false, &mut annex_b)
            .expect("video sample");
        assert_eq!(annex_b, [0, 0, 0, 1, 0x26, 0x01, 0xaf]);
        assert_eq!(fragment.audio_packet(0, 0).expect("audio packet"), a_sample);
        assert!(matches!(
            fragment.audio_packet(0, 1),
            Err(Mp4Error::Malformed(_))
        ));

        let audio_only = Fragment::parse(&[], &[]).expect("nothing to parse");
        assert!(audio_only.video.is_none());
        assert!(matches!(
            audio_only.video_annex_b(0, false, &mut annex_b),
            Err(Mp4Error::NoVideoTrack)
        ));
    }

    #[test]
    fn rejects_empty_or_truncated_mp4() {
        let mut empty = Cursor::new(Vec::<u8>::new());
        assert!(matches!(
            Mp4Index::parse(&mut empty),
            Err(Mp4Error::NoVideoTrack)
        ));

        let mut truncated = Cursor::new(vec![0, 0, 0, 32, b'f', b't', b'y', b'p', 0, 0]);
        assert!(matches!(
            Mp4Index::parse(&mut truncated),
            Err(Mp4Error::Malformed(_))
        ));
    }

    #[test]
    fn rejects_inflated_sample_table_counts_and_deep_esds_recursion() {
        // Inflated stco count in a tiny box must fail before reserving 2M entries.
        let mut bad_stco = Vec::new();
        bad_stco.extend_from_slice(&1_500_000u32.to_be_bytes());
        let stco = full_box(*b"stco", 0, 0, &bad_stco);
        let stbl = box_of(*b"stbl", &stco);
        let minf = box_of(*b"minf", &stbl);
        let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let trak = box_of(
            *b"trak",
            &[tkhd_with_matrix(1, identity, 640, 480), mdia].concat(),
        );
        let moov = box_of(*b"moov", &trak);
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(moov)),
            Err(Mp4Error::Malformed(_))
        ));

        // Deeply nested esds descriptors must hit the recursion limit instead of overflowing stack.
        let mut nested = vec![0x05u8, 2, 0x11, 0x90];
        for _ in 0..32 {
            let mut outer = vec![0x04u8, 0x80 | ((nested.len() + 13) >> 7) as u8];
            let payload_len = nested.len() + 13;
            outer.clear();
            outer.push(0x04);
            // Multi-byte descriptor length.
            outer.push(0x80 | ((payload_len >> 14) & 0x7f) as u8);
            outer.push(0x80 | ((payload_len >> 7) & 0x7f) as u8);
            outer.push((payload_len & 0x7f) as u8);
            outer.extend_from_slice(&[0u8; 13]);
            outer.extend_from_slice(&nested);
            nested = outer;
        }
        let esds = full_box(*b"esds", 0, 0, &nested);
        let mut mp4a = vec![0u8; 16];
        mp4a.extend_from_slice(&2u16.to_be_bytes());
        mp4a.extend_from_slice(&16u16.to_be_bytes());
        mp4a.extend_from_slice(&0u32.to_be_bytes());
        mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
        mp4a.extend_from_slice(&esds);
        let stsd = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &box_of(*b"mp4a", &mp4a)].concat(),
        );
        let stbl = box_of(*b"stbl", &stsd);
        let minf = box_of(*b"minf", &stbl);
        let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
        let trak = box_of(
            *b"trak",
            &[tkhd_with_matrix(2, identity, 0, 0), mdia].concat(),
        );
        let moov = box_of(*b"moov", &trak);
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(moov)),
            Err(Mp4Error::Limit(_))
        ));
    }

    #[test]
    fn keyframe_lookup_handles_out_of_order_pts_and_length_prefix_rejects_truncation() {
        let track = VideoTrack {
            codec: VideoCodec::H264,
            width: 640,
            height: 480,
            orientation: Orientation::Normal,
            nal_length_size: 4,
            parameter_sets: ParameterSets::default(),
            parameter_sets_annex_b: Vec::new(),
            timescale: 1000,
            duration: Duration::from_millis(200),
            samples: vec![
                VideoSample {
                    offset: 0,
                    size: 4,
                    dts: Duration::from_millis(0),
                    pts: Duration::from_millis(0),
                    duration: Duration::from_millis(33),
                    keyframe: true,
                },
                VideoSample {
                    offset: 4,
                    size: 4,
                    dts: Duration::from_millis(33),
                    pts: Duration::from_millis(120),
                    duration: Duration::from_millis(33),
                    keyframe: false,
                },
                VideoSample {
                    offset: 8,
                    size: 4,
                    dts: Duration::from_millis(66),
                    pts: Duration::from_millis(90),
                    duration: Duration::from_millis(33),
                    keyframe: true,
                },
            ],
        };
        assert_eq!(track.keyframe_index_at(Duration::from_millis(100)), Some(2));

        let mut out = Vec::new();
        assert!(matches!(
            length_prefixed_to_annex_b(&[0, 0, 0, 10, 0x65, 0x01], 4, &mut out),
            Err(Mp4Error::Malformed(_))
        ));
        out.clear();
        length_prefixed_to_annex_b(&[0, 0, 0, 0, 0, 0, 0, 2, 0x65, 0x01], 4, &mut out)
            .expect("zero-length padding skipped");
        assert_eq!(out, [0, 0, 0, 1, 0x65, 0x01]);
    }

    fn build_uniform_stsz_video_track(
        track_id: u32,
        uniform_size: u32,
        sample_count: u32,
    ) -> Vec<u8> {
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let mut avc_cfg = vec![1, 0x64, 0, 0x1f, 0xff, 0xe1];
        avc_cfg.extend_from_slice(&2u16.to_be_bytes());
        avc_cfg.extend_from_slice(&[0x67, 0x64]);
        avc_cfg.push(1);
        avc_cfg.extend_from_slice(&2u16.to_be_bytes());
        avc_cfg.extend_from_slice(&[0x68, 0xeb]);
        let mut visual = vec![0u8; 24];
        visual.extend_from_slice(&640u16.to_be_bytes());
        visual.extend_from_slice(&480u16.to_be_bytes());
        visual.extend_from_slice(&[0u8; 50]);
        visual.extend_from_slice(&box_of(*b"avcC", &avc_cfg));
        let sample_desc = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &box_of(*b"avc1", &visual)].concat(),
        );
        let chunk_map = full_box(
            *b"stsc",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                sample_count.to_be_bytes(),
                1u32.to_be_bytes(),
            ]
            .concat(),
        );
        let size_box = full_box(
            *b"stsz",
            0,
            0,
            &[uniform_size.to_be_bytes(), sample_count.to_be_bytes()].concat(),
        );
        let offset_box = full_box(
            *b"stco",
            0,
            0,
            &[1u32.to_be_bytes(), 0u32.to_be_bytes()].concat(),
        );
        let stbl = box_of(
            *b"stbl",
            &[sample_desc, chunk_map, size_box, offset_box].concat(),
        );
        let minf = box_of(*b"minf", &stbl);
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&90_000u32.to_be_bytes());
        mdhd.extend_from_slice(&0u32.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 4]);
        let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
        box_of(
            *b"trak",
            &[tkhd_with_matrix(track_id, identity, 640, 480), mdia].concat(),
        )
    }

    #[test]
    fn rejects_excessive_track_count_in_moov() {
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let mut moov_children = build_uniform_stsz_video_track(1, 4, 0);
        for id in 2..=65u32 {
            let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
            let mut hdlr = vec![0u8; 4];
            hdlr.extend_from_slice(b"meta");
            hdlr.extend_from_slice(&[0u8; 12]);
            let mdia = box_of(*b"mdia", &[mdhd, full_box(*b"hdlr", 0, 0, &hdlr)].concat());
            let trak = box_of(
                *b"trak",
                &[tkhd_with_matrix(id, identity, 0, 0), mdia].concat(),
            );
            moov_children.extend_from_slice(&trak);
        }
        let moov = box_of(*b"moov", &moov_children);
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(moov)),
            Err(Mp4Error::Limit(_))
        ));
    }

    #[test]
    fn rejects_uniform_stsz_exceeding_file_length() {
        let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isom");
        let moov = box_of(*b"moov", &build_uniform_stsz_video_track(1, 1024, 10_000));
        let bytes = [ftyp, moov].concat();
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(bytes)),
            Err(Mp4Error::Malformed(_))
        ));
    }

    #[test]
    fn rejects_flagless_trun_amplifying_samples_beyond_file() {
        let ftyp = box_of(*b"ftyp", b"iso5\0\0\x02\0iso5");
        let moov = build_fragmented_moov();

        let tfhd_zero = full_box(*b"tfhd", 0, 0, &1u32.to_be_bytes());
        let trun_zero = full_box(*b"trun", 0, 0, &10_000u32.to_be_bytes());
        let moof_zero = box_of(
            *b"moof",
            &box_of(*b"traf", &[tfhd_zero, trun_zero].concat()),
        );
        let zero_bytes = [ftyp.clone(), moov.clone(), moof_zero].concat();
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(zero_bytes)),
            Err(Mp4Error::Malformed(_))
        ));

        let tfhd_sized = full_box(
            *b"tfhd",
            0,
            0x0010,
            &[1u32.to_be_bytes(), 64u32.to_be_bytes()].concat(),
        );
        let trun_sized = full_box(*b"trun", 0, 0, &10_000u32.to_be_bytes());
        let moof_sized = box_of(
            *b"moof",
            &box_of(*b"traf", &[tfhd_sized, trun_sized].concat()),
        );
        let sized_bytes = [ftyp, moov, moof_sized].concat();
        assert!(matches!(
            Mp4Index::parse(&mut Cursor::new(sized_bytes)),
            Err(Mp4Error::Malformed(_))
        ));
    }

    #[test]
    fn skips_sample_materialization_for_non_media_tracks() {
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let video_trak = build_uniform_stsz_video_track(1, 4, 0);
        let size_box = full_box(
            *b"stsz",
            0,
            0,
            &[1024u32.to_be_bytes(), 1_000_000u32.to_be_bytes()].concat(),
        );
        let chunk_map = full_box(
            *b"stsc",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                1_000_000u32.to_be_bytes(),
                1u32.to_be_bytes(),
            ]
            .concat(),
        );
        let offset_box = full_box(
            *b"stco",
            0,
            0,
            &[1u32.to_be_bytes(), 0u32.to_be_bytes()].concat(),
        );
        let stbl = box_of(*b"stbl", &[chunk_map, size_box, offset_box].concat());
        let minf = box_of(*b"minf", &stbl);
        let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"meta");
        hdlr.extend_from_slice(&[0u8; 12]);
        let mdia = box_of(
            *b"mdia",
            &[mdhd, full_box(*b"hdlr", 0, 0, &hdlr), minf].concat(),
        );
        let other_trak = box_of(
            *b"trak",
            &[tkhd_with_matrix(2, identity, 0, 0), mdia].concat(),
        );
        let moov = box_of(*b"moov", &[video_trak, other_trak].concat());
        let index = Mp4Index::parse(&mut Cursor::new(moov)).expect("non-media track skipped");
        assert_eq!(index.video.samples.len(), 0);
        assert!(index.audio.is_empty());
    }

    fn build_non_nal_video_mp4(fourcc: [u8; 4], sample_payload: &[u8]) -> Vec<u8> {
        let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isommp41");
        let mut visual_entry = vec![0u8; 24];
        visual_entry.extend_from_slice(&1920u16.to_be_bytes());
        visual_entry.extend_from_slice(&1080u16.to_be_bytes());
        visual_entry.extend_from_slice(&[0u8; 50]);
        let visual_box = box_of(fourcc, &visual_entry);

        let mut stsd_body = Vec::new();
        stsd_body.extend_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&visual_box);
        let sample_desc = full_box(*b"stsd", 0, 0, &stsd_body);

        let mdat = box_of(*b"mdat", sample_payload);
        let sample_offset = (ftyp.len() + 8) as u32;

        let time_box = full_box(
            *b"stts",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                3000u32.to_be_bytes(),
            ]
            .concat(),
        );
        let chunk_map = full_box(
            *b"stsc",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
            ]
            .concat(),
        );
        let size_box = full_box(
            *b"stsz",
            0,
            0,
            &[
                0u32.to_be_bytes(),
                1u32.to_be_bytes(),
                (sample_payload.len() as u32).to_be_bytes(),
            ]
            .concat(),
        );
        let offset_box = full_box(
            *b"stco",
            0,
            0,
            &[1u32.to_be_bytes(), sample_offset.to_be_bytes()].concat(),
        );
        let stbl = box_of(
            *b"stbl",
            &[sample_desc, time_box, chunk_map, size_box, offset_box].concat(),
        );
        let minf = box_of(*b"minf", &stbl);
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&90_000u32.to_be_bytes());
        mdhd.extend_from_slice(&3000u32.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 4]);
        let mdhd = full_box(*b"mdhd", 0, 0, &mdhd);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let trak = box_of(
            *b"trak",
            &[
                tkhd_with_matrix(1, identity, 1920, 1080),
                box_of(*b"mdia", &[mdhd, hdlr, minf].concat()),
            ]
            .concat(),
        );
        let moov = box_of(*b"moov", &trak);
        [ftyp, mdat, moov].concat()
    }

    #[test]
    fn parses_mp4_av01_vp09_and_vp08_video_entries_as_raw_samples() {
        for (fourcc, expected) in [
            (*b"av01", VideoCodec::Av1),
            (*b"vp09", VideoCodec::Vp9),
            (*b"vp08", VideoCodec::Vp8),
        ] {
            let payload = [0x12, 0x00, 0x0a, 0x0b, 0x0c];
            let bytes = build_non_nal_video_mp4(fourcc, &payload);
            let mut cursor = Cursor::new(bytes);
            let index = Mp4Index::parse(&mut cursor).expect("parses non-NAL MP4");
            assert_eq!(index.video.codec, expected);
            assert_eq!((index.video.width, index.video.height), (1920, 1080));
            assert_eq!(index.video.nal_length_size, 0);
            assert_eq!(index.video.samples.len(), 1);
            let mut out = Vec::new();
            index
                .read_video_annex_b(&mut cursor, 0, true, &mut out)
                .expect("reads raw packet");
            assert_eq!(out, payload);
        }
    }

    fn build_aac_mp4a_box() -> Vec<u8> {
        let asc = [0x11u8, 0x90];
        let dsi = [0x05, asc.len() as u8, asc[0], asc[1]];
        let mut dec_cfg = vec![0x04, (13 + dsi.len()) as u8, 0x40, 0x15];
        dec_cfg.extend_from_slice(&[0u8; 11]);
        dec_cfg.extend_from_slice(&dsi);
        let mut es_desc = vec![0x03, (3 + dec_cfg.len()) as u8, 0, 1, 0];
        es_desc.extend_from_slice(&dec_cfg);
        let esds = full_box(*b"esds", 0, 0, &es_desc);
        let mut mp4a = vec![0u8; 16];
        mp4a.extend_from_slice(&2u16.to_be_bytes());
        mp4a.extend_from_slice(&16u16.to_be_bytes());
        mp4a.extend_from_slice(&0u32.to_be_bytes());
        mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
        mp4a.extend_from_slice(&esds);
        box_of(*b"mp4a", &mp4a)
    }

    #[test]
    fn parse_audio_reads_audio_only_mp4_without_video_track() {
        let ftyp = box_of(*b"ftyp", b"M4A \0\0\x02\0M4A isom");
        let audio_payload = [0xde, 0xad, 0xbe, 0xef];
        let mdat = box_of(*b"mdat", &audio_payload);
        let offset = (ftyp.len() + 8) as u32;
        let sample_desc = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &build_aac_mp4a_box()].concat(),
        );
        let time_to_sample = full_box(
            *b"stts",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                1024u32.to_be_bytes(),
            ]
            .concat(),
        );
        let chunk_map = full_box(*b"stsc", 0, 0, &[1u32.to_be_bytes(); 4].concat());
        let sample_sizes = full_box(
            *b"stsz",
            0,
            0,
            &[0u32, 1, audio_payload.len() as u32]
                .map(u32::to_be_bytes)
                .concat(),
        );
        let chunk_offsets = full_box(
            *b"stco",
            0,
            0,
            &[1u32, offset].map(u32::to_be_bytes).concat(),
        );
        let stbl = box_of(
            *b"stbl",
            &[
                sample_desc,
                time_to_sample,
                chunk_map,
                sample_sizes,
                chunk_offsets,
            ]
            .concat(),
        );
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&48_000u32.to_be_bytes());
        mdhd.extend_from_slice(&1024u32.to_be_bytes());
        mdhd.extend_from_slice(&[0u8; 4]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 12]);
        let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        let mdia = box_of(
            *b"mdia",
            &[
                full_box(*b"mdhd", 0, 0, &mdhd),
                full_box(*b"hdlr", 0, 0, &hdlr),
                box_of(*b"minf", &stbl),
            ]
            .concat(),
        );
        let trak = box_of(
            *b"trak",
            &[tkhd_with_matrix(1, identity, 0, 0), mdia].concat(),
        );
        let bytes = [ftyp, mdat, box_of(*b"moov", &trak)].concat();
        let mut cursor = Cursor::new(bytes);
        assert!(matches!(
            Mp4Index::parse(&mut cursor),
            Err(Mp4Error::NoVideoTrack)
        ));
        cursor.set_position(0);
        let tracks = Mp4Index::parse_audio(&mut cursor).expect("audio-only M4A parses");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].samples.len(), 1);
        assert_eq!(tracks[0].samples[0].size, 4);
    }

    #[test]
    fn mp4_mpeg_audio_layer2_frame_header_switches_mp3_to_mp2() {
        assert!(is_mpeg_layer2_header([0xff, 0xfc])); // MPEG-1 Layer II
        assert!(is_mpeg_layer2_header([0xff, 0xf4])); // MPEG-2 Layer II
        assert!(!is_mpeg_layer2_header([0xff, 0xfb])); // MPEG-1 Layer III
        assert!(!is_mpeg_layer2_header([0x00, 0xfc])); // not frame sync

        let mut track = AudioTrack {
            codec: AudioCodec::Mp3,
            sample_rate: 48_000,
            channels: 2,
            pre_skip: 0,
            timescale: 48_000,
            samples: vec![AudioSample {
                offset: 4,
                size: 4,
                pts: Duration::ZERO,
                duration: Duration::from_millis(24),
            }],
            language: None,
            title: None,
        };
        let mut cursor = Cursor::new(vec![0, 0, 0, 0, 0xff, 0xfc, 0x80, 0x00]);
        refine_mpeg_audio_layers(&mut cursor, std::slice::from_mut(&mut track));
        assert_eq!(track.codec, AudioCodec::Mp2);
    }
}
