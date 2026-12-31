//! Runtime-loaded `libavformat` fallback demuxer over a custom `AVIOContext`
//! wrapping any seekable Rust reader (`File`, `HttpReader`, or in-memory
//! buffers), with zero link-time `FFmpeg` dependency and explicit ABI gating.

#![expect(
    unsafe_code,
    reason = "libavformat is loaded dynamically through its C ABI via libloading"
)]

mod ffi;

use std::{
    ffi::{c_int, c_void},
    io::{Read, Seek, SeekFrom},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    time::Duration,
};

#[cfg(feature = "audio")]
use crate::avcodec::AvcodecAudio;
#[cfg(feature = "video")]
use crate::avcodec::AvcodecVideo;
use crate::{
    avcodec::{AvCodecParametersHead, AvcodecError},
    mp4::{Orientation, length_prefixed_to_annex_b, parse_avcc, parse_hvcc},
    nal::{Codec, annex_b_is_8bit_420},
};

use self::ffi::{
    AV_DISPOSITION_ATTACHED_PIC, AV_NOPTS_VALUE, AV_PKT_FLAG_KEY, AV_TIME_BASE, AVERROR_EOF,
    AVIO_BUFFER_BYTES, AVMEDIA_TYPE_AUDIO, AVMEDIA_TYPE_VIDEO, AVSEEK_FLAG_BACKWARD, AVSEEK_FORCE,
    AVSEEK_SIZE, Api, AvFormatContextHead, AvIoContextHead, AvPacketHead, AvRational,
    MAX_PACKET_BYTES, MAX_STREAMS, StreamFields, load_api,
};
#[cfg(test)]
use self::ffi::{
    AvCodecParametersSideDataHead, AvDictionaryEntry, AvOptionHead, AvPacketSideData, AvStreamHead,
    LIBRARIES, format_layout_for_abi, normalize_audio_params,
};

#[derive(Debug, Clone, thiserror::Error)]
pub enum AvformatError {
    #[error("libavformat is unavailable: {0}")]
    Unavailable(String),
    #[error("libavformat {what} failed (code {code})")]
    Call { what: &'static str, code: c_int },
    #[error("container has no playable video stream")]
    NoVideoTrack,
    #[error("container has no playable audio stream")]
    NoAudioTrack,
    #[error("container has no audio track {0}")]
    InvalidTrack(usize),
    #[error("container I/O error: {0}")]
    Io(String),
    #[error("invalid container packet: {0}")]
    InvalidPacket(&'static str),
}

/// Whether runtime-loaded `libavformat` is available with a verified ABI.
#[must_use]
pub fn available() -> bool {
    load_api().is_ok()
}

struct IoBridge<R> {
    reader: R,
    len: Option<i64>,
}

unsafe extern "C" fn io_read_packet<R: Read + Seek>(
    opaque: *mut c_void,
    buf: *mut u8,
    buf_size: c_int,
) -> c_int {
    if opaque.is_null() || buf.is_null() || buf_size <= 0 {
        return -libc::EINVAL;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opaque` points to a live `IoBridge<R>` owned by `AvformatDemuxer`,
        // and FFmpeg only calls this callback while a `&mut self` method is active.
        let bridge = unsafe { &mut *opaque.cast::<IoBridge<R>>() };
        // SAFETY: `buf` is writable for `buf_size` bytes as guaranteed by `AVIOContext`.
        let dst = unsafe { slice::from_raw_parts_mut(buf, buf_size as usize) };
        match bridge.reader.read(dst) {
            Ok(0) => AVERROR_EOF,
            Ok(n) => c_int::try_from(n).unwrap_or(buf_size),
            Err(_) => -libc::EIO,
        }
    }));
    result.unwrap_or(-libc::EIO)
}

unsafe extern "C" fn io_seek<R: Read + Seek>(
    opaque: *mut c_void,
    offset: i64,
    whence: c_int,
) -> i64 {
    if opaque.is_null() {
        return -i64::from(libc::EINVAL);
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opaque` points to a live `IoBridge<R>` owned by `AvformatDemuxer`.
        let bridge = unsafe { &mut *opaque.cast::<IoBridge<R>>() };
        if (whence & AVSEEK_SIZE) != 0 {
            return bridge.len.unwrap_or(-1);
        }
        let mode = whence & !AVSEEK_FORCE;
        let seek_from = match mode {
            libc::SEEK_SET => match u64::try_from(offset) {
                Ok(pos) => SeekFrom::Start(pos),
                Err(_) => return -i64::from(libc::EINVAL),
            },
            libc::SEEK_CUR => SeekFrom::Current(offset),
            libc::SEEK_END => SeekFrom::End(offset),
            _ => return -i64::from(libc::EINVAL),
        };
        match bridge.reader.seek(seek_from) {
            Ok(pos) => i64::try_from(pos).unwrap_or(-i64::from(libc::EIO)),
            Err(_) => -i64::from(libc::EIO),
        }
    }));
    result.unwrap_or(-i64::from(libc::EIO))
}

