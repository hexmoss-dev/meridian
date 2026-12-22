//! Audio decoding and a PipeWire F32LE playback sink with a sample-counted
//! master clock for A/V sync.
//!
//! Opus decodes through `libopus` and Vorbis through `lewton`. With the
//! `symphonia` feature AAC-LC, MP3, FLAC, ALAC and PCM decode in pure Rust,
//! and [`symphonia::AudioFile`] plays whole audio files and streams. AAC
//! otherwise decodes through runtime-loaded `libfdk-aac.so.2`, and whatever
//! no other backend takes (HE-AAC without `libfdk-aac`, AC-3, E-AC-3) through
//! runtime-loaded `libavcodec`.

#![expect(
    unsafe_code,
    reason = "libfdk-aac is loaded dynamically from the system's shared library"
)]

#[cfg(feature = "symphonia")]
pub mod symphonia;

use std::{
    borrow::Cow,
    collections::VecDeque,
    ffi::{CStr, c_int, c_uint, c_void},
    ptr::NonNull,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use pipewire::{
    context::ContextRc,
    core::PW_ID_CORE,
    keys,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamRc, StreamState},
};

use crate::{
    avcodec::{AvcodecAudio, AvcodecError},
    clock::clamp_rate,
    mp4::{AudioCodec, AudioTrack},
};

const FDK_LIBRARY: &str = "libfdk-aac.so.2";
const TT_MP4_RAW: c_int = 0;
const AAC_DEC_OK: c_int = 0;
const AAC_DEC_NOT_ENOUGH_BITS: c_int = 0x1002;
const AAC_PCM_MAX_OUTPUT_CHANNELS: c_int = 0x0012;
const AAC_TPDEC_CLEAR_BUFFER: c_int = 0x0603;
const AAC_MAX_CHANNELS: usize = 8;
const OUTPUT_MAX_CHANNELS: usize = 2;
const AAC_MAX_FRAME_SAMPLES: usize = 4096 * AAC_MAX_CHANNELS;
/// MPEG-4 audio object type of AAC-LC in an `AudioSpecificConfig`.
const AAC_LC: u8 = 2;
const OPUS_RATE: u32 = 48_000;
const OPUS_MAX_FRAME: usize = 5760;
const MAX_QUEUED_MILLIS: usize = 500;
const PLAYBACK_QUANTUM: usize = 1024;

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

#[repr(C)]
struct FdkStreamInfoHead {
    sample_rate: c_int,
    frame_size: c_int,
    num_channels: c_int,
}

type HandleAacDecoder = *mut c_void;

struct FdkApi {
    open: unsafe extern "C" fn(c_int, c_uint) -> HandleAacDecoder,
    close: unsafe extern "C" fn(HandleAacDecoder),
    config_raw: unsafe extern "C" fn(HandleAacDecoder, *mut *mut u8, *const c_uint) -> c_int,
    fill: unsafe extern "C" fn(HandleAacDecoder, *mut *mut u8, *const c_uint, *mut c_uint) -> c_int,
    decode_frame: unsafe extern "C" fn(HandleAacDecoder, *mut i16, c_int, c_uint) -> c_int,
    get_stream_info: unsafe extern "C" fn(HandleAacDecoder) -> *const FdkStreamInfoHead,
    set_param: unsafe extern "C" fn(HandleAacDecoder, c_int, c_int) -> c_int,
    _library: libloading::Library,
}

#[derive(Debug, Clone, thiserror::Error)]
enum FdkLoadError {
    #[error("{0}")]
    Open(String),
    #[error("{0}")]
    Symbol(String),
}

fn fdk_api() -> Result<&'static FdkApi, AudioError> {
    static API: OnceLock<Result<FdkApi, FdkLoadError>> = OnceLock::new();
    API.get_or_init(load_fdk_api)
        .as_ref()
        .map_err(|err| AudioError::AacUnavailable(err.to_string()))
}

