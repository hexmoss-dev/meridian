//! Audio decoding through `libavcodec`, for HE-AAC without `libfdk-aac` and
//! for codecs no pure-Rust backend in the build decodes (AC-3, E-AC-3).

use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr,
};

use super::{
    AV_NOPTS_VALUE, Api, AvBufferRefHead, AvChannelLayout, AvCodecParametersHead, AvcodecError,
    FrameFields, SendStatus, Session, load_symbol,
};

/// `AV_INPUT_BUFFER_PADDING_SIZE` since `libavcodec` 58: bytes past the end
/// of `extradata` that decoders may read.
const INPUT_PADDING: usize = 64;
/// Largest codec configuration copied into `extradata` (1 MiB, the Matroska
/// `CodecPrivate` bound).
const MAX_EXTRADATA_BYTES: usize = 1 << 20;
/// Most channels `libavcodec` decodes into one frame.
const MAX_CHANNELS: usize = 64;
/// Most samples per channel in one decoded frame (a FLAC block is at most 65535).
const MAX_FRAME_SAMPLES: usize = 1 << 16;

/// Entry points the audio decoder needs beyond the shared decoder API; they
/// exist from `libavutil` 57.24 (`av_opt_get_chlayout`) on.
pub(super) struct AudioApi {
    parameters_alloc: unsafe extern "C" fn() -> *mut AvCodecParametersHead,
    parameters_free: unsafe extern "C" fn(*mut *mut AvCodecParametersHead),
    parameters_from_context:
        unsafe extern "C" fn(*mut AvCodecParametersHead, *const c_void) -> c_int,
    parameters_to_context: unsafe extern "C" fn(*mut c_void, *const AvCodecParametersHead) -> c_int,
    mallocz: unsafe extern "C" fn(usize) -> *mut c_void,
    opt_get_int: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut i64) -> c_int,
    opt_get_chlayout:
        unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut AvChannelLayout) -> c_int,
    channel_layout_uninit: unsafe extern "C" fn(*mut AvChannelLayout),
    frame_get_plane_buffer: unsafe extern "C" fn(*const c_void, c_int) -> *const AvBufferRefHead,
}

impl AudioApi {
    pub(super) fn load(lib: &libloading::Library) -> Result<Self, AvcodecError> {
        Ok(Self {
            parameters_alloc: load_symbol(lib, b"avcodec_parameters_alloc\0")?,
            parameters_free: load_symbol(lib, b"avcodec_parameters_free\0")?,
            parameters_from_context: load_symbol(lib, b"avcodec_parameters_from_context\0")?,
            parameters_to_context: load_symbol(lib, b"avcodec_parameters_to_context\0")?,
            mallocz: load_symbol(lib, b"av_mallocz\0")?,
            opt_get_int: load_symbol(lib, b"av_opt_get_int\0")?,
            opt_get_chlayout: load_symbol(lib, b"av_opt_get_chlayout\0")?,
            channel_layout_uninit: load_symbol(lib, b"av_channel_layout_uninit\0")?,
            frame_get_plane_buffer: load_symbol(lib, b"av_frame_get_plane_buffer\0")?,
        })
    }

    /// Copies `extradata` into the unopened context `ctx` through
    /// `AVCodecParameters`, whose leading fields are ABI-stable where the
    /// context's are not.
    fn set_extradata(&self, ctx: *mut c_void, extradata: &[u8]) -> Result<(), AvcodecError> {
        if extradata.len() > MAX_EXTRADATA_BYTES {
            return Err(AvcodecError::Call {
                what: "codec configuration too large",
                code: -libc::EINVAL,
            });
        }
        let size = c_int::try_from(extradata.len()).map_err(|_| AvcodecError::Call {
            what: "codec configuration length overflow",
            code: -libc::EINVAL,
        })?;
        // SAFETY: allocates default codec parameters, freed below.
        let mut parameters = unsafe { (self.parameters_alloc)() };
        if parameters.is_null() {
            return Err(AvcodecError::Call {
                what: "avcodec_parameters_alloc",
                code: -libc::ENOMEM,
            });
        }
        // SAFETY: `parameters` is valid; `ctx` is an allocated, unopened context;
        // the copied `extradata` buffer is owned by `parameters` once assigned
        // and freed by `avcodec_parameters_free`.
        let status = unsafe {
            let mut status = (self.parameters_from_context)(parameters, ctx);
            if status >= 0 {
                let buffer = (self.mallocz)(extradata.len() + INPUT_PADDING).cast::<u8>();
                if buffer.is_null() {
                    status = -libc::ENOMEM;
                } else {
                    ptr::copy_nonoverlapping(extradata.as_ptr(), buffer, extradata.len());
                    (*parameters).extradata = buffer;
                    (*parameters).extradata_size = size;
                    status = (self.parameters_to_context)(ctx, parameters);
                }
            }
            (self.parameters_free)(&raw mut parameters);
            status
        };
        if status < 0 {
            return Err(AvcodecError::Call {
                what: "avcodec_parameters_to_context",
                code: status,
            });
        }
        Ok(())
    }