/// Video stream metadata discovered by [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct AvformatVideoInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub nal_codec: Option<Codec>,
    pub width: u32,
    pub height: u32,
    pub hw_nv12_compatible: bool,
    pub orientation: Orientation,
    pub nal_length_size: u8,
    pub parameter_sets_annex_b: Vec<u8>,
    pub duration: Duration,
}

/// Audio stream metadata discovered by [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct AvformatAudioInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub sample_rate: u32,
    pub channels: u8,
    pub language: Option<String>,
    pub title: Option<String>,
}

/// One compressed video or audio packet read from [`AvformatDemuxer`].
#[derive(Debug, Clone)]
pub struct DemuxPacket {
    pub stream_index: usize,
    pub pts: Duration,
    pub dts: Duration,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Fallback container demuxer backed by runtime-loaded `libavformat` over any
/// seekable Rust stream.
pub struct AvformatDemuxer<R: Read + Seek + Send + 'static> {
    api: &'static Api,
    fmt_ctx: *mut AvFormatContextHead,
    avio_ctx: *mut AvIoContextHead,
    packet: *mut AvPacketHead,
    io_bridge: *mut IoBridge<R>,
    video: Option<AvformatVideoInfo>,
    audio: Vec<AvformatAudioInfo>,
    stream_time_bases: Vec<AvRational>,
    origin_us: i64,
    duration: Duration,
}

// SAFETY: `AvformatDemuxer` owns its FFmpeg contexts and `IoBridge<R>` exclusively.
unsafe impl<R: Read + Seek + Send + 'static> Send for AvformatDemuxer<R> {}