fn load_fdk_api() -> Result<FdkApi, FdkLoadError> {
    // SAFETY: libfdk-aac has no unsafe static initialization side effects.
    let library = unsafe { libloading::Library::new(FDK_LIBRARY) }
        .map_err(|err| FdkLoadError::Open(err.to_string()))?;
    let symbol = |err: libloading::Error| FdkLoadError::Symbol(err.to_string());
    // SAFETY: symbol signatures match `fdk-aac/aacdecoder_lib.h` (ABI 2); the
    // `Library` is kept alive beside the function pointers in `FdkApi`.
    unsafe {
        Ok(FdkApi {
            open: *library.get(b"aacDecoder_Open\0").map_err(symbol)?,
            close: *library.get(b"aacDecoder_Close\0").map_err(symbol)?,
            config_raw: *library.get(b"aacDecoder_ConfigRaw\0").map_err(symbol)?,
            fill: *library.get(b"aacDecoder_Fill\0").map_err(symbol)?,
            decode_frame: *library.get(b"aacDecoder_DecodeFrame\0").map_err(symbol)?,
            get_stream_info: *library.get(b"aacDecoder_GetStreamInfo\0").map_err(symbol)?,
            set_param: *library.get(b"aacDecoder_SetParam\0").map_err(symbol)?,
            _library: library,
        })
    }
}

/// Whether `libfdk-aac.so.2` can be loaded on this machine.
pub fn aac_available() -> bool {
    fdk_api().is_ok()
}

struct AacDecoder {
    api: &'static FdkApi,
    handle: NonNull<c_void>,
    pcm_i16: Vec<i16>,
    sample_rate: u32,
    channels: usize,
}

// SAFETY: `HANDLE_AACDECODER` is owned exclusively by this struct and only accessed
// through `&mut self`.
unsafe impl Send for AacDecoder {}