    /// The context's current sample rate and channel count, zero while the
    /// decoder has not learned them yet.
    fn format(&self, ctx: *mut c_void) -> Result<(u32, usize), AvcodecError> {
        let mut rate = 0i64;
        let mut layout = AvChannelLayout {
            order: 0,
            nb_channels: 0,
            mask: 0,
            opaque: ptr::null_mut(),
        };
        // SAFETY: `ctx` is an `AVCodecContext`, an AVOptions-enabled struct with
        // the "ar" and "ch_layout" options; `layout` is uninitialized on entry
        // and released with `av_channel_layout_uninit`.
        let (rate_status, layout_status) = unsafe {
            let rate_status = (self.opt_get_int)(ctx, c"ar".as_ptr(), 0, &raw mut rate);
            let layout_status =
                (self.opt_get_chlayout)(ctx, c"ch_layout".as_ptr(), 0, &raw mut layout);
            (rate_status, layout_status)
        };
        let channels = layout.nb_channels;
        if layout_status >= 0 {
            // SAFETY: `layout` was filled by `av_opt_get_chlayout`.
            unsafe { (self.channel_layout_uninit)(&raw mut layout) };
        }
        if rate_status < 0 || layout_status < 0 {
            return Err(AvcodecError::Call {
                what: "av_opt_get",
                code: rate_status.min(layout_status),
            });
        }
        let rate = u32::try_from(rate).map_err(|_| AvcodecError::UnsupportedFrame(-1))?;
        let channels = usize::try_from(channels)
            .ok()
            .filter(|&count| count <= MAX_CHANNELS)
            .ok_or(AvcodecError::UnsupportedFrame(channels))?;
        Ok((rate, channels))
    }

    fn plane_buffer(&self, frame: *const c_void, plane: usize) -> Option<(*const u8, usize)> {
        let plane = c_int::try_from(plane).ok()?;
        // SAFETY: `frame` is a valid decoded `AVFrame`; `av_frame_get_plane_buffer`
        // checks `plane` against the frame's own channel count before indexing
        // `extended_data` and returns NULL when out of range.
        let buf = unsafe { (self.frame_get_plane_buffer)(frame, plane) };
        if buf.is_null() {
            return None;
        }
        // SAFETY: `buf` is a non-null `AVBufferRef` owned by `frame` until unref,
        // and `AudioApi` requires `libavutil` >= 57.24 where `size` is `size_t`.
        let (data, size) = unsafe { ((*buf).data.cast_const(), (*buf).size) };
        (!data.is_null()).then_some((data, size))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleKind {
    U8,
    S16,
    S32,
    F32,
    F64,
    S64,
}

impl SampleKind {
    /// `AVSampleFormat` values, fixed in `libavutil`'s ABI, with whether the
    /// format keeps each channel in a plane of its own.
    fn from_format(format: c_int) -> Option<(Self, bool)> {
        let kind = match format {
            0 | 5 => Self::U8,
            1 | 6 => Self::S16,
            2 | 7 => Self::S32,
            3 | 8 => Self::F32,
            4 | 9 => Self::F64,
            10 | 11 => Self::S64,
            _ => return None,
        };
        Some((kind, matches!(format, 5..=9 | 11)))
    }

    fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::S16 => 2,
            Self::S32 | Self::F32 => 4,
            Self::F64 | Self::S64 => 8,
        }
    }