impl<R: Read + Seek + Send + 'static> AvformatDemuxer<R> {
    /// Opens a container from `reader` and discovers its best video stream and
    /// all audio streams.
    ///
    /// # Errors
    /// When `libavformat` is unavailable, probing fails, or no video stream exists.
    pub fn open(reader: R) -> Result<Self, AvformatError> {
        let demuxer = Self::open_inner(reader)?;
        if demuxer.video.is_none() {
            return Err(AvformatError::NoVideoTrack);
        }
        Ok(demuxer)
    }

    /// Opens an audio-only (or mixed) container from `reader`, succeeding when
    /// at least one audio stream is present even without video.
    ///
    /// # Errors
    /// When `libavformat` is unavailable, probing fails, or no audio stream exists.
    pub fn open_audio_only(reader: R) -> Result<Self, AvformatError> {
        let demuxer = Self::open_inner(reader)?;
        if demuxer.audio.is_empty() {
            return Err(AvformatError::NoAudioTrack);
        }
        Ok(demuxer)
    }

    fn open_inner(mut reader: R) -> Result<Self, AvformatError> {
        let api = load_api()?;
        let len = match reader.seek(SeekFrom::End(0)) {
            Ok(pos) => i64::try_from(pos).ok(),
            Err(_) => None,
        };
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|err| AvformatError::Io(err.to_string()))?;

        let io_bridge = Box::into_raw(Box::new(IoBridge { reader, len }));
        let mut demuxer = Self {
            api,
            fmt_ctx: ptr::null_mut(),
            avio_ctx: ptr::null_mut(),
            packet: ptr::null_mut(),
            io_bridge,
            video: None,
            audio: Vec::new(),
            stream_time_bases: Vec::new(),
            origin_us: 0,
            duration: Duration::ZERO,
        };
        demuxer.attach_avio_and_probe()?;
        Ok(demuxer)
    }

    fn attach_avio_and_probe(&mut self) -> Result<(), AvformatError> {
        self.alloc_avio()?;
        self.open_and_probe()?;
        self.inspect_streams();
        Ok(())
    }

    fn alloc_avio(&mut self) -> Result<(), AvformatError> {
        let api = self.api;
        // SAFETY: allocates an FFmpeg-owned AVIO buffer, freed via avio_ctx->buffer in Drop.
        let io_buf = unsafe { (api.av_malloc)(AVIO_BUFFER_BYTES) }.cast::<u8>();
        if io_buf.is_null() {
            return Err(AvformatError::Call {
                what: "av_malloc",
                code: -libc::ENOMEM,
            });
        }
        // SAFETY: `io_buf` has `AVIO_BUFFER_BYTES` bytes; `io_bridge` outlives `avio_ctx`.
        let avio_ctx = unsafe {
            (api.avio_alloc_context)(
                io_buf,
                c_int::try_from(AVIO_BUFFER_BYTES).unwrap_or(32_768),
                0,
                self.io_bridge.cast(),
                Some(io_read_packet::<R>),
                None,
                Some(io_seek::<R>),
            )
        };
        if avio_ctx.is_null() {
            let mut raw = io_buf.cast::<c_void>();
            // SAFETY: `io_buf` was allocated with `av_malloc`.
            unsafe { (api.av_freep)((&raw mut raw).cast()) };
            return Err(AvformatError::Call {
                what: "avio_alloc_context",
                code: -libc::ENOMEM,
            });
        }
        self.avio_ctx = avio_ctx;
        Ok(())
    }

    fn open_and_probe(&mut self) -> Result<(), AvformatError> {
        let api = self.api;
        // SAFETY: allocates an empty AVFormatContext and binds our custom AVIOContext.
        let fmt_ctx = unsafe { (api.alloc_context)() };
        if fmt_ctx.is_null() {
            return Err(AvformatError::Call {
                what: "avformat_alloc_context",
                code: -libc::ENOMEM,
            });
        }
        // SAFETY: `fmt_ctx` is freshly allocated and `self.avio_ctx` is valid.
        unsafe { (*fmt_ctx).pb = self.avio_ctx };
        self.fmt_ctx = fmt_ctx;

        // SAFETY: `self.fmt_ctx` has custom `pb` attached; on failure `avformat_open_input`
        // frees `fmt_ctx` and nulls the pointer while leaving `self.avio_ctx` to `Drop`.
        let opened = unsafe {
            (api.open_input)(
                &raw mut self.fmt_ctx,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            )
        };
        if opened < 0 {
            return Err(AvformatError::Call {
                what: "avformat_open_input",
                code: opened,
            });
        }
        // SAFETY: `self.fmt_ctx` is open.
        let probed = unsafe { (api.find_stream_info)(self.fmt_ctx, ptr::null_mut()) };
        if probed < 0 {
            return Err(AvformatError::Call {
                what: "avformat_find_stream_info",
                code: probed,
            });
        }
        // SAFETY: allocates an empty AVPacket reused by `read_packet`.
        self.packet = unsafe { (api.packet_alloc)() };
        if self.packet.is_null() {
            return Err(AvformatError::Call {
                what: "av_packet_alloc",
                code: -libc::ENOMEM,
            });
        }
        Ok(())
    }

    fn inspect_streams(&mut self) {
        let api = self.api;
        // SAFETY: `self.fmt_ctx` is open and probed.
        let (nb_streams, streams_ptr, fmt_start, fmt_dur) = unsafe {
            let head = &*self.fmt_ctx;
            let (st, dur) = api.format_times(self.fmt_ctx);
            (head.nb_streams as usize, head.streams, st, dur)
        };
        let count = nb_streams.min(MAX_STREAMS);
        if streams_ptr.is_null() || count == 0 {
            return;
        }
        let mut best_dur = if fmt_dur > 0 && fmt_dur != AV_NOPTS_VALUE {
            Duration::from_micros(fmt_dur.cast_unsigned())
        } else {
            Duration::ZERO
        };
        // SAFETY: `streams_ptr` has `nb_streams` elements owned by `self.fmt_ctx`.
        let streams = unsafe { slice::from_raw_parts(streams_ptr, count) };
        let best_video = self.pick_best_video_index(streams);
        self.stream_time_bases.reserve(count);
        let mut stream_starts = Vec::with_capacity(count);
        for (idx, &stream) in streams.iter().enumerate() {
            stream_starts.push(self.inspect_single_stream(idx, stream, best_video, &mut best_dur));
        }
        self.origin_us = resolve_origin_us(fmt_start, &stream_starts);
        self.duration = best_dur;
        if let Some(video) = &mut self.video
            && video.duration.is_zero()
        {
            video.duration = best_dur;
        }
    }

    fn inspect_single_stream(
        &mut self,
        idx: usize,
        stream: *mut c_void,
        best_video: Option<usize>,
        best_dur: &mut Duration,
    ) -> Option<i64> {
        if stream.is_null() {
            self.stream_time_bases.push(AvRational { num: 1, den: 1 });
            return None;
        }
        // SAFETY: `stream` is non-null and owned by `self.fmt_ctx`.
        let fields = unsafe { Api::read_stream(stream) };
        self.stream_time_bases.push(fields.time_base);
        if let Some(dur) = rescale_duration(fields.duration, fields.time_base) {
            *best_dur = (*best_dur).max(dur);
        }
        if fields.codecpar.is_null() || (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) != 0 {
            return None;
        }
        // SAFETY: `fields.codecpar` is non-null.
        let par = unsafe { &*fields.codecpar };
        if Some(idx) == best_video && par.codec_type == AVMEDIA_TYPE_VIDEO {
            self.video = Some(self.build_video_info(idx, stream, &fields, par, *best_dur));
        } else if par.codec_type == AVMEDIA_TYPE_AUDIO {
            self.audio.push(self.build_audio_info(idx, &fields, par));
        }
        rescale_to_us(fields.start_time, fields.time_base)
    }

    fn pick_best_video_index(&self, streams: &[*mut c_void]) -> Option<usize> {
        // SAFETY: `self.fmt_ctx` is open.
        let best = unsafe {
            (self.api.find_best_stream)(
                self.fmt_ctx,
                AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            )
        };
        if let Ok(idx) = usize::try_from(best)
            && let Some(&stream) = streams.get(idx)
            && !stream.is_null()
        {
            // SAFETY: `stream` is valid.
            let fields = unsafe { Api::read_stream(stream) };
            if (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) == 0 {
                return Some(idx);
            }
        }
        streams.iter().enumerate().find_map(|(idx, &stream)| {
            if stream.is_null() {
                return None;
            }
            // SAFETY: `stream` is valid.
            let fields = unsafe { Api::read_stream(stream) };
            if fields.codecpar.is_null() || (fields.disposition & AV_DISPOSITION_ATTACHED_PIC) != 0
            {
                return None;
            }
            // SAFETY: `fields.codecpar` is valid.
            let par = unsafe { &*fields.codecpar };
            (par.codec_type == AVMEDIA_TYPE_VIDEO).then_some(idx)
        })
    }

    fn build_video_info(
        &self,
        stream_index: usize,
        stream: *const c_void,
        fields: &StreamFields,
        par: &AvCodecParametersHead,
        fallback_dur: Duration,
    ) -> AvformatVideoInfo {
        let codec_name = self.api.codec_name(par.codec_id);
        let nal_codec = match codec_name.as_str() {
            "h264" => Some(Codec::H264),
            "hevc" => Some(Codec::H265),
            _ => None,
        };
        // SAFETY: `fields.codecpar` and `stream` are valid.
        let probed = unsafe { self.api.probe_codec_params(fields.codecpar) };
        // SAFETY: `stream` and `fields.codecpar` are valid.
        let orientation = unsafe { self.api.stream_orientation(stream, fields.codecpar) };
        let extradata = extradata_slice(par);
        let (nal_length_size, parameter_sets_annex_b) = parse_nal_extradata(nal_codec, extradata);
        let sps_ok = nal_codec.and_then(|c| annex_b_is_8bit_420(c, &parameter_sets_annex_b));
        let hw_nv12_compatible = probed.pix_fmt_hw_nv12 != Some(false) && sps_ok != Some(false);
        let duration = rescale_duration(fields.duration, fields.time_base).unwrap_or(fallback_dur);
        AvformatVideoInfo {
            stream_index,
            codec_name,
            nal_codec,
            width: probed.width,
            height: probed.height,
            hw_nv12_compatible,
            orientation,
            nal_length_size,
            parameter_sets_annex_b,
            duration,
        }
    }

    fn build_audio_info(
        &self,
        stream_index: usize,
        fields: &StreamFields,
        par: &AvCodecParametersHead,
    ) -> AvformatAudioInfo {
        let codec_name = self.api.codec_name(par.codec_id);
        // SAFETY: `fields.codecpar` is valid.
        let probed = unsafe { self.api.probe_codec_params(fields.codecpar) };
        // SAFETY: `fields.metadata` is null or valid `AVDictionary`.
        let language = unsafe { self.api.dict_tag(fields.metadata, c"language") };
        // SAFETY: `fields.metadata` is null or valid `AVDictionary`.
        let title = unsafe { self.api.dict_tag(fields.metadata, c"title") };
        AvformatAudioInfo {
            stream_index,
            codec_name,
            sample_rate: probed.sample_rate,
            channels: probed.channels,
            language,
            title,
        }
    }

    /// Primary video stream metadata, if present.
    #[must_use]
    pub fn video(&self) -> Option<&AvformatVideoInfo> {
        self.video.as_ref()
    }

    /// All discovered audio streams, in container order.
    #[must_use]
    pub fn audio_tracks(&self) -> &[AvformatAudioInfo] {
        &self.audio
    }

    /// Container or longest-stream duration.
    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Shared reference to the underlying Rust stream (for example, to poll
    /// `HttpReader::buffering`).
    #[must_use]
    pub fn reader(&self) -> &R {
        // SAFETY: `self.io_bridge` is live for `&self` and no FFmpeg callback runs during `&self`.
        unsafe { &(*self.io_bridge).reader }
    }

    /// Converts a raw H.264/H.265 packet into Annex B for hardware decoders.
    ///
    /// # Errors
    /// When a length-prefixed NAL unit is truncated or malformed.
    pub fn video_packet_to_annex_b(
        &self,
        raw: &[u8],
        include_parameter_sets: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), AvformatError> {
        out.clear();
        let Some(video) = &self.video else {
            return Err(AvformatError::NoVideoTrack);
        };
        if include_parameter_sets && !video.parameter_sets_annex_b.is_empty() {
            out.extend_from_slice(&video.parameter_sets_annex_b);
        }
        if video.nal_codec.is_some() && video.nal_length_size > 0 {
            length_prefixed_to_annex_b(raw, video.nal_length_size, out)
                .map_err(|_| AvformatError::InvalidPacket("malformed length-prefixed NAL"))?;
        } else {
            out.extend_from_slice(raw);
        }
        Ok(())
    }

    /// Reads the next compressed packet from any stream, returning `Ok(None)` at EOF.
    ///
    /// # Errors
    /// When reading fails or a packet exceeds size bounds.
    pub fn read_packet(&mut self) -> Result<Option<DemuxPacket>, AvformatError> {
        // SAFETY: `self.fmt_ctx` is open and `self.packet` is owned.
        unsafe { (self.api.packet_unref)(self.packet) };
        // SAFETY: `self.fmt_ctx` is open and `self.packet` is unreferenced.
        let status = unsafe { (self.api.read_frame)(self.fmt_ctx, self.packet) };
        if status == AVERROR_EOF {
            return Ok(None);
        }
        if status < 0 {
            return Err(AvformatError::Call {
                what: "av_read_frame",
                code: status,
            });
        }
        let parsed = self.copy_current_packet();
        // SAFETY: release FFmpeg's buffer ref immediately after copying.
        unsafe { (self.api.packet_unref)(self.packet) };
        parsed.map(Some)
    }

    fn copy_current_packet(&self) -> Result<DemuxPacket, AvformatError> {
        // SAFETY: `self.packet` was just populated by `av_read_frame`.
        let pkt = unsafe { &*self.packet };
        let stream_index = usize::try_from(pkt.stream_index)
            .map_err(|_| AvformatError::InvalidPacket("negative packet stream index"))?;
        let size = usize::try_from(pkt.size)
            .ok()
            .filter(|&n| n <= MAX_PACKET_BYTES)
            .ok_or(AvformatError::InvalidPacket("packet size out of bounds"))?;
        let data = if size == 0 || pkt.data.is_null() {
            Vec::new()
        } else {
            // SAFETY: `pkt.data` points to `size` readable bytes until `av_packet_unref`.
            unsafe { slice::from_raw_parts(pkt.data.cast_const(), size) }.to_vec()
        };
        let time_base = self
            .stream_time_bases
            .get(stream_index)
            .copied()
            .unwrap_or(AvRational {
                num: 1,
                den: AV_TIME_BASE as c_int,
            });
        let raw_ts = if pkt.pts == AV_NOPTS_VALUE {
            pkt.dts
        } else {
            pkt.pts
        };
        let pts = packet_timestamp(raw_ts, time_base, self.origin_us);
        let dts = packet_timestamp(pkt.dts, time_base, self.origin_us);
        Ok(DemuxPacket {
            stream_index,
            pts,
            dts,
            keyframe: (pkt.flags & AV_PKT_FLAG_KEY) != 0,
            data,
        })
    }

    /// Seeks the container to the nearest keyframe at or before `target`.
    ///
    /// # Errors
    /// When the container or underlying reader refuses the seek.
    pub fn seek(&mut self, target: Duration) -> Result<(), AvformatError> {
        let target_us = i64::try_from(target.as_micros())
            .unwrap_or(i64::MAX)
            .saturating_add(self.origin_us);
        // SAFETY: `self.fmt_ctx` is open; stream_index -1 uses AV_TIME_BASE microseconds.
        let mut status = unsafe {
            (self.api.seek_file)(
                self.fmt_ctx,
                -1,
                i64::MIN,
                target_us,
                target_us,
                AVSEEK_FLAG_BACKWARD,
            )
        };
        if status < 0 {
            // SAFETY: fallback seek when a demuxer implements only `av_seek_frame`.
            status =
                unsafe { (self.api.seek_frame)(self.fmt_ctx, -1, target_us, AVSEEK_FLAG_BACKWARD) };
        }
        if status < 0 {
            return Err(AvformatError::Call {
                what: "avformat_seek_file",
                code: status,
            });
        }
        Ok(())
    }

    fn stream_codecpar(&self, stream_index: usize) -> Option<*const AvCodecParametersHead> {
        // SAFETY: `self.fmt_ctx` is open.
        let head = unsafe { &*self.fmt_ctx };
        if stream_index >= head.nb_streams as usize || head.streams.is_null() {
            return None;
        }
        // SAFETY: `stream_index < head.nb_streams`.
        let stream = unsafe { *head.streams.add(stream_index) };
        if stream.is_null() {
            return None;
        }
        // SAFETY: `stream` is valid.
        let fields = unsafe { Api::read_stream(stream) };
        (!fields.codecpar.is_null()).then_some(fields.codecpar)
    }

    #[cfg(feature = "video")]
    fn video_codecpar(&self) -> Result<(c_int, *const AvCodecParametersHead), AvcodecError> {
        let video = self
            .video
            .as_ref()
            .ok_or_else(|| AvcodecError::Unavailable("no video stream in container".to_owned()))?;
        let par = self.stream_codecpar(video.stream_index).ok_or_else(|| {
            AvcodecError::Unavailable("missing video AVCodecParameters".to_owned())
        })?;
        // SAFETY: `par` is non-null and owned by `self.fmt_ctx`.
        let codec_id = unsafe { (*par).codec_id };
        Ok((codec_id, par))
    }

    /// Opens a generic runtime `libavcodec` video decoder configured directly
    /// from the primary video stream's `AVCodecParameters`.
    ///
    /// # Errors
    /// When there is no video stream or `libavcodec` cannot open a decoder for it.
    #[cfg(feature = "video")]
    pub fn open_video_decoder(&self) -> Result<AvcodecVideo, AvcodecError> {
        let (codec_id, par) = self.video_codecpar()?;
        // SAFETY: `par` matches `self.api.avcodec_major` and stays valid during copy.
        unsafe { AvcodecVideo::open_from_parameters(codec_id, par.cast(), self.api.avcodec_major) }
    }

    /// Opens a hardware VA-API video decoder configured directly from the primary
    /// video stream's `AVCodecParameters`.
    ///
    /// # Errors
    /// When there is no video stream or VA-API hardware decode is unavailable.
    #[cfg(feature = "video")]
    pub fn open_vaapi_video_decoder(
        &self,
    ) -> Result<crate::decode::vaapi::VaapiDecoder, crate::decode::DecodeError> {
        let (codec_id, par) = self.video_codecpar()?;
        // SAFETY: `par` matches `self.api.avcodec_major` and stays valid during copy.
        unsafe {
            crate::decode::vaapi::VaapiDecoder::open_from_parameters(
                codec_id,
                par.cast(),
                self.api.avcodec_major,
                None,
            )
        }
    }

    /// Opens a generic runtime `libavcodec` audio decoder configured directly
    /// from audio track `audio_idx`'s `AVCodecParameters`.
    ///
    /// # Errors
    /// When `audio_idx` is out of range or `libavcodec` cannot open a decoder for it.
    #[cfg(feature = "audio")]
    pub fn open_audio_decoder(&self, audio_idx: usize) -> Result<AvcodecAudio, AvcodecError> {
        let info = self.audio.get(audio_idx).ok_or_else(|| {
            AvcodecError::Unavailable(format!("no audio stream {audio_idx} in container"))
        })?;
        let par = self.stream_codecpar(info.stream_index).ok_or_else(|| {
            AvcodecError::Unavailable("missing audio AVCodecParameters".to_owned())
        })?;
        // SAFETY: `par` is non-null and owned by `self.fmt_ctx`.
        let codec_id = unsafe { (*par).codec_id };
        // SAFETY: `par` matches `self.api.avcodec_major` and stays valid during copy.
        unsafe {
            AvcodecAudio::open_from_parameters(
                codec_id,
                par.cast(),
                self.api.avcodec_major,
                info.sample_rate,
                usize::from(info.channels),
            )
        }
    }
}

