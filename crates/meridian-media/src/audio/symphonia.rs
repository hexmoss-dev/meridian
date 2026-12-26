//! Pure-Rust decoding: container packets (AAC-LC, MP3, FLAC, ALAC, PCM) and
//! whole audio files and streams (MP4, Matroska, Ogg, WAV, FLAC, MP3, ADTS).

use std::{
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

use symphonia::core::{
    audio::{Channels, GenericAudioBufferRef},
    codecs::{
        CodecParameters,
        audio::{
            AudioCodecId, AudioCodecParameters, AudioDecoder, AudioDecoderOptions, well_known,
        },
    },
    errors::Error,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, probe::Hint},
    io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    packet::PacketRef,
    units::{Duration as SymphoniaDuration, Time, TimeBase, Timestamp},
};

use super::{AudioError, OUTPUT_MAX_CHANNELS, append_downmixed};
use crate::mp4::{AudioCodec, AudioTrack};

/// Decodes one container track's packets.
pub(super) struct PacketDecoder {
    decoder: Box<dyn AudioDecoder>,
    samples: Vec<f32>,
    sample_rate: u32,
    channels: usize,
}

impl PacketDecoder {
    pub(super) fn open(track: &AudioTrack) -> Result<Self, AudioError> {
        let params = codec_parameters(track).ok_or(AudioError::Unsupported(track.codec.name()))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())?;
        let opened = decoder.codec_params();
        Ok(Self {
            sample_rate: opened.sample_rate.unwrap_or(track.sample_rate),
            channels: opened
                .channels
                .as_ref()
                .map_or(usize::from(track.channels), Channels::count),
            decoder,
            samples: Vec::new(),
        })
    }

    pub(super) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(super) fn channels(&self) -> usize {
        self.channels.clamp(1, OUTPUT_MAX_CHANNELS)
    }

    pub(super) fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AudioError> {
        let packet = PacketRef::new(0, Timestamp::ZERO, SymphoniaDuration::ZERO, packet);
        let decoded = self.decoder.decode_ref(&packet)?;
        let (rate, channels) = append_decoded(&decoded, &mut self.samples, out);
        self.sample_rate = rate;
        self.channels = channels;
        Ok(())
    }

    pub(super) fn reset(&mut self) {
        self.decoder.reset();
    }
}

/// Appends `decoded` to `out` as interleaved samples of at most two
/// channels, returning its sample rate and channel count.
fn append_decoded(
    decoded: &GenericAudioBufferRef<'_>,
    samples: &mut Vec<f32>,
    out: &mut Vec<f32>,
) -> (u32, usize) {
    let spec = decoded.spec();
    let rate = spec.rate();
    let channels = spec.channels().count();
    decoded.copy_to_vec_interleaved(samples);
    append_downmixed(samples, channels, out, |sample| sample);
    (rate, channels)
}

// Default packet-frame budget for PCM tracks without a prebuilt sample table
// (fragmented MP4, streaming, or Matroska).
const DEFAULT_PCM_MAX_FRAMES: u64 = 65_536;

fn codec_parameters(track: &AudioTrack) -> Option<AudioCodecParameters> {
    let mut params = AudioCodecParameters::new();
    params
        .with_sample_rate(track.sample_rate)
        .with_channels(Channels::Discrete(u16::from(track.channels.max(1))));
    match &track.codec {
        AudioCodec::Aac { config } => {
            params
                .for_codec(well_known::CODEC_ID_AAC)
                .with_extra_data(config.clone().into_boxed_slice());
        }
        AudioCodec::Mp3 => {
            params.for_codec(well_known::CODEC_ID_MP3);
        }
        AudioCodec::Flac { stream_info } => {
            params
                .for_codec(well_known::CODEC_ID_FLAC)
                .with_extra_data(stream_info.clone().into_boxed_slice());
        }
        AudioCodec::Alac { config } => {
            params
                .for_codec(well_known::CODEC_ID_ALAC)
                .with_extra_data(config.clone().into_boxed_slice());
        }
        &AudioCodec::Pcm {
            bits,
            float,
            big_endian,
        } => {
            let frame_bytes = usize::from(bits / 8) * usize::from(track.channels.max(1));
            let max_frames = track
                .samples
                .iter()
                .map(|sample| sample.size)
                .max()
                .map_or(DEFAULT_PCM_MAX_FRAMES, |largest| {
                    ((largest as usize) / frame_bytes.max(1)).max(1) as u64
                });
            params
                .for_codec(pcm_codec(bits, float, big_endian)?)
                .with_bits_per_coded_sample(u32::from(bits))
                .with_max_frames_per_packet(max_frames);
        }
        AudioCodec::Opus
        | AudioCodec::OpusMultistream { .. }
        | AudioCodec::Vorbis { .. }
        | AudioCodec::Ac3
        | AudioCodec::Eac3
        | AudioCodec::Dts
        | AudioCodec::TrueHd
        | AudioCodec::Mp2 => {
            return None;
        }
    }
    Some(params)
}