    /// Reads sample `index` of a plane as `f32` in `-1.0..=1.0`.
    ///
    /// # Safety
    /// `plane` must point to at least `index + 1` samples of this kind.
    #[expect(
        clippy::cast_ptr_alignment,
        reason = "samples are read with read_unaligned"
    )]
    unsafe fn read(self, plane: *const u8, index: usize) -> f32 {
        // SAFETY: the caller guarantees `index` lies inside the plane.
        unsafe {
            match self {
                Self::U8 => (f32::from(*plane.add(index)) - 128.0) / 128.0,
                Self::S16 => f32::from(plane.cast::<i16>().add(index).read_unaligned()) / 32768.0,
                Self::S32 => {
                    plane.cast::<i32>().add(index).read_unaligned() as f32 / 2_147_483_648.0
                }
                Self::F32 => plane.cast::<f32>().add(index).read_unaligned(),
                Self::F64 => plane.cast::<f64>().add(index).read_unaligned() as f32,
                Self::S64 => {
                    plane.cast::<i64>().add(index).read_unaligned() as f32
                        / 9_223_372_036_854_775_808.0
                }
            }
        }
    }
}

/// An audio decoder from runtime-loaded `libavcodec`, producing interleaved
/// `f32` samples in the stream's own channel count.
pub struct AvcodecAudio {
    session: Session,
    audio: &'static AudioApi,
    sample_rate: u32,
    channels: usize,
}

impl AvcodecAudio {
    /// Opens the native decoder `name` (`"aac"`, `"ac3"`, ...) configured by
    /// `extradata`, which may be empty for self-describing streams. The
    /// container's `sample_rate` and `channels` stand until the decoder reads
    /// its own from the configuration or the first frame.
    pub(crate) fn new(
        name: &CStr,
        extradata: &[u8],
        sample_rate: u32,
        channels: usize,
    ) -> Result<Self, AvcodecError> {
        let api: &'static Api = super::load_api()?;
        let audio = api.audio.as_ref().map_err(Clone::clone)?;
        let session = Session::open(name, |_, ctx| {
            if extradata.is_empty() {
                Ok(())
            } else {
                audio.set_extradata(ctx, extradata)
            }
        })?;
        let (opened_rate, opened_channels) = audio.format(session.ctx)?;
        Ok(Self {
            session,
            audio,
            sample_rate: if opened_rate == 0 {
                sample_rate
            } else {
                opened_rate
            },
            channels: if opened_channels == 0 {
                channels
            } else {
                opened_channels
            },
        })
    }

    /// Opens the decoder for `codec_id` configured from a demuxer's `AVCodecParameters`.
    ///
    /// # Safety
    /// `codecpar` must point to a valid `AVCodecParameters` matching `avcodec_major`.
    pub(crate) unsafe fn open_from_parameters(
        codec_id: c_int,
        codecpar: *const c_void,
        avcodec_major: u32,
        sample_rate: u32,
        channels: usize,
    ) -> Result<Self, AvcodecError> {
        let api: &'static Api = super::load_api()?;
        let audio = api.audio.as_ref().map_err(Clone::clone)?;
        // SAFETY: upheld by caller.
        let session = unsafe { Session::open_from_parameters(codec_id, codecpar, avcodec_major)? };
        let (opened_rate, opened_channels) = audio.format(session.ctx)?;
        Ok(Self {
            session,
            audio,
            sample_rate: if opened_rate == 0 {
                sample_rate
            } else {
                opened_rate
            },
            channels: if opened_channels == 0 {
                channels
            } else {
                opened_channels
            },
        })
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    /// Decodes one packet, appending interleaved samples to `out`.
    pub(crate) fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), AvcodecError> {
        if self.session.send(AV_NOPTS_VALUE, packet)? == SendStatus::Full {
            self.drain(out)?;
            if self.session.send(AV_NOPTS_VALUE, packet)? == SendStatus::Full {
                return Err(AvcodecError::Call {
                    what: "avcodec_send_packet",
                    code: -libc::EAGAIN,
                });
            }
        }
        self.drain(out)
    }

    /// Clears decoder history after a seek.
    pub(crate) fn reset(&mut self) {
        self.session.flush();
    }