impl AacDecoder {
    fn new(config: &[u8], sample_rate: u32, channels: u8) -> Result<Self, AudioError> {
        let api = fdk_api()?;
        // SAFETY: `TT_MP4_RAW` and 1 layer are valid arguments to `aacDecoder_Open`.
        let raw = unsafe { (api.open)(TT_MP4_RAW, 1) };
        let handle = NonNull::new(raw).ok_or_else(|| {
            AudioError::AacUnavailable("aacDecoder_Open returned null".to_owned())
        })?;
        let mut decoder = Self {
            api,
            handle,
            pcm_i16: vec![0i16; AAC_MAX_FRAME_SAMPLES],
            sample_rate: sample_rate.max(8_000),
            channels: usize::from(channels.clamp(1, 2)),
        };
        // Downmix multichannel streams (5.1/7.1) to stereo inside libfdk-aac so
        // output channel layout matches the stereo PipeWire sink.
        // SAFETY: handle is valid; `AAC_PCM_MAX_OUTPUT_CHANNELS` accepts `0..=8`.
        let configured = unsafe {
            (api.set_param)(
                decoder.handle.as_ptr(),
                AAC_PCM_MAX_OUTPUT_CHANNELS,
                c_int::try_from(OUTPUT_MAX_CHANNELS).unwrap_or(2),
            )
        };
        if configured != AAC_DEC_OK {
            return Err(AudioError::AacDecode(configured));
        }
        let mut conf_buf = config.to_vec();
        let mut conf_ptr = conf_buf.as_mut_ptr();
        let conf_len = u32::try_from(conf_buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `conf_ptr` points to `conf_len` readable bytes for the duration of the call.
        let status = unsafe {
            (api.config_raw)(
                decoder.handle.as_ptr(),
                &raw mut conf_ptr,
                &raw const conf_len,
            )
        };
        if status != AAC_DEC_OK {
            return Err(AudioError::AacDecode(status));
        }
        decoder.refresh_stream_info();
        Ok(decoder)
    }

    fn refresh_stream_info(&mut self) {
        // SAFETY: handle is valid; returned pointer is owned by the decoder.
        let info = unsafe { (self.api.get_stream_info)(self.handle.as_ptr()) };
        if info.is_null() {
            return;
        }
        // SAFETY: `FdkStreamInfoHead` matches the leading three `INT` fields of `CStreamInfo`.
        let head = unsafe { &*info };
        if head.sample_rate > 0 {
            self.sample_rate = head.sample_rate.cast_unsigned();
        }
        if head.num_channels > 0 {
            self.channels = (head.num_channels as usize).clamp(1, OUTPUT_MAX_CHANNELS);
        }
    }

    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AudioError> {
        if packet.is_empty() {
            return Ok(());
        }
        let mut input = packet.to_vec();
        let mut ptr = input.as_mut_ptr();
        let size = u32::try_from(input.len()).unwrap_or(u32::MAX);
        let mut valid = size;
        // SAFETY: `ptr` points to `size` bytes; `valid` starts at `size`.
        let filled = unsafe {
            (self.api.fill)(
                self.handle.as_ptr(),
                &raw mut ptr,
                &raw const size,
                &raw mut valid,
            )
        };
        if filled != AAC_DEC_OK {
            return Err(AudioError::AacDecode(filled));
        }
        // SAFETY: `pcm_i16` has room for `pcm_i16.len()` `i16` samples.
        let decoded = unsafe {
            (self.api.decode_frame)(
                self.handle.as_ptr(),
                self.pcm_i16.as_mut_ptr(),
                c_int::try_from(self.pcm_i16.len()).unwrap_or(c_int::MAX),
                0,
            )
        };
        if decoded == AAC_DEC_NOT_ENOUGH_BITS {
            return Ok(());
        }
        if decoded != AAC_DEC_OK {
            return Err(AudioError::AacDecode(decoded));
        }
        // SAFETY: handle is valid; returned pointer is owned by the decoder.
        let info = unsafe { (self.api.get_stream_info)(self.handle.as_ptr()) };
        if info.is_null() {
            return Ok(());
        }
        // SAFETY: leading three fields of `CStreamInfo`.
        let head = unsafe { &*info };
        if head.sample_rate > 0 {
            self.sample_rate = head.sample_rate.cast_unsigned();
        }
        let decoded_channels = (head.num_channels.max(1) as usize).min(AAC_MAX_CHANNELS);
        let out_channels = decoded_channels.min(OUTPUT_MAX_CHANNELS);
        self.channels = out_channels;
        let frames = (head.frame_size.max(0) as usize).min(self.pcm_i16.len() / decoded_channels);
        let pcm = &self.pcm_i16[..frames * decoded_channels];
        append_downmixed(pcm, decoded_channels, out, i16_sample);
        Ok(())
    }

    fn reset(&mut self) {
        // SAFETY: handle is valid; clears internal bitstream buffer on seek.
        unsafe {
            (self.api.set_param)(self.handle.as_ptr(), AAC_TPDEC_CLEAR_BUFFER, 1);
        }
    }
}

impl Drop for AacDecoder {
    fn drop(&mut self) {
        // SAFETY: handle was allocated by `aacDecoder_Open` and is freed once.
        unsafe { (self.api.close)(self.handle.as_ptr()) };
    }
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
                scratch.clear();
                decoder.decode(packet, scratch)?;
                append_downmixed(scratch, decoder.channels(), out, |sample| sample);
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

/// AAC-LC decodes in pure Rust when the build has it; HE-AAC, and AAC-LC
/// without it, through `libfdk-aac` and then `libavcodec`.
fn open_aac(track: &AudioTrack, config: &[u8]) -> Result<AudioDecoderInner, AudioError> {
    if config.first().map(|byte| byte >> 3) == Some(AAC_LC)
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

/// Largest gap between PipeWire `.process()` ticks before the audio clock is
/// considered stalled (for example with zero active sinks or a suspended node)
/// and video falls back to the wall clock.
const CLOCK_STALL_TIMEOUT: Duration = Duration::from_millis(300);

struct AudioBuffer {
    ring: VecDeque<f32>,
    played_frames: u64,
    /// How far playback is between the ring's first frame and its second.
    phase: f64,
    origin_nanos: u64,
}

struct SharedAudio {
    buffer: Mutex<AudioBuffer>,
    sample_rate: u32,
    channels: usize,
    epoch: Instant,
    paused: AtomicBool,
    muted: AtomicBool,
    alive: AtomicBool,
    streaming: AtomicBool,
    /// Monotonic nanoseconds since `epoch` of the latest unpaused `.process()`
    /// tick (`0` before any tick has occurred).
    last_tick_ns: AtomicU64,
    /// `f32` bits of the gain in `0.0..=1.0`.
    volume: AtomicU32,
    /// `f32` bits of the playback rate in [`crate::clock::PLAYBACK_RATES`].
    rate: AtomicU32,
}

impl SharedAudio {
    fn new(sample_rate: u32, channels: usize, paused: bool) -> Self {
        Self {
            buffer: Mutex::new(AudioBuffer {
                ring: VecDeque::new(),
                played_frames: 0,
                phase: 0.0,
                origin_nanos: 0,
            }),
            sample_rate,
            channels,
            epoch: Instant::now(),
            paused: AtomicBool::new(paused),
            muted: AtomicBool::new(false),
            alive: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            last_tick_ns: AtomicU64::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            rate: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    fn monotonic_ns(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.epoch).as_nanos())
            .unwrap_or(u64::MAX)
            .max(1)
    }

    fn is_clock_active_at(&self, now: Instant) -> bool {
        if !self.alive.load(Ordering::Acquire)
            || !self.streaming.load(Ordering::Acquire)
            || self.paused.load(Ordering::Acquire)
        {
            return false;
        }
        let last = self.last_tick_ns.load(Ordering::Acquire);
        if last == 0 {
            return false;
        }
        let current = self.monotonic_ns(now);
        let stall_ns = u64::try_from(CLOCK_STALL_TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        current.saturating_sub(last) <= stall_ns
    }

    fn max_samples(&self) -> usize {
        let max_frames = ((self.sample_rate as usize).saturating_mul(MAX_QUEUED_MILLIS) / 1000)
            .max(PLAYBACK_QUANTUM);
        max_frames.saturating_mul(self.channels)
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Acquire))
    }

    fn rate(&self) -> f32 {
        f32::from_bits(self.rate.load(Ordering::Acquire))
    }

    /// Fills `out` with whole frames, stepping through the queue `rate`
    /// frames per frame written and interpolating between neighbors.
    fn pull(&self, out: &mut [f32]) {
        if self.paused.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        self.last_tick_ns
            .store(self.monotonic_ns(Instant::now()), Ordering::Release);
        let gain = if self.muted.load(Ordering::Acquire) {
            0.0
        } else {
            self.volume()
        };
        let step = f64::from(self.rate());
        // Never block the PipeWire RT callback on the decode thread's mutex.
        let Ok(mut state) = self.buffer.try_lock() else {
            out.fill(0.0);
            return;
        };
        let channels = self.channels.max(1);
        for frame in out.chunks_mut(channels) {
            if state.ring.len() < channels {
                frame.fill(0.0);
                continue;
            }
            let weight = state.phase as f32;
            for (channel, slot) in frame.iter_mut().enumerate() {
                let current = state.ring[channel];
                let next = state
                    .ring
                    .get(channels + channel)
                    .copied()
                    .unwrap_or(current);
                *slot = (current + (next - current) * weight) * gain;
            }
            state.phase += step;
            while state.phase >= 1.0 && state.ring.len() >= channels {
                state.ring.drain(..channels);
                state.phase -= 1.0;
                state.played_frames = state.played_frames.saturating_add(1);
            }
        }
    }
}

enum Control {
    SetActive(bool),
    Stop,
}

/// PipeWire F32LE audio playback sink with sample-counted clock for A/V sync.
pub struct AudioOutput {
    shared: Arc<SharedAudio>,
    control: pipewire::channel::Sender<Control>,
    thread: Option<thread::JoinHandle<()>>,
}

impl AudioOutput {
    /// Starts a PipeWire audio playback stream for `sample_rate` Hz and `channels`.
    ///
    /// # Errors
    /// When the playback thread cannot be spawned or PipeWire cannot connect.
    pub fn start(
        media_name: &str,
        sample_rate: u32,
        channels: usize,
        start_paused: bool,
    ) -> Result<Self, AudioError> {
        let channels = channels.clamp(1, OUTPUT_MAX_CHANNELS);
        let shared = Arc::new(SharedAudio::new(
            sample_rate.max(8_000),
            channels,
            start_paused,
        ));
        let (control, receiver) = pipewire::channel::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread_shared = Arc::clone(&shared);
        let name = media_name.to_owned();
        let thread = thread::Builder::new()
            .name("video-audio".to_owned())
            .spawn(move || {
                run_pipewire(&thread_shared, receiver, &name, start_paused, &ready_tx);
                thread_shared.alive.store(false, Ordering::Release);
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shared,
                control,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(AudioError::PipeWire(pipewire::Error::CreationFailed))
            }
        }
    }