fn pcm_codec(bits: u8, float: bool, big_endian: bool) -> Option<AudioCodecId> {
    Some(match (bits, float, big_endian) {
        // Matroska stores 8-bit integer PCM unsigned.
        (8, false, _) => well_known::CODEC_ID_PCM_U8,
        (16, false, false) => well_known::CODEC_ID_PCM_S16LE,
        (16, false, true) => well_known::CODEC_ID_PCM_S16BE,
        (24, false, false) => well_known::CODEC_ID_PCM_S24LE,
        (24, false, true) => well_known::CODEC_ID_PCM_S24BE,
        (32, false, false) => well_known::CODEC_ID_PCM_S32LE,
        (32, false, true) => well_known::CODEC_ID_PCM_S32BE,
        (32, true, false) => well_known::CODEC_ID_PCM_F32LE,
        (32, true, true) => well_known::CODEC_ID_PCM_F32BE,
        (64, true, false) => well_known::CODEC_ID_PCM_F64LE,
        (64, true, true) => well_known::CODEC_ID_PCM_F64BE,
        _ => return None,
    })
}

/// One decodable audio track of an [`AudioFile`].
#[derive(Debug, Clone, PartialEq)]
pub struct FileTrack {
    pub id: u32,
    /// The codec's short name (`"aac"`, `"flac"`, ...).
    pub codec: &'static str,
    /// The language tag the container gives the track.
    pub language: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<usize>,
    pub duration: Option<Duration>,
}

/// An audio file or stream demuxed and decoded in pure Rust: MP4 and M4A,
/// Matroska and `WebM`, Ogg, WAV, FLAC, MP3 and ADTS AAC.
pub struct AudioFile {
    format: Box<dyn FormatReader>,
    tracks: Vec<FileTrack>,
    track: usize,
    decoder: Box<dyn AudioDecoder>,
    samples: Vec<f32>,
    sample_rate: u32,
    channels: usize,
    /// Where the last seek asked to land, until a packet reaches past it.
    seek_target: Option<Duration>,
}

impl AudioFile {
    /// Probes `reader` for its container, using the file `extension` as a
    /// hint when known, and opens a decoder for its first audio track.
    ///
    /// # Errors
    /// When the container is not recognized, has no decodable audio track,
    /// or reading fails.
    pub fn open<R: Read + Seek + Send + Sync + 'static>(
        reader: R,
        extension: Option<&str>,
    ) -> Result<Self, AudioError> {
        let source = Source::new(reader)?;
        let stream = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe().probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;
        let tracks = file_tracks(format.tracks());
        let first = tracks.first().ok_or(AudioError::NoTrack(0))?;
        let decoder = open_decoder(format.tracks(), first.id)?;
        let mut file = Self {
            format,
            tracks,
            track: 0,
            decoder,
            samples: Vec::new(),
            sample_rate: 0,
            channels: 0,
            seek_target: None,
        };
        file.refresh_format();
        Ok(file)
    }

    /// The decodable audio tracks, in container order.
    pub fn tracks(&self) -> &[FileTrack] {
        &self.tracks
    }

    /// The position in [`Self::tracks`] of the track being decoded.
    pub fn track(&self) -> usize {
        self.track
    }

    /// Switches decoding to track `index` of [`Self::tracks`].
    ///
    /// # Errors
    /// When there is no such track or its decoder cannot be opened.
    pub fn select_track(&mut self, index: usize) -> Result<(), AudioError> {
        let id = self.tracks.get(index).ok_or(AudioError::NoTrack(index))?.id;
        self.decoder = open_decoder(self.format.tracks(), id)?;
        self.track = index;
        self.samples.clear();
        self.seek_target = None;
        self.refresh_format();
        Ok(())
    }

    /// Sample rate of the decoded samples.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channels of the decoded samples, folded to at most two.
    pub fn channels(&self) -> usize {
        self.channels.clamp(1, OUTPUT_MAX_CHANNELS)
    }

    /// Length of the track being decoded, when the container states it.
    pub fn duration(&self) -> Option<Duration> {
        self.tracks.get(self.track)?.duration
    }

    /// Moves decoding to `position`, returning where decoding resumes: the
    /// next decoded samples start there, the part of their packet before it
    /// dropped.
    ///
    /// # Errors
    /// When the stream cannot seek there.
    pub fn seek(&mut self, position: Duration) -> Result<Duration, AudioError> {
        let id = self.tracks[self.track].id;
        let seconds = i64::try_from(position.as_secs()).unwrap_or(i64::MAX);
        let time = Time::try_new(seconds, position.subsec_nanos()).unwrap_or(Time::MAX);
        let seeked = self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(id),
            },
        )?;
        self.decoder.reset();
        let target = self.timestamp(seeked.required_ts);
        self.seek_target = Some(target);
        Ok(target)
    }

    /// Decodes the next packet of the selected track, appending interleaved
    /// samples to `out`, and returns its presentation time, or `None` at the
    /// end of the stream.
    ///
    /// # Errors
    /// When reading fails or the packet does not decode; decoding may go on
    /// with the next call.
    pub fn decode_next(&mut self, out: &mut Vec<f32>) -> Result<Option<Duration>, AudioError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.seek_target = None;
                    return Ok(None);
                }
                Err(Error::IoError(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    self.seek_target = None;
                    return Ok(None);
                }
                Err(Error::ResetRequired) => {
                    self.reopen()?;
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            if packet.track_id != self.tracks[self.track].id {
                continue;
            }
            let decoded = self.decoder.decode(&packet)?;
            let start = out.len();
            let (rate, channels) = append_decoded(&decoded, &mut self.samples, out);
            self.sample_rate = rate;
            self.channels = channels;
            if out.len() == start {
                continue;
            }
            let pts = self.timestamp(packet.pts);
            if let Some(kept) = self.trim_to_seek_target(pts, start, out) {
                return Ok(Some(kept));
            }
        }
    }

    /// Drops the samples appended from `start` that lie before the pending
    /// seek target, returning the time of the first sample kept or `None` when
    /// the whole packet fell before it.
    fn trim_to_seek_target(
        &mut self,
        pts: Duration,
        start: usize,
        out: &mut Vec<f32>,
    ) -> Option<Duration> {
        let Some(target) = self.seek_target.take() else {
            return Some(pts);
        };
        let early = target.saturating_sub(pts);
        let frames = (early.as_secs_f64() * f64::from(self.sample_rate)).round() as usize;
        let samples = frames.saturating_mul(self.channels());
        if samples >= out.len() - start {
            out.truncate(start);
            self.seek_target = Some(target);
            return None;
        }
        out.drain(start..start + samples);
        Some(pts.max(target))
    }

    /// Picks the tracks up again after a chained stream changed them.
    fn reopen(&mut self) -> Result<(), AudioError> {
        self.tracks = file_tracks(self.format.tracks());
        self.track = 0;
        let first = self.tracks.first().ok_or(AudioError::NoTrack(0))?;
        self.decoder = open_decoder(self.format.tracks(), first.id)?;
        self.samples.clear();
        self.seek_target = None;
        self.refresh_format();
        Ok(())
    }

    fn refresh_format(&mut self) {
        let params = self.decoder.codec_params();
        self.sample_rate = params.sample_rate.unwrap_or(self.sample_rate);
        self.channels = params
            .channels
            .as_ref()
            .map_or(self.channels, Channels::count);
    }

    /// `ts` of the selected track as a time; audio tracks without a stated
    /// time base count timestamps in sample frames.
    fn timestamp(&self, ts: Timestamp) -> Duration {
        let id = self.tracks[self.track].id;
        let time_base = self
            .format
            .tracks()
            .iter()
            .find(|track| track.id == id)
            .and_then(|track| track.time_base)
            .unwrap_or_else(|| {
                TimeBase::try_from_recip(self.sample_rate.max(1)).expect("sample rate is non-zero")
            });
        time_to_duration(time_base.calc_time_saturating(ts))
    }
}