impl<R: Read + Seek + Send + 'static> Drop for AvformatDemuxer<R> {
    fn drop(&mut self) {
        // SAFETY: tears down FFmpeg objects in reverse ownership order before dropping
        // `IoBridge<R>` so custom AVIO callbacks can never run on freed memory.
        unsafe {
            (self.api.packet_free)(&raw mut self.packet);
            if !self.fmt_ctx.is_null() {
                (self.api.close_input)(&raw mut self.fmt_ctx);
            }
            if !self.avio_ctx.is_null() {
                let buf_ptr = &raw mut (*self.avio_ctx).buffer;
                (self.api.av_freep)(buf_ptr.cast());
                (self.api.avio_context_free)(&raw mut self.avio_ctx);
            }
            if !self.io_bridge.is_null() {
                drop(Box::from_raw(self.io_bridge));
                self.io_bridge = ptr::null_mut();
            }
        }
    }
}

fn extradata_slice(par: &AvCodecParametersHead) -> &[u8] {
    if par.extradata.is_null() || par.extradata_size <= 0 {
        return &[];
    }
    let len = (par.extradata_size as usize).min(1 << 20);
    // SAFETY: `par.extradata` holds at least `par.extradata_size` readable bytes.
    unsafe { slice::from_raw_parts(par.extradata.cast_const(), len) }
}