    /// Output sample rate configured on this PipeWire stream.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.shared.sample_rate
    }

    /// Output channel count configured on this PipeWire stream.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.shared.channels
    }

    /// Whether output is currently muted.
    #[must_use]
    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Acquire)
    }

    /// Whether the PipeWire playback stream is still running.
    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    /// Whether the PipeWire stream is actively streaming and advancing its
    /// sample clock (false when paused, disconnected, unlinked with zero sinks,
    /// or stalled).
    pub fn is_clock_active(&self) -> bool {
        self.shared.is_clock_active_at(Instant::now())
    }

    /// Pushes interleaved `f32` samples into the playback buffer, keeping whole
    /// multi-channel frames intact.
    pub fn push(&self, samples: &[f32]) {
        let channels = self.shared.channels.max(1);
        let cap = self.shared.max_samples();
        let mut state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let room = cap.saturating_sub(state.ring.len());
        let aligned = samples.len().min(room);
        let aligned = aligned - (aligned % channels);
        state.ring.extend(samples[..aligned].iter().copied());
    }

    /// Media duration of decoded audio currently buffered waiting to play;
    /// it plays out in this time divided by the playback rate.
    pub fn queued_duration(&self) -> Duration {
        let samples = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ring
            .len();
        frames_to_duration(
            (samples / self.shared.channels.max(1)) as u64,
            self.shared.sample_rate,
        )
    }

    /// Resets queued audio and sets the master clock origin after a seek.
    pub fn reset(&self, position: Duration) {
        let mut state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.ring.clear();
        state.played_frames = 0;
        state.phase = 0.0;
        state.origin_nanos = u64::try_from(position.as_nanos()).unwrap_or(u64::MAX);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        let _ = self.control.send(Control::SetActive(!paused));
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Release);
    }

    /// Sets the gain, `0.0` silent to `1.0` full, clamped to that range with
    /// NaN read as silence; muting stays separate and keeps the volume.
    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_nan() {
            0.0
        } else {
            volume.clamp(0.0, 1.0)
        };
        self.shared
            .volume
            .store(volume.to_bits(), Ordering::Release);
    }

    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }

    /// Sets the playback rate, clamped to [`crate::clock::PLAYBACK_RATES`]:
    /// queued samples are resampled so the media clock in
    /// [`Self::position`] advances `rate` times as fast as the wall clock.
    pub fn set_rate(&self, rate: f32) {
        self.shared
            .rate
            .store(clamp_rate(rate).to_bits(), Ordering::Release);
    }

    pub fn rate(&self) -> f32 {
        self.shared.rate()
    }

    /// Current media position measured by samples consumed by PipeWire.
    pub fn position(&self) -> Duration {
        let state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let origin = Duration::from_nanos(state.origin_nanos);
        let played = frames_to_duration(state.played_frames, self.shared.sample_rate);
        let between = Duration::from_secs_f64(state.phase / f64::from(self.shared.sample_rate));
        origin.saturating_add(played).saturating_add(between)
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn frames_to_duration(frames: u64, sample_rate: u32) -> Duration {
    let nanos = (u128::from(frames) * 1_000_000_000) / u128::from(sample_rate.max(1));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

fn channel_positions(channels: usize) -> &'static [u32] {
    if channels == 1 {
        &[spa_sys::SPA_AUDIO_CHANNEL_MONO]
    } else {
        &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR]
    }
}