    fn drain(&mut self, out: &mut Vec<f32>) -> Result<(), AvcodecError> {
        while self.session.receive()? {
            let appended = self.append_frame(out);
            self.session.unref_frame();
            appended?;
        }
        Ok(())
    }

    fn append_frame(&mut self, out: &mut Vec<f32>) -> Result<(), AvcodecError> {
        let (sample_rate, ctx_channels) = self.audio.format(self.session.ctx)?;
        if sample_rate == 0 && self.sample_rate == 0 {
            return Err(AvcodecError::UnsupportedFrame(0));
        }
        if sample_rate > 0 {
            self.sample_rate = sample_rate;
        }
        let fields = self.session.frame_fields();
        if fields.nb_samples == 0 {
            return Ok(());
        }
        let frame_ptr = self.session.frame.cast_const();
        let validated = validate_audio_frame(&fields, ctx_channels, |plane| {
            self.audio.plane_buffer(frame_ptr, plane)
        })?;
        self.channels = validated.channels;
        out.reserve(validated.frames * validated.channels);
        for frame in 0..validated.frames {
            for channel in 0..validated.channels {
                let (plane, index) = if validated.planar {
                    (validated.planes[channel], frame)
                } else {
                    (validated.planes[0], frame * validated.channels + channel)
                };
                // SAFETY: `validate_audio_frame` verified both `linesize[0]` and the
                // backing `AVBufferRef` cover every indexed sample until unref.
                out.push(unsafe { validated.kind.read(plane, index) });
            }
        }
        Ok(())
    }
}

struct ValidatedAudioFrame {
    kind: SampleKind,
    planar: bool,
    channels: usize,
    frames: usize,
    planes: Vec<*const u8>,
}

fn plane_within_buffer(
    plane_ptr: *const u8,
    required_bytes: usize,
    buf_data: *const u8,
    buf_size: usize,
) -> bool {
    let ptr = plane_ptr as usize;
    let start = buf_data as usize;
    let Some(end) = start.checked_add(buf_size) else {
        return false;
    };
    let Some(needed_end) = ptr.checked_add(required_bytes) else {
        return false;
    };
    ptr >= start && needed_end <= end
}

fn resolve_frame_channels(
    planar: bool,
    ctx_channels: usize,
    plane_buffer: &impl Fn(usize) -> Option<(*const u8, usize)>,
) -> Option<usize> {
    if !planar {
        return (1..=MAX_CHANNELS)
            .contains(&ctx_channels)
            .then_some(ctx_channels);
    }
    let count = (0..=MAX_CHANNELS)
        .take_while(|&plane| plane_buffer(plane).is_some())
        .count();
    (1..=MAX_CHANNELS).contains(&count).then_some(count)
}

fn collect_validated_planes(
    fields: &FrameFields,
    plane_count: usize,
    required_bytes: usize,
    plane_buffer: &impl Fn(usize) -> Option<(*const u8, usize)>,
) -> Result<Vec<*const u8>, AvcodecError> {
    if fields.extended_data.is_null() {
        return Err(AvcodecError::UnsupportedFrame(fields.format));
    }
    // `AVFrame.data` holds 8 inline pointers; >8 planar channels require a
    // separate heap allocation in `extended_data`.
    if plane_count > fields.data.len() && fields.extended_data.cast_const() == fields.data_ptr {
        return Err(AvcodecError::UnsupportedFrame(fields.format));
    }
    let mut planes = Vec::with_capacity(plane_count);
    for plane in 0..plane_count {
        let (buf_data, buf_size) =
            plane_buffer(plane).ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
        // SAFETY: `plane_buffer(plane)` succeeded via `av_frame_get_plane_buffer`,
        // proving `plane` is within the frame's own channel count and `extended_data`.
        let ptr = unsafe { (*fields.extended_data.add(plane)).cast_const() };
        if ptr.is_null() || !plane_within_buffer(ptr, required_bytes, buf_data, buf_size) {
            return Err(AvcodecError::UnsupportedFrame(fields.format));
        }
        planes.push(ptr);
    }
    Ok(planes)
}

