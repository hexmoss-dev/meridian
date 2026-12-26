//! Audio decoding and a PipeWire F32LE playback sink with a sample-counted
//! master clock for A/V sync.
//!
//! Opus decodes through `libopus` and Vorbis through `lewton`. With the
//! `symphonia` feature AAC-LC, MP3, FLAC, ALAC and PCM decode in pure Rust,
//! and [`symphonia::AudioFile`] plays whole audio files and streams. AAC
//! otherwise decodes through runtime-loaded `libfdk-aac.so.2`, and whatever
//! no other backend takes (HE-AAC without `libfdk-aac`, AC-3, E-AC-3) through
//! runtime-loaded `libavcodec`.

mod fdk;
mod output;
#[cfg(feature = "symphonia")]
pub mod symphonia;

pub use self::{fdk::aac_available, output::AudioOutput};

use std::{
    borrow::Cow,
    ffi::{CStr, c_int},
};
#[cfg(test)]
use std::{
    collections::VecDeque,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use self::fdk::AacDecoder;
#[cfg(test)]
use self::output::{CLOCK_STALL_TIMEOUT, SharedAudio, frames_to_duration};
#[cfg(test)]
use crate::clock::clamp_rate;
use crate::{
    avcodec::{AvcodecAudio, AvcodecError},
    mp4::{AudioCodec, AudioTrack},
};

const FDK_LIBRARY: &str = "libfdk-aac.so.2";
const OUTPUT_MAX_CHANNELS: usize = 2;
/// MPEG-4 audio object type of AAC-LC in an `AudioSpecificConfig`.
const AAC_LC: u8 = 2;
const OPUS_RATE: u32 = 48_000;
const OPUS_MAX_FRAME: usize = 5760;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("AAC decoder library {FDK_LIBRARY} is not available: {0}")]
    AacUnavailable(String),
    #[error("AAC decode error (code 0x{0:x})")]
    AacDecode(c_int),
    #[error("Opus error: {0}")]
    Opus(#[from] opus::Error),
    #[error("Vorbis error: {0}")]
    Vorbis(String),
    #[error("PipeWire error: {0}")]
    PipeWire(#[from] pipewire::Error),
    #[error("audio thread error: {0}")]
    Thread(#[from] std::io::Error),
    #[error("unsupported channel count: {0}")]
    Channels(u8),
    #[error(transparent)]
    Avcodec(#[from] AvcodecError),
    #[cfg(feature = "symphonia")]
    #[error("audio decoding failed: {0}")]
    Symphonia(#[from] ::symphonia::core::errors::Error),
    #[error("no decoder in this build handles {0}")]
    Unsupported(&'static str),
    #[error("the audio stream has no track {0}")]
    NoTrack(usize),
}

fn i16_sample(sample: i16) -> f32 {
    f32::from(sample) / 32768.0
}

#[derive(Clone, Copy)]
enum ChannelOrder {
    /// Standard SMPTE / WAVE / `FFmpeg` channel order (`FL, FR, FC, LFE, BL, BR, ...`).
    Smpte,
    /// Vorbis I specification channel order (`FL, FC, FR, BL, BR, LFE, ...`).
    Vorbis,
}

fn downmix_frame_smpte<S: Copy>(frame: &[S], to_f32: &impl Fn(S) -> f32) -> (f32, f32) {
    let mut left = to_f32(frame[0]);
    let mut right = to_f32(frame[1]);
    match frame.len() {
        3 => {
            let center = to_f32(frame[2]) * 0.707;
            left += center;
            right += center;
        }
        4 => {
            left += to_f32(frame[2]) * 0.5;
            right += to_f32(frame[3]) * 0.5;
        }
        5 => {
            let center = to_f32(frame[2]) * 0.707;
            left += center + to_f32(frame[3]) * 0.5;
            right += center + to_f32(frame[4]) * 0.5;
        }
        6 => {
            // Skip LFE (`frame[3]`) per ITU-R BS.775 stereo downmix.
            let center = to_f32(frame[2]) * 0.707;
            left += center + to_f32(frame[4]) * 0.5;
            right += center + to_f32(frame[5]) * 0.5;
        }
        7 => {
            // 6.1: `[FL, FR, FC, LFE, BC, SL, SR]`.
            let center = to_f32(frame[2]) * 0.707 + to_f32(frame[4]) * 0.5;
            left += center + to_f32(frame[5]) * 0.5;
            right += center + to_f32(frame[6]) * 0.5;
        }
        _ => {
            // 7.1+ `[FL, FR, FC, LFE, BL, BR, SL, SR, ...]`: skip LFE (`frame[3]`).
            let center = to_f32(frame[2]) * 0.707;
            left += center;
            right += center;
            for pair in frame[4..].chunks(2) {
                if let Some(&r) = pair.get(1) {
                    left += to_f32(pair[0]) * 0.5;
                    right += to_f32(r) * 0.5;
                } else {
                    let rear = to_f32(pair[0]) * 0.5;
                    left += rear;
                    right += rear;
                }
            }
        }
    }
    (left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0))
}

fn downmix_frame_vorbis<S: Copy>(frame: &[S], to_f32: &impl Fn(S) -> f32) -> (f32, f32) {
    let (left, right) = match frame.len() {
        3 => {
            let c = to_f32(frame[1]) * 0.707;
            (to_f32(frame[0]) + c, to_f32(frame[2]) + c)
        }
        4 => (
            to_f32(frame[0]) + to_f32(frame[2]) * 0.5,
            to_f32(frame[1]) + to_f32(frame[3]) * 0.5,
        ),
        5 | 6 => {
            let c = to_f32(frame[1]) * 0.707;
            (
                to_f32(frame[0]) + c + to_f32(frame[3]) * 0.5,
                to_f32(frame[2]) + c + to_f32(frame[4]) * 0.5,
            )
        }
        7 => {
            let c = to_f32(frame[1]) * 0.707 + to_f32(frame[5]) * 0.5;
            (
                to_f32(frame[0]) + c + to_f32(frame[3]) * 0.5,
                to_f32(frame[2]) + c + to_f32(frame[4]) * 0.5,
            )
        }
        8 => {
            let c = to_f32(frame[1]) * 0.707;
            (
                to_f32(frame[0]) + c + f32::midpoint(to_f32(frame[3]), to_f32(frame[5])),
                to_f32(frame[2]) + c + f32::midpoint(to_f32(frame[4]), to_f32(frame[6])),
            )
        }
        _ => return downmix_frame_smpte(frame, to_f32),
    };
    (left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0))
}

/// Appends interleaved `pcm` of `channels` channels to `out` as `f32` in
/// `-1.0..=1.0`, folding layouts wider than stereo into two channels.
fn append_downmixed<S: Copy>(
    pcm: &[S],
    channels: usize,
    out: &mut Vec<f32>,
    to_f32: impl Fn(S) -> f32,
) {
    append_downmixed_with_order(pcm, channels, ChannelOrder::Smpte, out, to_f32);
}

fn append_downmixed_with_order<S: Copy>(
    pcm: &[S],
    channels: usize,
    order: ChannelOrder,
    out: &mut Vec<f32>,
    to_f32: impl Fn(S) -> f32,
) {
    if channels <= OUTPUT_MAX_CHANNELS {
        out.extend(pcm.iter().map(|&sample| to_f32(sample)));
        return;
    }
    let frames = pcm.len() / channels;
    out.reserve(frames * OUTPUT_MAX_CHANNELS);
    for frame in pcm.chunks_exact(channels) {
        let (left, right) = match order {
            ChannelOrder::Smpte => downmix_frame_smpte(frame, &to_f32),
            ChannelOrder::Vorbis => downmix_frame_vorbis(frame, &to_f32),
        };
        out.push(left);
        out.push(right);
    }
}

struct VorbisDecoder {
    ident: lewton::header::IdentHeader,
    setup: lewton::header::SetupHeader,
    prev: lewton::audio::PreviousWindowRight,
    sample_rate: u32,
    out_channels: usize,
}

impl VorbisDecoder {
    fn new(headers: &[Vec<u8>; 3]) -> Result<Self, AudioError> {
        let ident = lewton::header::read_header_ident(&headers[0])
            .map_err(|err| AudioError::Vorbis(err.to_string()))?;
        let _comment = lewton::header::read_header_comment(&headers[1])
            .map_err(|err| AudioError::Vorbis(err.to_string()))?;
        let setup = lewton::header::read_header_setup(
            &headers[2],
            ident.audio_channels,
            (ident.blocksize_0, ident.blocksize_1),
        )
        .map_err(|err| AudioError::Vorbis(err.to_string()))?;
        let sample_rate = ident.audio_sample_rate.clamp(8_000, 384_000);
        let out_channels = usize::from(ident.audio_channels).clamp(1, OUTPUT_MAX_CHANNELS);
        Ok(Self {
            ident,
            setup,
            prev: lewton::audio::PreviousWindowRight::new(),
            sample_rate,
            out_channels,
        })
    }

    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AudioError> {
        let decoded: lewton::samples::InterleavedSamples<i16> =
            lewton::audio::read_audio_packet_generic(
                &self.ident,
                &self.setup,
                packet,
                &mut self.prev,
            )
            .map_err(|err| AudioError::Vorbis(err.to_string()))?;
        let src_channels = usize::from(self.ident.audio_channels).max(1);
        append_downmixed_with_order(
            &decoded.samples,
            src_channels,
            ChannelOrder::Vorbis,
            out,
            i16_sample,
        );
        Ok(())
    }

    fn reset(&mut self) {
        self.prev = lewton::audio::PreviousWindowRight::new();
    }
}

/// Decodes container audio packets into interleaved `f32` PCM of at most two channels.
pub struct AudioDecoder(AudioDecoderInner);

enum AudioDecoderInner {
    Opus {
        decoder: opus::Decoder,
        channels: usize,
        skip_remaining: usize,
        pre_skip: usize,
        scratch: Vec<f32>,
    },
    Aac(Box<AacDecoder>),
    Vorbis(Box<VorbisDecoder>),
    #[cfg(feature = "symphonia")]
    Symphonia(Box<symphonia::PacketDecoder>),
    Avcodec {
        decoder: Box<AvcodecAudio>,
        scratch: Vec<f32>,
    },
}

impl AudioDecoder {
    /// Opens a decoder for `track`.
    ///
    /// # Errors
    /// When the codec library is unavailable or rejects the track parameters.
    pub fn open(track: &AudioTrack) -> Result<Self, AudioError> {
        let inner = match &track.codec {
            AudioCodec::Opus => open_opus(track)?,
            AudioCodec::OpusMultistream { head } => open_multichannel_opus_head(track, head)?,
            AudioCodec::Aac { config } => open_aac(track, config)?,
            AudioCodec::Vorbis { headers } => {
                AudioDecoderInner::Vorbis(Box::new(VorbisDecoder::new(headers)?))
            }
            _ => open_lossless_or_avcodec(track)?,
        };
        Ok(Self(inner))
    }

    /// Wraps an already-opened [`AvcodecAudio`] decoder (for example one opened
    /// from an `AVCodecParameters` stream), automatically downmixing >2 channels
    /// to stereo.
    #[must_use]
    pub fn from_avcodec(decoder: AvcodecAudio) -> Self {
        Self(AudioDecoderInner::Avcodec {
            decoder: Box::new(decoder),
            scratch: Vec::new(),
        })
    }

    pub fn sample_rate(&self) -> u32 {
        match &self.0 {
            AudioDecoderInner::Opus { .. } => OPUS_RATE,
            AudioDecoderInner::Aac(decoder) => decoder.sample_rate,
            AudioDecoderInner::Vorbis(decoder) => decoder.sample_rate,
            #[cfg(feature = "symphonia")]
            AudioDecoderInner::Symphonia(decoder) => decoder.sample_rate(),
            AudioDecoderInner::Avcodec { decoder, .. } => decoder.sample_rate(),
        }
    }

    pub fn channels(&self) -> usize {
        match &self.0 {
            AudioDecoderInner::Opus { channels, .. } => *channels,
            AudioDecoderInner::Aac(decoder) => decoder.channels,
            AudioDecoderInner::Vorbis(decoder) => decoder.out_channels,
            #[cfg(feature = "symphonia")]
            AudioDecoderInner::Symphonia(decoder) => decoder.channels(),
            AudioDecoderInner::Avcodec { decoder, .. } => {
                decoder.channels().clamp(1, OUTPUT_MAX_CHANNELS)
            }
        }
    }

    /// Decodes one compressed packet and appends interleaved `f32` samples to `out`.
    ///
    /// # Errors
    /// When decoding fails.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AudioError> {
        match &mut self.0 {
            AudioDecoderInner::Opus {
                decoder,
                channels,
                skip_remaining,
                scratch,
                ..
            } => {
                let frames = decoder.decode_float(packet, scratch, false)?;
                let skip = (*skip_remaining).min(frames);
                *skip_remaining -= skip;
                let start = skip * *channels;
                let end = frames * *channels;
                out.extend_from_slice(&scratch[start..end]);
                Ok(())
            }
            AudioDecoderInner::Aac(decoder) => decoder.decode(packet, out),
            AudioDecoderInner::Vorbis(decoder) => decoder.decode(packet, out),
            #[cfg(feature = "symphonia")]
            AudioDecoderInner::Symphonia(decoder) => decoder.decode(packet, out),
            AudioDecoderInner::Avcodec { decoder, scratch } => {
                decoder.decode_each(packet, scratch, |frame, channels| {
                    append_downmixed(frame, channels, out, |sample| sample);
                })?;
                Ok(())
            }
        }
    }

    /// Clears internal decoder history after a seek.
    pub fn reset(&mut self) {
        match &mut self.0 {
            AudioDecoderInner::Opus {
                decoder,
                skip_remaining,
                pre_skip,
                ..
            } => {
                let _ = decoder.reset_state();
                *skip_remaining = *pre_skip;
            }
            AudioDecoderInner::Aac(decoder) => decoder.reset(),
            AudioDecoderInner::Vorbis(decoder) => decoder.reset(),
            #[cfg(feature = "symphonia")]
            AudioDecoderInner::Symphonia(decoder) => decoder.reset(),
            AudioDecoderInner::Avcodec { decoder, .. } => decoder.reset(),
        }
    }
}

fn open_opus(track: &AudioTrack) -> Result<AudioDecoderInner, AudioError> {
    let opus_channels = match track.channels {
        1 => opus::Channels::Mono,
        2 => opus::Channels::Stereo,
        3..=8 => return open_multichannel_opus(track),
        other => return Err(AudioError::Channels(other)),
    };
    let channels = usize::from(track.channels);
    let decoder = opus::Decoder::new(OPUS_RATE, opus_channels)?;
    let pre_skip = usize::from(track.pre_skip);
    Ok(AudioDecoderInner::Opus {
        decoder,
        channels,
        skip_remaining: pre_skip,
        pre_skip,
        scratch: vec![0.0f32; OPUS_MAX_FRAME * channels],
    })
}

/// Builds a standard RFC 7845 `OpusHead` (channel mapping family 1, Vorbis
/// layout order) for 3..=8 channel streams so `libavcodec`'s native `"opus"`
/// decoder handles multistream packets and `AudioDecoder` downmixes to stereo.
fn opus_multistream_head(channels: u8, pre_skip: u16) -> Option<Vec<u8>> {
    let (streams, coupled, mapping): (u8, u8, &[u8]) = match channels {
        3 => (2, 1, &[0, 2, 1]),
        4 => (2, 2, &[0, 1, 2, 3]),
        5 => (3, 2, &[0, 4, 1, 2, 3]),
        6 => (4, 2, &[0, 4, 1, 2, 3, 5]),
        7 => (5, 2, &[0, 4, 1, 2, 3, 5, 6]),
        8 => (5, 3, &[0, 6, 1, 2, 3, 4, 5, 7]),
        _ => return None,
    };
    let mut head = Vec::with_capacity(21 + mapping.len());
    head.extend_from_slice(b"OpusHead");
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&OPUS_RATE.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes());
    head.push(1);
    head.push(streams);
    head.push(coupled);
    head.extend_from_slice(mapping);
    Some(head)
}

fn open_multichannel_opus_head(
    track: &AudioTrack,
    head: &[u8],
) -> Result<AudioDecoderInner, AudioError> {
    let decoder = AvcodecAudio::new(c"opus", head, OPUS_RATE, usize::from(track.channels))?;
    Ok(AudioDecoderInner::Avcodec {
        decoder: Box::new(decoder),
        scratch: Vec::new(),
    })
}

fn open_multichannel_opus(track: &AudioTrack) -> Result<AudioDecoderInner, AudioError> {
    let head = opus_multistream_head(track.channels, track.pre_skip)
        .ok_or(AudioError::Channels(track.channels))?;
    open_multichannel_opus_head(track, &head)
}

fn is_plain_aac_lc(config: &[u8]) -> bool {
    if config.len() < 2 || config[0] >> 3 != AAC_LC {
        return false;
    }
    let sf_index = ((config[0] & 0x07) << 1) | (config[1] >> 7);
    let base_len = if sf_index == 15 { 5 } else { 2 };
    // Trailing bytes past the base AudioSpecificConfig carry SBR/PS extensions
    // (explicit backward-compatible HE-AAC) that libfdk-aac/libavcodec decode.
    config.len() == base_len
}

/// AAC-LC decodes in pure Rust when the build has it; HE-AAC, and AAC-LC
/// without it, through `libfdk-aac` and then `libavcodec`.
fn open_aac(track: &AudioTrack, config: &[u8]) -> Result<AudioDecoderInner, AudioError> {
    if is_plain_aac_lc(config)
        && let Some(decoder) = open_symphonia(track)
    {
        return Ok(decoder);
    }
    match AacDecoder::new(config, track.sample_rate, track.channels) {
        Ok(decoder) => Ok(AudioDecoderInner::Aac(Box::new(decoder))),
        Err(error) => {
            tracing::debug!(%error, "libfdk-aac cannot decode the track, trying libavcodec");
            open_avcodec(track, c"aac", config)
        }
    }
}

fn open_lossless_or_avcodec(track: &AudioTrack) -> Result<AudioDecoderInner, AudioError> {
    if let Some(decoder) = open_symphonia(track) {
        return Ok(decoder);
    }
    let (name, extradata): (&CStr, Cow<'_, [u8]>) = match &track.codec {
        AudioCodec::Mp3 => (c"mp3float", Cow::Borrowed(&[])),
        AudioCodec::Mp2 => (c"mp2float", Cow::Borrowed(&[])),
        AudioCodec::Flac { stream_info } => (c"flac", Cow::Borrowed(stream_info)),
        AudioCodec::Alac { config } => (c"alac", Cow::Owned(alac_atom(config))),
        AudioCodec::Ac3 => (c"ac3", Cow::Borrowed(&[])),
        AudioCodec::Eac3 => (c"eac3", Cow::Borrowed(&[])),
        AudioCodec::Dts => (c"dca", Cow::Borrowed(&[])),
        AudioCodec::TrueHd => (c"truehd", Cow::Borrowed(&[])),
        codec => return Err(AudioError::Unsupported(codec.name())),
    };
    open_avcodec(track, name, &extradata)
}

/// The pure-Rust decoder for `track`, when the build has one that takes it.
#[cfg(feature = "symphonia")]
fn open_symphonia(track: &AudioTrack) -> Option<AudioDecoderInner> {
    match symphonia::PacketDecoder::open(track) {
        Ok(decoder) => Some(AudioDecoderInner::Symphonia(Box::new(decoder))),
        Err(error) => {
            tracing::debug!(%error, "no pure-Rust decoder takes the track");
            None
        }
    }
}

#[cfg(not(feature = "symphonia"))]
fn open_symphonia(_track: &AudioTrack) -> Option<AudioDecoderInner> {
    None
}

fn open_avcodec(
    track: &AudioTrack,
    name: &CStr,
    extradata: &[u8],
) -> Result<AudioDecoderInner, AudioError> {
    let decoder = AvcodecAudio::new(
        name,
        extradata,
        track.sample_rate,
        usize::from(track.channels),
    )?;
    Ok(AudioDecoderInner::Avcodec {
        decoder: Box::new(decoder),
        scratch: Vec::new(),
    })
}

/// `ALACSpecificConfig` wrapped in the `alac` atom `libavcodec` expects as
/// extradata.
fn alac_atom(config: &[u8]) -> Vec<u8> {
    let size = u32::try_from(config.len() + 12).unwrap_or(u32::MAX);
    [&size.to_be_bytes()[..], b"alac", &[0; 4], config].concat()
}

#[cfg(test)]
mod tests;