fn run_pipewire(
    shared: &Arc<SharedAudio>,
    receiver: pipewire::channel::Receiver<Control>,
    media_name: &str,
    start_paused: bool,
    ready: &mpsc::SyncSender<Result<(), AudioError>>,
) {
    let connected = setup_pipewire(shared, media_name, start_paused);
    let (main_loop, stream, _core_listener, _stream_listener) = match connected {
        Ok(parts) => {
            shared.alive.store(true, Ordering::Release);
            let _ = ready.send(Ok(()));
            parts
        }
        Err(error) => {
            tracing::warn!("audio playback unavailable: {error}");
            let _ = ready.send(Err(error));
            return;
        }
    };
    let loop_ref = main_loop.clone();
    let stream_ref = stream.clone();
    let _receiver = receiver.attach(main_loop.loop_(), move |message| match message {
        Control::SetActive(active) => {
            let _ = stream_ref.set_active(active);
        }
        Control::Stop => loop_ref.quit(),
    });
    main_loop.run();
    shared.streaming.store(false, Ordering::Release);
}

type PipewireSetup = (
    MainLoopRc,
    StreamRc,
    pipewire::core::Listener,
    pipewire::stream::StreamListener<()>,
);

fn setup_pipewire(
    shared: &Arc<SharedAudio>,
    media_name: &str,
    start_paused: bool,
) -> Result<PipewireSetup, AudioError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let core_loop = main_loop.clone();
    let core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            if id == PW_ID_CORE {
                tracing::warn!("PipeWire core error {res}: {message}");
                core_loop.quit();
            }
        })
        .register();
    let latency = format!("{PLAYBACK_QUANTUM}/{}", shared.sample_rate);
    let stream = StreamRc::new(
        core,
        "meridian-media",
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Playback",
            *keys::MEDIA_ROLE => "Movie",
            *keys::MEDIA_NAME => media_name,
            *keys::NODE_LATENCY => latency.as_str(),
        },
    )?;
    let channels = shared.channels;
    let stride = i32::try_from(channels * size_of::<f32>()).unwrap_or(8);
    let mut scratch = vec![0.0f32; PLAYBACK_QUANTUM * 4 * channels];
    let pulled = Arc::clone(shared);
    let state_shared = Arc::clone(shared);
    let state_loop = main_loop.clone();
    let listener = stream
        .add_local_listener()
        .state_changed(move |_stream, (), _old, new| {
            state_shared
                .streaming
                .store(matches!(new, StreamState::Streaming), Ordering::Release);
            if let StreamState::Error(reason) = new {
                tracing::warn!("PipeWire audio stream error: {reason}");
                state_loop.quit();
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let stride_usize = stride.cast_unsigned() as usize;
            let requested = match buffer.requested() {
                0 => PLAYBACK_QUANTUM,
                count => usize::try_from(count).unwrap_or(PLAYBACK_QUANTUM),
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let Some(bytes) = data.data() else {
                return;
            };
            let frames = (bytes.len() / stride_usize)
                .min(requested)
                .min(PLAYBACK_QUANTUM * 4);
            let samples = &mut scratch[..frames * channels];
            pulled.pull(samples);
            for (dst, sample) in bytes
                .as_chunks_mut::<{ size_of::<f32>() }>()
                .0
                .iter_mut()
                .zip(samples.iter())
            {
                dst.copy_from_slice(&sample.to_le_bytes());
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride;
            *chunk.size_mut() = (frames * stride_usize) as u32;
        })
        .register()?;
    let format = meridian_pipewire::f32_format(shared.sample_rate, channel_positions(channels));
    let pod = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    let mut flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS;
    if start_paused {
        flags |= StreamFlags::INACTIVE;
    }
    stream.connect(Direction::Output, None, flags, &mut [pod])?;
    Ok((main_loop, stream, core_listener, listener))
}

#[cfg(test)]
mod tests;