fn parse_nal_extradata(nal_codec: Option<Codec>, extradata: &[u8]) -> (u8, Vec<u8>) {
    match nal_codec {
        Some(Codec::H264) if extradata.len() >= 7 && extradata[0] == 1 => {
            parse_avcc(extradata).map_or((0, Vec::new()), |(len_sz, _, annex_b)| (len_sz, annex_b))
        }
        Some(Codec::H265) if extradata.len() >= 23 && extradata[0] == 1 => {
            parse_hvcc(extradata).map_or((0, Vec::new()), |(len_sz, _, annex_b)| (len_sz, annex_b))
        }
        Some(Codec::H264 | Codec::H265)
            if extradata.starts_with(&[0, 0, 1]) || extradata.starts_with(&[0, 0, 0, 1]) =>
        {
            (0, extradata.to_vec())
        }
        _ => (0, Vec::new()),
    }
}

fn rescale_to_us(ts: i64, tb: AvRational) -> Option<i64> {
    if ts == AV_NOPTS_VALUE || tb.num <= 0 || tb.den <= 0 {
        return None;
    }
    let scaled = i128::from(ts)
        .checked_mul(i128::from(tb.num))?
        .checked_mul(i128::from(AV_TIME_BASE))?
        / i128::from(tb.den);
    i64::try_from(scaled).ok()
}

fn rescale_duration(ticks: i64, tb: AvRational) -> Option<Duration> {
    if ticks <= 0 || ticks == AV_NOPTS_VALUE || tb.num <= 0 || tb.den <= 0 {
        return None;
    }
    let nanos = (u128::from(ticks.cast_unsigned())
        .saturating_mul(u128::from(tb.num.cast_unsigned()))
        .saturating_mul(1_000_000_000))
        / u128::from(tb.den.cast_unsigned());
    Some(Duration::from_nanos(
        u64::try_from(nanos).unwrap_or(u64::MAX),
    ))
}

fn resolve_origin_us(fmt_start: i64, stream_starts: &[Option<i64>]) -> i64 {
    if fmt_start != AV_NOPTS_VALUE {
        return fmt_start;
    }
    stream_starts.iter().flatten().copied().min().unwrap_or(0)
}

fn packet_timestamp(ts: i64, time_base: AvRational, origin_us: i64) -> Duration {
    let Some(us) = rescale_to_us(ts, time_base) else {
        return Duration::ZERO;
    };
    Duration::from_micros(us.saturating_sub(origin_us).max(0).cast_unsigned())
}

#[cfg(test)]
mod tests;
