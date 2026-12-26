#![expect(
    unsafe_code,
    reason = "libfdk-aac is loaded dynamically from the system's shared library"
)]

use std::{
    ffi::{c_int, c_uint, c_void},
    ptr::NonNull,
    sync::OnceLock,
};

use super::{AudioError, FDK_LIBRARY, OUTPUT_MAX_CHANNELS, append_downmixed, i16_sample};

const TT_MP4_RAW: c_int = 0;
const AAC_DEC_OK: c_int = 0;
const AAC_DEC_NOT_ENOUGH_BITS: c_int = 0x1002;
const AAC_PCM_MAX_OUTPUT_CHANNELS: c_int = 0x0012;
const AAC_TPDEC_CLEAR_BUFFER: c_int = 0x0603;
const AAC_MAX_CHANNELS: usize = 8;
const AAC_MAX_FRAME_SAMPLES: usize = 4096 * AAC_MAX_CHANNELS;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;
// Cap Fill + DecodeFrame iterations per packet so malformed input cannot spin.
const MAX_DECODE_ITERATIONS: usize = 32;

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

pub(super) struct AacDecoder {
    api: &'static FdkApi,
    handle: NonNull<c_void>,
    pcm_i16: Vec<i16>,
    pub(super) sample_rate: u32,
    pub(super) channels: usize,
}

// SAFETY: `HANDLE_AACDECODER` is owned exclusively by this struct and only accessed
// through `&mut self`.
unsafe impl Send for AacDecoder {}

pub(super) fn validated_stream_info(
    sample_rate: c_int,
    frame_size: c_int,
    num_channels: c_int,
    pcm_len: usize,
) -> Option<(Option<u32>, usize, usize)> {
    if num_channels <= 0 || frame_size <= 0 {
        return None;
    }
    let rate = (sample_rate > 0).then(|| {
        sample_rate
            .cast_unsigned()
            .clamp(MIN_SAMPLE_RATE, MAX_SAMPLE_RATE)
    });
    let decoded_channels = (num_channels as usize).min(AAC_MAX_CHANNELS);
    let frames = (frame_size as usize).min(pcm_len / decoded_channels);
    (frames > 0).then_some((rate, decoded_channels, frames))
}

impl AacDecoder {
    pub(super) fn new(config: &[u8], sample_rate: u32, channels: u8) -> Result<Self, AudioError> {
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
            self.sample_rate = head
                .sample_rate
                .cast_unsigned()
                .clamp(MIN_SAMPLE_RATE, MAX_SAMPLE_RATE);
        }
        if head.num_channels > 0 {
            self.channels = (head.num_channels as usize).clamp(1, OUTPUT_MAX_CHANNELS);
        }
    }

    fn append_decoded_frame(&mut self, out: &mut Vec<f32>) {
        // SAFETY: handle is valid; returned pointer is owned by the decoder.
        let info = unsafe { (self.api.get_stream_info)(self.handle.as_ptr()) };
        if info.is_null() {
            return;
        }
        // SAFETY: leading three fields of `CStreamInfo`.
        let head = unsafe { &*info };
        let Some((rate, decoded_channels, frames)) = validated_stream_info(
            head.sample_rate,
            head.frame_size,
            head.num_channels,
            self.pcm_i16.len(),
        ) else {
            return;
        };
        if let Some(rate) = rate {
            self.sample_rate = rate;
        }
        self.channels = decoded_channels.min(OUTPUT_MAX_CHANNELS);
        let pcm = &self.pcm_i16[..frames * decoded_channels];
        append_downmixed(pcm, decoded_channels, out, i16_sample);
    }

    pub(super) fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AudioError> {
        if packet.is_empty() {
            return Ok(());
        }
        let mut input = packet.to_vec();
        let mut ptr = input.as_mut_ptr();
        let size = u32::try_from(input.len()).unwrap_or(u32::MAX);
        let mut valid = size;
        for _ in 0..MAX_DECODE_ITERATIONS {
            let before = valid;
            if valid > 0 {
                // SAFETY: `ptr` points to `size` bytes; `valid <= size`.
                let filled = unsafe {
                    (self.api.fill)(
                        self.handle.as_ptr(),
                        &raw mut ptr,
                        &raw const size,
                        &raw mut valid,
                    )
                };
                if filled != AAC_DEC_OK {
                    self.reset();
                    return Err(AudioError::AacDecode(filled));
                }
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
                if valid == 0 || valid == before {
                    break;
                }
                continue;
            }
            if decoded != AAC_DEC_OK {
                self.reset();
                return Err(AudioError::AacDecode(decoded));
            }
            self.append_decoded_frame(out);
        }
        Ok(())
    }

    pub(super) fn reset(&mut self) {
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