fn validate_audio_frame(
    fields: &FrameFields,
    ctx_channels: usize,
    plane_buffer: impl Fn(usize) -> Option<(*const u8, usize)>,
) -> Result<ValidatedAudioFrame, AvcodecError> {
    let (kind, planar) = SampleKind::from_format(fields.format)
        .ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
    let frames = usize::try_from(fields.nb_samples)
        .ok()
        .filter(|&count| count <= MAX_FRAME_SAMPLES)
        .ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
    let channels = resolve_frame_channels(planar, ctx_channels, &plane_buffer)
        .ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
    let plane_count = if planar { channels } else { 1 };
    let per_plane_samples = if planar {
        frames
    } else {
        frames
            .checked_mul(channels)
            .ok_or(AvcodecError::UnsupportedFrame(fields.format))?
    };
    let required_bytes = per_plane_samples
        .checked_mul(kind.bytes())
        .ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
    let linesize = usize::try_from(fields.linesize[0])
        .ok()
        .ok_or(AvcodecError::UnsupportedFrame(fields.format))?;
    if linesize < required_bytes {
        return Err(AvcodecError::UnsupportedFrame(fields.format));
    }
    let planes = collect_validated_planes(fields, plane_count, required_bytes, &plane_buffer)?;
    Ok(ValidatedAudioFrame {
        kind,
        planar,
        channels,
        frames,
        planes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_formats_map_to_kinds_and_planarity() {
        assert_eq!(SampleKind::from_format(1), Some((SampleKind::S16, false)));
        assert_eq!(SampleKind::from_format(8), Some((SampleKind::F32, true)));
        assert_eq!(SampleKind::from_format(11), Some((SampleKind::S64, true)));
        assert_eq!(SampleKind::from_format(12), None);
        assert_eq!(SampleKind::from_format(-1), None);

        let pcm = [i16::MIN, 0, 16384];
        // SAFETY: `pcm` holds three samples.
        let read = |index| unsafe { SampleKind::S16.read(pcm.as_ptr().cast(), index) };
        assert_eq!(
            [read(0), read(1), read(2)].map(f32::to_bits),
            [-1.0f32, 0.0, 0.5].map(f32::to_bits)
        );
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn parameter_and_layout_heads_match_64bit_linux_abi() {
        assert_eq!(std::mem::offset_of!(AvCodecParametersHead, codec_tag), 8);
        assert_eq!(std::mem::offset_of!(AvCodecParametersHead, extradata), 16);
        assert_eq!(
            std::mem::offset_of!(AvCodecParametersHead, extradata_size),
            24
        );
        assert_eq!(std::mem::size_of::<AvChannelLayout>(), 24);
        assert_eq!(std::mem::offset_of!(AvBufferRefHead, data), 8);
        assert_eq!(std::mem::offset_of!(AvBufferRefHead, size), 16);
        assert_eq!(std::mem::size_of::<AvBufferRefHead>(), 24);
    }

    #[test]
    fn validate_audio_frame_uses_frame_plane_count_and_checks_buffer_bounds() {
        let mut storage = [0u8; 64];
        let mut heap_planes = [storage.as_mut_ptr(); 9];
        let mut inline_data = [ptr::null_mut::<u8>(); 8];
        inline_data[0] = storage.as_mut_ptr();
        inline_data[1] = storage.as_mut_ptr();
        let data_ptr = inline_data.as_ptr();

        // Mid-stream planar channel count increase: AVCodecContext reports 10
        // channels while the buffered AVFrame has only 9 heap-allocated planes.
        let planar_frame = FrameFields {
            data: inline_data,
            data_ptr,
            linesize: [16, 0, 0, 0, 0, 0, 0, 0],
            extended_data: heap_planes.as_mut_ptr(),
            width: 0,
            height: 0,
            nb_samples: 4,
            format: 8, // FLTP
            pts: 0,
        };
        let validated = validate_audio_frame(&planar_frame, 10, |plane| {
            (plane < heap_planes.len()).then_some((storage.as_ptr(), storage.len()))
        })
        .expect("uses the frame's own 9 planes instead of reading plane 9 OOB");
        assert_eq!(validated.channels, 9);
        assert_eq!(validated.planes.len(), 9);

        // Inline 8-slot AVFrame.data must still be rejected for >8 planar channels.
        let bad_inline = FrameFields {
            extended_data: inline_data.as_mut_ptr(),
            ..planar_frame
        };
        assert!(
            validate_audio_frame(&bad_inline, 10, |plane| {
                (plane < 9).then_some((storage.as_ptr(), storage.len()))
            })
            .is_err()
        );

        // Interleaved S16: linesize and AVBufferRef must cover frames * channels * 2.
        let interleaved = FrameFields {
            data: inline_data,
            data_ptr,
            linesize: [32, 0, 0, 0, 0, 0, 0, 0],
            extended_data: inline_data.as_mut_ptr(),
            width: 0,
            height: 0,
            nb_samples: 8,
            format: 1, // S16
            pts: 0,
        };
        assert!(
            validate_audio_frame(&interleaved, 2, |plane| {
                (plane == 0).then_some((storage.as_ptr(), 32))
            })
            .is_ok()
        );
        // Context grew to 4 channels (64 bytes needed) while frame buffer has 32 bytes.
        assert!(
            validate_audio_frame(&interleaved, 4, |plane| {
                (plane == 0).then_some((storage.as_ptr(), 32))
            })
            .is_err()
        );
        // Short linesize rejected even when backing buffer is large.
        let short_linesize = FrameFields {
            linesize: [16, 0, 0, 0, 0, 0, 0, 0],
            ..interleaved
        };
        assert!(
            validate_audio_frame(&short_linesize, 2, |plane| {
                (plane == 0).then_some((storage.as_ptr(), 64))
            })
            .is_err()
        );
    }

    #[test]
    fn validate_audio_frame_rejects_short_linesize_and_inline_over_eight_planes() {
        let mut storage = [0u8; 64];
        let mut data = [ptr::null_mut::<u8>(); 8];
        data[0] = storage.as_mut_ptr();
        data[1] = storage.as_mut_ptr();
        let data_ptr = data.as_ptr();
        let extended_data = data.as_mut_ptr();
        let make = |format, nb_samples, linesize0| FrameFields {
            data,
            data_ptr,
            linesize: [linesize0, 0, 0, 0, 0, 0, 0, 0],
            extended_data,
            width: 0,
            height: 0,
            nb_samples,
            format,
            pts: 0,
        };

        // Interleaved S16 (format 1), 8 frames * 2 channels * 2 bytes = 32 bytes required.
        let one_buf = |plane| (plane == 0).then_some((storage.as_ptr(), storage.len()));
        assert!(validate_audio_frame(&make(1, 8, 32), 2, one_buf).is_ok());
        assert!(validate_audio_frame(&make(1, 8, 16), 2, one_buf).is_err());
        assert!(validate_audio_frame(&make(1, 8, -4), 2, one_buf).is_err());

        // Planar F32 (format 8): 10 channels cannot point into 8-slot inline AVFrame.data.
        assert!(
            validate_audio_frame(&make(8, 4, 16), 10, |plane| {
                (plane < 10).then_some((storage.as_ptr(), storage.len()))
            })
            .is_err()
        );
        // Planar F32: 4 channels with only 2 non-null planes must be rejected.
        assert!(
            validate_audio_frame(&make(8, 4, 16), 4, |plane| {
                (plane < 4).then_some((storage.as_ptr(), storage.len()))
            })
            .is_err()
        );
    }

    #[test]
    fn decodes_configured_aac_when_the_system_has_libavcodec() {
        // AudioSpecificConfig of AAC-LC, 44.1 kHz, mono.
        let Ok(mut decoder) = AvcodecAudio::new(c"aac", &[0x12, 0x08], 48_000, 2) else {
            return;
        };
        // A single channel element with no spectral data: one frame of silence.
        let silent_frame = [0x01, 0x40, 0x20, 0x07];
        let mut pcm = Vec::new();
        for _ in 0..3 {
            decoder
                .decode(&silent_frame, &mut pcm)
                .expect("AAC frame decodes");
        }
        assert_eq!((decoder.sample_rate(), decoder.channels()), (44_100, 1));
        assert_eq!(pcm.len() % 1024, 0);
        assert!(pcm.len() >= 1024 * 2, "decoded {} samples", pcm.len());
        assert!(pcm.iter().all(|sample| sample.abs() < 1e-3));
    }
}