fn time_to_duration(time: Time) -> Duration {
    if time <= Time::ZERO {
        return Duration::ZERO;
    }
    let (seconds, nanos) = time.parts();
    Duration::new(seconds as u64, nanos)
}

fn file_tracks(tracks: &[Track]) -> Vec<FileTrack> {
    let registry = symphonia::default::get_codecs();
    tracks
        .iter()
        .filter_map(|track| {
            let Some(CodecParameters::Audio(params)) = track.codec_params.as_ref() else {
                return None;
            };
            let registered = registry.get_audio_decoder(params.codec)?;
            let duration = track
                .time_base
                .zip(track.duration)
                .and_then(|(time_base, dur)| time_base.calc_duration(dur))
                .map(time_to_duration);
            Some(FileTrack {
                id: track.id,
                codec: registered.codec.info.short_name,
                language: track.language.clone().filter(|tag| tag != "und"),
                sample_rate: params.sample_rate,
                channels: params.channels.as_ref().map(Channels::count),
                duration,
            })
        })
        .collect()
}

fn open_decoder(tracks: &[Track], id: u32) -> Result<Box<dyn AudioDecoder>, AudioError> {
    let track = tracks
        .iter()
        .find(|track| track.id == id)
        .ok_or(AudioError::NoTrack(id as usize))?;
    let Some(CodecParameters::Audio(params)) = track.codec_params.as_ref() else {
        return Err(AudioError::NoTrack(id as usize));
    };
    Ok(symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())?)
}

/// Any seekable reader as a symphonia source; its length is known when the
/// reader can seek to its end.
struct Source<R> {
    reader: R,
    len: Option<u64>,
}

impl<R: Read + Seek> Source<R> {
    fn new(mut reader: R) -> io::Result<Self> {
        let len = match reader.seek(SeekFrom::End(0)) {
            Ok(len) => Some(len),
            Err(err) if err.kind() == io::ErrorKind::Unsupported => None,
            Err(err) => return Err(err),
        };
        reader.seek(SeekFrom::Start(0))?;
        Ok(Self { reader, len })
    }
}

impl<R: Read> Read for Source<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl<R: Seek> Seek for Source<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.reader.seek(pos)
    }
}

impl<R: Read + Seek + Send + Sync> MediaSource for Source<R> {
    fn is_seekable(&self) -> bool {
        self.len.is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

#[cfg(test)]
mod tests;
