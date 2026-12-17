//! HTTP(S) range streaming (MP4/MKV) and unencrypted HLS (`.m3u8`, MPEG-TS and
//! fragmented MP4) playback for [`super::VideoPlayer`].

use std::{
    collections::VecDeque,
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, PoisonError, atomic::Ordering, mpsc::Receiver},
    time::{Duration, Instant},
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    avformat::AvformatDemuxer,
    container::{MediaAudioIndex, MediaIndex, VideoCodec},
    decode::{DecodeBuffers, Decoder, Fed, cpu::CpuDecoder},
    mp4::AudioTrack,
    stream::{
        hls::{Demuxed, HlsError, HlsStream, MediaPacket, Rendition, RenditionKind, Variant},
        http::{CancelFlag, HttpError, HttpReader, StreamCancel, StreamHeaders, StreamSource},
    },
    subtitles::fetch as fetch_subtitles,
};

use super::{
    AudioTrackInfo, QualityInfo, VideoError,
    fallback::{CompanionAudio, should_fallback_to_avformat},
    worker::{
        AUDIO_RESYNC_THRESHOLD, ActiveDecoder, Command, FeedOutcome, MediaStream, PlaybackBackend,
        PlaybackCore, PlaybackRunner, SharedState, open_decoder_for,
    },
};
use crate::{error::ArcError, image::FramePusher};

const HTTP_BUFFERING_THRESHOLD_BYTES: u64 = 64 << 10;
const HLS_DEFAULT_SIZE: (u32, u32) = (640, 360);
const HLS_DEFAULT_LARGEST_PACKET: usize = 2 << 20;
/// Holds roughly 30 seconds of 48 kHz AAC packets (~47 packets/s) while
/// capping memory when audio output is absent or stalled under wall-clock
/// playback.
const MAX_AUDIO_QUEUE_PACKETS: usize = 2048;

/// One app-supplied stream quality option (for example, distinct resolution
/// URLs resolved externally) passed via [`StreamOptions::qualities`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QualityOption {
    pub label: String,
    pub url: String,
    pub audio_url: Option<String>,
    pub mirrors: Vec<String>,
    pub resolution: Option<(u32, u32)>,
    pub bandwidth: Option<u64>,
}

impl QualityOption {
    /// Creates a quality option labeled `label` backed by `url`.
    #[must_use]
    pub fn new(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            url: url.into(),
            audio_url: None,
            mirrors: Vec::new(),
            resolution: None,
            bandwidth: None,
        }
    }

    /// Optional companion audio-only stream URL synchronized with `url`.
    #[must_use]
    pub fn audio_url(mut self, url: impl Into<String>) -> Self {
        self.audio_url = Some(url.into());
        self
    }

    /// Fallback URLs tried in order if the primary `url` fails.
    #[must_use]
    pub fn mirrors(mut self, mirrors: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.mirrors = mirrors.into_iter().map(Into::into).collect();
        self
    }

    /// Video resolution `(width, height)` for display and initial decoder sizing.
    #[must_use]
    pub const fn resolution(mut self, width: u32, height: u32) -> Self {
        self.resolution = Some((width, height));
        self
    }

    /// Nominal stream bitrate in bits per second.
    #[must_use]
    pub const fn bandwidth(mut self, bits_per_second: u64) -> Self {
        self.bandwidth = Some(bits_per_second);
        self
    }
}

/// Configuration for [`super::VideoPlayer::open_url`]: HTTP headers, fallback
/// mirrors, resume timestamp, and optional app-supplied quality choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamOptions {
    /// Optional companion audio-only stream URL synchronized with the video URL.
    pub audio_url: Option<String>,
    pub mirrors: Vec<String>,
    pub headers: StreamHeaders,
    /// Resume position to seek to before presenting the first frame.
    pub start_at: Duration,
    /// App-supplied quality choices; when non-empty, selecting a quality swaps
    /// the stream to that option's URL while preserving playback position.
    pub qualities: Vec<QualityOption>,
    /// Index in [`Self::qualities`] corresponding to the initial URL.
    pub initial_quality: usize,
    /// Optional human-readable stream title (used for audio sink metadata).
    pub title: Option<String>,
}

impl StreamOptions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets an optional companion audio-only stream URL synchronized with the
    /// opened video URL.
    #[must_use]
    pub fn audio_url(mut self, url: impl Into<String>) -> Self {
        self.audio_url = Some(url.into());
        self
    }

    /// Sets the `Referer` HTTP header sent on every stream request.
    #[must_use]
    pub fn referer(mut self, referer: impl Into<String>) -> Self {
        self.headers.referer = Some(referer.into());
        self
    }

    /// Sets the `User-Agent` HTTP header sent on every stream request.
    #[must_use]
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.headers.user_agent = Some(user_agent.into());
        self
    }

    /// Appends a custom HTTP header sent on every stream request.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.custom.push((name.into(), value.into()));
        self
    }

    /// Sets fallback mirror URLs tried on transport or server errors.
    #[must_use]
    pub fn mirrors(mut self, mirrors: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.mirrors = mirrors.into_iter().map(Into::into).collect();
        self
    }

    /// Seeks to `position` before presenting the initial frame.
    #[must_use]
    pub const fn start_at(mut self, position: Duration) -> Self {
        self.start_at = position;
        self
    }

    /// Supplies explicit quality options for position-preserving quality switching.
    #[must_use]
    pub fn qualities(
        mut self,
        qualities: impl IntoIterator<Item = QualityOption>,
        initial: usize,
    ) -> Self {
        self.qualities = qualities.into_iter().collect();
        self.initial_quality = initial;
        self
    }

    /// Sets a display title for the opened stream.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}

pub(super) struct AppQualities {
    pub options: Vec<QualityOption>,
    pub headers: StreamHeaders,
    pub media_name: String,
}

impl MediaStream for HttpReader {
    fn buffering_snapshot(&self, duration: Duration) -> Option<(bool, Duration)> {
        let info = self.buffering();
        let buffered = info
            .length
            .filter(|&len| len > 0)
            .map_or(Duration::ZERO, |len| {
                let end = info.position.saturating_add(info.ahead).min(len);
                duration.mul_f64(end as f64 / len as f64)
            });
        let at_eof = info
            .length
            .is_some_and(|len| info.position.saturating_add(info.ahead) >= len);
        let buffering = !at_eof && !info.failed && info.ahead < HTTP_BUFFERING_THRESHOLD_BYTES;
        Some((buffering, buffered))
    }
}

pub(super) struct OpenedCompanionAudio {
    pub source: CompanionAudio<HttpReader>,
    pub cancel: StreamCancel,
}

pub(super) enum OpenedStream {
    Container {
        index: Box<MediaIndex>,
        reader: HttpReader,
        companion_audio: Option<OpenedCompanionAudio>,
    },
    Fallback {
        demuxer: Box<AvformatDemuxer<HttpReader>>,
        cancel: StreamCancel,
        companion_audio: Option<OpenedCompanionAudio>,
    },
    Hls {
        stream: Box<HlsStream>,
    },
}

pub(super) fn build_source(
    url: String,
    mirrors: Vec<String>,
    headers: StreamHeaders,
) -> StreamSource {
    let mut source = StreamSource::new(url);
    source.mirrors = mirrors;
    source.headers = headers;
    source
}

fn open_http_reader(
    source: StreamSource,
    cancel: Option<&CancelFlag>,
) -> Result<HttpReader, VideoError> {
    let opened = match cancel {
        Some(flag) => HttpReader::open_with_cancel(source, flag),
        None => HttpReader::open(source),
    };
    opened.map_err(|err| VideoError::Media(ArcError::new(err)))
}

fn check_canceled(cancel: Option<&CancelFlag>) -> Result<(), VideoError> {
    if cancel.is_some_and(CancelFlag::is_canceled) {
        return Err(VideoError::Media(ArcError::new(HttpError::Canceled)));
    }
    Ok(())
}

pub(super) fn open_remote_source(
    source: StreamSource,
    audio_source: Option<StreamSource>,
    cancel: Option<&CancelFlag>,
) -> Result<OpenedStream, VideoError> {
    check_canceled(cancel)?;
    if url_looks_like_hls(&source.url) {
        let stream =
            HlsStream::open(source).map_err(|err| VideoError::Media(ArcError::new(err)))?;
        return Ok(OpenedStream::Hls {
            stream: Box::new(stream),
        });
    }
    let mut reader = open_http_reader(source.clone(), cancel)?;
    let reader_cancel = reader.cancel_handle();
    let mut probe = [0u8; 16];
    let n = reader.read(&mut probe)?;
    reader.seek(SeekFrom::Start(0))?;
    if bytes_look_like_hls(&probe[..n]) {
        drop(reader);
        check_canceled(cancel)?;
        let stream =
            HlsStream::open(source).map_err(|err| VideoError::Media(ArcError::new(err)))?;
        return Ok(OpenedStream::Hls {
            stream: Box::new(stream),
        });
    }
    parse_remote_container(reader, reader_cancel, audio_source, cancel)
}

fn parse_remote_container(
    mut reader: HttpReader,
    reader_cancel: StreamCancel,
    audio_source: Option<StreamSource>,
    cancel: Option<&CancelFlag>,
) -> Result<OpenedStream, VideoError> {
    match MediaIndex::parse(&mut reader) {
        Ok(index) if !index.video.samples.is_empty() => {
            let companion_audio = audio_source
                .map(|src| open_companion_audio(src, cancel))
                .transpose()?;
            Ok(OpenedStream::Container {
                index: Box::new(index),
                reader,
                companion_audio,
            })
        }
        Ok(_) => Err(VideoError::NoFrames),
        Err(native_err) => {
            check_canceled(cancel)?;
            if should_fallback_to_avformat(&native_err) && reader.seek(SeekFrom::Start(0)).is_ok() {
                match AvformatDemuxer::open(reader) {
                    Ok(demuxer) => {
                        let companion_audio = audio_source
                            .map(|src| open_companion_audio(src, cancel))
                            .transpose()?;
                        return Ok(OpenedStream::Fallback {
                            demuxer: Box::new(demuxer),
                            cancel: reader_cancel,
                            companion_audio,
                        });
                    }
                    Err(err) => {
                        tracing::debug!(%err, "libavformat remote demux fallback failed");
                    }
                }
            }
            Err(VideoError::Media(ArcError::new(native_err)))
        }
    }
}

fn open_companion_audio(
    source: StreamSource,
    cancel: Option<&CancelFlag>,
) -> Result<OpenedCompanionAudio, VideoError> {
    let mut reader = open_http_reader(source, cancel)?;
    let reader_cancel = reader.cancel_handle();
    match MediaAudioIndex::parse(&mut reader) {
        Ok(index) => Ok(OpenedCompanionAudio {
            source: CompanionAudio::from_indexed(index, reader),
            cancel: reader_cancel,
        }),
        Err(native_err) => {
            check_canceled(cancel)?;
            if should_fallback_to_avformat(&native_err) && reader.seek(SeekFrom::Start(0)).is_ok() {
                match AvformatDemuxer::open_audio_only(reader) {
                    Ok(demuxer) => {
                        return Ok(OpenedCompanionAudio {
                            source: CompanionAudio::from_avformat(Box::new(demuxer)),
                            cancel: reader_cancel,
                        });
                    }
                    Err(err) => {
                        tracing::debug!(%err, "libavformat companion audio fallback failed");
                    }
                }
            }
            Err(VideoError::Media(ArcError::new(native_err)))
        }
    }
}

pub(super) fn fetch_remote_subtitles(
    source: &StreamSource,
) -> Result<meridian_media::subtitles::Subtitles, VideoError> {
    fetch_subtitles(source).map_err(|err| VideoError::Media(ArcError::new(err)))
}

pub(super) fn quality_infos_from_options(options: &[QualityOption]) -> Vec<QualityInfo> {
    options
        .iter()
        .enumerate()
        .map(|(index, opt)| QualityInfo {
            index,
            label: opt.label.clone(),
            resolution: opt.resolution,
            bandwidth: opt.bandwidth,
        })
        .collect()
}

pub(super) fn quality_infos_from_variants(variants: &[Variant]) -> Vec<QualityInfo> {
    variants
        .iter()
        .enumerate()
        .map(|(index, variant)| QualityInfo {
            index,
            label: variant_label(variant, index),
            resolution: variant.resolution,
            bandwidth: Some(variant.bandwidth),
        })
        .collect()
}

fn variant_label(variant: &Variant, index: usize) -> String {
    if let Some(name) = &variant.name
        && !name.is_empty()
    {
        return name.clone();
    }
    if let Some((_, height)) = variant.resolution {
        return format!("{height}p");
    }
    if variant.bandwidth >= 1_000_000 {
        format!("{:.1} Mbps", variant.bandwidth as f64 / 1_000_000.0)
    } else if variant.bandwidth >= 1_000 {
        format!("{} kbps", variant.bandwidth / 1_000)
    } else {
        format!("Variant {}", index + 1)
    }
}

pub(super) fn hls_audio_renditions(stream: &HlsStream) -> Vec<(usize, Rendition)> {
    stream
        .renditions()
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind == RenditionKind::Audio)
        .map(|(idx, r)| (idx, r.clone()))
        .collect()
}

pub(super) fn audio_tracks_from_renditions(
    renditions: &[(usize, Rendition)],
) -> Vec<AudioTrackInfo> {
    renditions
        .iter()
        .enumerate()
        .map(|(index, (_, r))| {
            let label = match &r.language {
                Some(lang) if !lang.is_empty() && !r.name.contains(lang) => {
                    format!("{} ({lang})", r.name)
                }
                _ => r.name.clone(),
            };
            AudioTrackInfo {
                index,
                label,
                language: r.language.clone(),
                codec: "HLS".to_owned(),
                channels: 2,
            }
        })
        .collect()
}

fn url_looks_like_hls(url: &str) -> bool {
    let trimmed = url.split(['?', '#']).next().unwrap_or(url);
    std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("m3u8") || ext.eq_ignore_ascii_case("m3u"))
}

fn bytes_look_like_hls(bytes: &[u8]) -> bool {
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    body.starts_with(b"#EXTM3U")
}

pub(super) fn media_name_from_url(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    clean
        .rsplit('/')
        .find(|seg| !seg.is_empty())
        .unwrap_or("Stream")
        .to_owned()
}

pub(super) struct HlsRunOptions {
    pub media_name: String,
    pub start_at: Duration,
    pub auto_play: bool,
    pub worker_gen: u64,
}

pub(super) fn run_hls(
    mut stream: HlsStream,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: HlsRunOptions,
) {
    if !shared.is_active_worker(options.worker_gen) {
        return;
    }
    let renditions = hls_audio_renditions(&stream);
    let initial_rendition = pick_default_rendition(&renditions);
    let mut audio_stream = open_rendition_stream(&stream, &renditions, initial_rendition);
    if !renditions.is_empty() && shared.is_active_worker(options.worker_gen) {
        let mut catalog = shared
            .catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        catalog.audio_tracks = audio_tracks_from_renditions(&renditions);
        catalog.active_audio_track = initial_rendition;
    }
    let start_at = options.start_at;
    let auto_play = options.auto_play;
    if start_at > Duration::ZERO {
        stream.seek(start_at);
        if let Some(audio) = &mut audio_stream {
            audio.seek(start_at);
        }
    }
    let core = PlaybackCore::new(
        options.media_name,
        pusher,
        shared,
        commands,
        options.worker_gen,
        start_at,
    );
    let backend = HlsBackend {
        stream,
        audio_stream,
        renditions,
        active_rendition: initial_rendition,
        decoder: None,
        video_codec: None,
        video_queue: VecDeque::new(),
        audio_queue: VecDeque::new(),
        audio_drop_before: None,
        segments_done: false,
        buffered_until: start_at,
    };
    let mut runner = PlaybackRunner::new(core, backend);
    runner.run_session(start_at, auto_play);
}

fn pick_default_rendition(renditions: &[(usize, Rendition)]) -> Option<usize> {
    if renditions.is_empty() {
        return None;
    }
    renditions
        .iter()
        .position(|(_, r)| r.default)
        .or_else(|| renditions.iter().position(|(_, r)| r.autoselect))
        .or(Some(0))
}

fn open_rendition_stream(
    stream: &HlsStream,
    renditions: &[(usize, Rendition)],
    selected: Option<usize>,
) -> Option<HlsStream> {
    let (rendition_idx, _) = selected.and_then(|idx| renditions.get(idx))?;
    let source = stream.rendition_source(*rendition_idx)?;
    HlsStream::open(source)
        .inspect_err(|err| tracing::warn!("cannot open HLS audio rendition: {err}"))
        .ok()
}

struct HlsBackend {
    stream: HlsStream,
    audio_stream: Option<HlsStream>,
    renditions: Vec<(usize, Rendition)>,
    active_rendition: Option<usize>,
    decoder: Option<Box<dyn Decoder>>,
    video_codec: Option<VideoCodec>,
    video_queue: VecDeque<MediaPacket>,
    audio_queue: VecDeque<MediaPacket>,
    audio_drop_before: Option<Duration>,
    segments_done: bool,
    buffered_until: Duration,
}

impl HlsBackend {
    fn reset_decoder(&mut self, core: &mut PlaybackCore) {
        self.decoder = None;
        self.video_codec = None;
        core.bump_decoder_gen();
    }

    fn ensure_decoder(
        &mut self,
        core: &mut PlaybackCore,
        codec: VideoCodec,
        first_packet: &[u8],
    ) -> bool {
        if self.decoder.is_some() && self.video_codec == Some(codec) {
            return true;
        }
        let hint = self
            .stream
            .variants()
            .get(self.stream.variant())
            .and_then(|v| v.resolution)
            .unwrap_or(HLS_DEFAULT_SIZE);
        let opened = CpuDecoder::open(codec, hint)
            .map(|dec| Box::new(dec.with_auto_resize(true)) as Box<dyn Decoder>)
            .map_err(|err| VideoError::Decode(ArcError::new(err)))
            .or_else(|_| {
                open_decoder_for(codec, hint, HLS_DEFAULT_LARGEST_PACKET, first_packet)
                    .map(ActiveDecoder::into_boxed)
            });
        match opened {
            Ok(dec) => {
                self.decoder = Some(dec);
                self.video_codec = Some(codec);
                core.bump_decoder_gen();
                true
            }
            Err(error) => {
                core.set_error(error.to_string());
                false
            }
        }
    }

    fn fetch_next_segment(&mut self, core: &mut PlaybackCore) -> bool {
        core.set_buffering(true, self.buffered_until);
        match self.stream.next_segment() {
            Ok(Some(segment)) => {
                let end = segment.start + segment.duration;
                self.buffered_until = self.buffered_until.max(end);
                core.set_buffering(false, self.buffered_until);
                if segment.discontinuity {
                    self.reset_decoder(core);
                }
                match segment.demux() {
                    Ok(demuxed) => {
                        self.enqueue_demuxed(core, demuxed);
                        true
                    }
                    Err(error) => {
                        self.record_hls_error(core, &error);
                        false
                    }
                }
            }
            Ok(None) => {
                self.segments_done = true;
                core.set_buffering(false, self.stream.duration());
                false
            }
            Err(error) => {
                self.record_hls_error(core, &error);
                false
            }
        }
    }

    fn enqueue_demuxed(&mut self, core: &mut PlaybackCore, demuxed: Demuxed) {
        if let Some(video) = demuxed.video {
            if self.video_codec.is_some_and(|c| c != video.codec) {
                self.reset_decoder(core);
            }
            if self.video_codec.is_none()
                && let Some(first) = video.packets.first()
            {
                let _ = self.ensure_decoder(core, video.codec, &first.data);
            }
            self.video_queue.extend(video.packets);
        }
        if self.audio_stream.is_none()
            && let Some(audio) = demuxed.audio
        {
            let track = &audio.track;
            enqueue_muxed_audio(&mut self.audio_queue, audio.packets, |first| {
                Self::ensure_audio_output(core, track, first)
            });
        }
    }

    fn ensure_audio_output(
        core: &mut PlaybackCore,
        track: &AudioTrack,
        first_packet: Option<&[u8]>,
    ) -> bool {
        if core.audio_decoder.is_some() || !core.is_active() {
            return false;
        }
        let Ok(mut decoder) = AudioDecoder::open(track) else {
            return false;
        };
        let mut initial_pcm = Vec::new();
        let mut consumed_first = false;
        if let Some(pkt) = first_packet {
            let _ = decoder.decode(pkt, &mut initial_pcm);
            consumed_first = true;
        }
        if let Ok(output) = AudioOutput::start(
            &core.media_name,
            decoder.sample_rate(),
            decoder.channels(),
            !core.playing,
        ) {
            output.set_muted(core.shared.muted.load(Ordering::Acquire));
            output.set_volume(core.shared.volume());
            output.set_rate(core.shared.rate());
            output.reset(core.clock.position(Instant::now()));
            if !initial_pcm.is_empty() {
                output.push(&initial_pcm);
            }
            core.audio_decoder = Some(decoder);
            core.audio_output = Some(output);
            if core.is_active() {
                core.shared.has_audio.store(true, Ordering::Release);
                core.signal();
            }
            return consumed_first;
        }
        false
    }

    fn record_hls_error(&self, core: &PlaybackCore, error: &HlsError) {
        tracing::warn!("HLS playback error: {error}");
        core.set_buffering(false, self.buffered_until);
        core.set_error(error.to_string());
    }

    fn feed_packet(&mut self, core: &mut PlaybackCore, packet: MediaPacket) -> FeedOutcome {
        let Some(dec) = &mut self.decoder else {
            return FeedOutcome::Accepted;
        };
        let pts_us = u64::try_from(packet.pts.as_micros()).unwrap_or(u64::MAX);
        match dec.feed(pts_us, &packet.data) {
            Ok(Fed::Accepted | Fed::Skipped) => FeedOutcome::Accepted,
            Ok(Fed::Full) => {
                self.video_queue.push_front(packet);
                core.wait_on_full_decoder(&mut **dec);
                FeedOutcome::Accepted
            }
            Err(error) => {
                core.record_decode_error(&error);
                FeedOutcome::Failed
            }
        }
    }
}

impl PlaybackBackend for HlsBackend {
    fn duration(&self) -> Duration {
        self.stream.duration()
    }

    fn decoder(&self) -> Option<&dyn Decoder> {
        self.decoder.as_deref()
    }

    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)> {
        self.decoder
            .as_deref_mut()
            .map(|dec| dec as &mut dyn Decoder)
    }

    fn has_more_video(&self) -> bool {
        !self.video_queue.is_empty() || !self.segments_done
    }

    fn audio_at_eof(&self) -> bool {
        self.audio_queue.is_empty() && self.segments_done
    }

    fn resync_audio_to(&mut self, wall: Duration) {
        self.audio_drop_before =
            resync_hls_audio_queue(&mut self.audio_queue, self.audio_stream.as_mut(), wall);
    }

    fn pump_audio(&mut self, core: &mut PlaybackCore) {
        if self.audio_queue.is_empty()
            && let Some(audio_stream) = &mut self.audio_stream
            && let Ok(Some(seg)) = audio_stream.next_segment()
            && let Ok(demuxed) = seg.demux()
            && let Some(audio) = demuxed.audio
        {
            Self::ensure_audio_output(core, &audio.track, None);
            enqueue_filtered_audio(
                &mut self.audio_queue,
                &mut self.audio_drop_before,
                audio.packets,
            );
        }
        while core.audio_needs_samples() {
            let Some(packet) = self.audio_queue.pop_front() else {
                break;
            };
            core.decode_and_push_audio(&packet.data);
        }
    }

    fn feed_next_video(&mut self, core: &mut PlaybackCore) -> FeedOutcome {
        if let Some(packet) = self.video_queue.pop_front() {
            return self.feed_packet(core, packet);
        }
        if !self.segments_done {
            if !self.fetch_next_segment(core) && core.shared.has_error() {
                return FeedOutcome::Failed;
            }
            return FeedOutcome::Accepted;
        }
        FeedOutcome::EndOfInput
    }

    fn seek_backend(
        &mut self,
        core: &mut PlaybackCore,
        clamped: Duration,
        _scrub_gen: Option<u64>,
    ) -> bool {
        self.reset_decoder(core);
        self.video_queue.clear();
        self.audio_queue.clear();
        self.audio_drop_before = None;
        self.segments_done = false;
        core.eof_flushed = false;
        let seg_start = self.stream.seek(clamped);
        if let Some(audio) = &mut self.audio_stream {
            audio.seek(clamped);
        }
        self.buffered_until = seg_start;
        if let Some(audio_dec) = &mut core.audio_decoder {
            audio_dec.reset();
        }
        if let Some(audio_out) = &core.audio_output {
            audio_out.reset(clamped);
        }
        core.clock.seek(clamped, Instant::now());
        true
    }

    fn select_audio_track(&mut self, core: &mut PlaybackCore, track_idx: usize, pos: Duration) {
        if track_idx >= self.renditions.len() || self.active_rendition == Some(track_idx) {
            return;
        }
        self.active_rendition = Some(track_idx);
        self.audio_queue.clear();
        core.audio_decoder = None;
        core.audio_output = None;
        (self.audio_stream, self.audio_drop_before) =
            open_rendition_at(&self.stream, &self.renditions, track_idx, pos);
        if core.is_active() {
            core.shared.set_active_audio_track(Some(track_idx));
            core.signal();
        }
    }

    fn select_quality(
        &mut self,
        core: &mut PlaybackCore,
        variant_idx: usize,
        pos: Duration,
    ) -> bool {
        if variant_idx >= self.stream.variants().len() || self.stream.variant() == variant_idx {
            return false;
        }
        core.set_buffering(true, pos);
        match self.stream.select_variant(variant_idx) {
            Ok(_) => {
                if core.is_active() {
                    if let Some(size) = self
                        .stream
                        .variants()
                        .get(variant_idx)
                        .and_then(|v| v.resolution)
                    {
                        *core
                            .shared
                            .coded_size
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = size;
                    }
                    let duration_ms =
                        u64::try_from(self.stream.duration().as_millis()).unwrap_or(u64::MAX);
                    core.shared
                        .duration_ms
                        .store(duration_ms, Ordering::Release);
                    core.shared
                        .catalog
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .active_quality = Some(variant_idx);
                }
                true
            }
            Err(error) => {
                tracing::warn!("HLS variant switch failed: {error}");
                core.set_buffering(false, self.buffered_until);
                core.set_error(error.to_string());
                false
            }
        }
    }

    fn before_push_slot(&mut self, core: &PlaybackCore, slot: usize) {
        if let Some(dec) = &self.decoder
            && let DecodeBuffers::Shm(buffers) = dec.buffers()
            && let Some(shm) = buffers.get(slot)
        {
            *core
                .shared
                .coded_size
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = (shm.width, shm.height);
        }
    }
}

fn enqueue_audio_packets(
    queue: &mut VecDeque<MediaPacket>,
    packets: impl IntoIterator<Item = MediaPacket>,
) {
    queue.extend(packets);
    if let Some(excess) = queue.len().checked_sub(MAX_AUDIO_QUEUE_PACKETS) {
        queue.drain(..excess);
    }
}

fn enqueue_muxed_audio(
    queue: &mut VecDeque<MediaPacket>,
    packets: Vec<MediaPacket>,
    init_output: impl FnOnce(Option<&[u8]>) -> bool,
) {
    let consumed_first = init_output(packets.first().map(|p| p.data.as_slice()));
    enqueue_audio_packets(queue, packets.into_iter().skip(usize::from(consumed_first)));
}

fn open_rendition_at(
    stream: &HlsStream,
    renditions: &[(usize, Rendition)],
    track_idx: usize,
    pos: Duration,
) -> (Option<HlsStream>, Option<Duration>) {
    let mut audio_stream = open_rendition_stream(stream, renditions, Some(track_idx));
    let drop_before = if let Some(audio) = &mut audio_stream {
        audio.seek(pos);
        Some(pos)
    } else {
        None
    };
    (audio_stream, drop_before)
}

fn enqueue_filtered_audio(
    queue: &mut VecDeque<MediaPacket>,
    drop_before: &mut Option<Duration>,
    packets: impl IntoIterator<Item = MediaPacket>,
) {
    let floor = *drop_before;
    let before = queue.len();
    enqueue_audio_packets(
        queue,
        packets
            .into_iter()
            .filter(|packet| floor.is_none_or(|min| packet.pts >= min)),
    );
    if queue.len() > before {
        *drop_before = None;
    }
}

fn resync_hls_audio_queue(
    queue: &mut VecDeque<MediaPacket>,
    audio_stream: Option<&mut HlsStream>,
    wall: Duration,
) -> Option<Duration> {
    while queue.front().is_some_and(|packet| packet.pts < wall) {
        queue.pop_front();
    }
    // For separate audio renditions, dropping buffered packets leaves the
    // rendition cursor on the old segment; seek it when the remaining queue
    // does not cover `wall`.
    if let Some(stream) = audio_stream
        && (queue.is_empty()
            || queue
                .front()
                .is_some_and(|packet| packet.pts > wall.saturating_add(AUDIO_RESYNC_THRESHOLD)))
    {
        queue.clear();
        stream.seek(wall);
        return Some(wall);
    }
    None
}

pub(super) fn off_thread_io_error() -> VideoError {
    VideoError::Io(Arc::new(io::Error::other(
        "video stream loader thread panicked",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hls_detection_matches_url_and_manifest_magic() {
        assert!(url_looks_like_hls("https://cdn.example/live/master.m3u8"));
        assert!(url_looks_like_hls(
            "https://cdn.example/video.M3U8?token=abc#frag"
        ));
        assert!(!url_looks_like_hls("https://cdn.example/movie.mp4"));
        assert!(bytes_look_like_hls(b"#EXTM3U\n#EXT-X-VERSION:7\n"));
        assert!(bytes_look_like_hls(b"\xef\xbb\xbf#EXTM3U\n"));
        assert!(!bytes_look_like_hls(b"\x00\x00\x00\x18ftypisom"));
    }

    #[test]
    fn variant_labels_format_name_resolution_and_bandwidth() {
        let named = Variant {
            name: Some("High".to_owned()),
            bandwidth: 5_000_000,
            ..Variant::default()
        };
        let res = Variant {
            resolution: Some((1280, 720)),
            bandwidth: 2_500_000,
            ..Variant::default()
        };
        let bw = Variant {
            bandwidth: 1_500_000,
            ..Variant::default()
        };
        assert_eq!(variant_label(&named, 0), "High");
        assert_eq!(variant_label(&res, 1), "720p");
        assert_eq!(variant_label(&bw, 2), "1.5 Mbps");
    }

    #[test]
    fn stream_options_builder_populates_headers_mirrors_and_qualities() {
        let opts = StreamOptions::new()
            .audio_url("https://media.example/audio.m4a")
            .referer("https://media.example/")
            .user_agent("TestAgent/1.0")
            .header("X-Token", "abc")
            .mirrors(["https://mirror.example/v.mp4"])
            .start_at(Duration::from_secs(30))
            .qualities(
                [
                    QualityOption::new("720p", "https://media.example/720.mp4")
                        .audio_url("https://media.example/720-audio.m4a")
                        .resolution(1280, 720)
                        .bandwidth(2_500_000),
                    QualityOption::new("1080p", "https://media.example/1080.mp4")
                        .resolution(1920, 1080)
                        .bandwidth(5_000_000),
                ],
                1,
            );
        assert_eq!(
            opts.audio_url.as_deref(),
            Some("https://media.example/audio.m4a")
        );
        assert_eq!(
            opts.headers.referer.as_deref(),
            Some("https://media.example/")
        );
        assert_eq!(opts.headers.user_agent.as_deref(), Some("TestAgent/1.0"));
        assert_eq!(
            opts.headers.custom,
            vec![("X-Token".to_owned(), "abc".to_owned())]
        );
        assert_eq!(opts.mirrors, vec!["https://mirror.example/v.mp4"]);
        assert_eq!(opts.start_at, Duration::from_secs(30));
        assert_eq!(opts.qualities.len(), 2);
        assert_eq!(
            opts.qualities[0].audio_url.as_deref(),
            Some("https://media.example/720-audio.m4a")
        );
        assert_eq!(opts.qualities[1].audio_url, None);
        assert_eq!(opts.initial_quality, 1);
    }

    fn audio_packet(pts_ms: u64) -> MediaPacket {
        let pts = Duration::from_millis(pts_ms);
        MediaPacket {
            pts,
            dts: pts,
            keyframe: true,
            data: vec![0xaa],
        }
    }

    fn serve_hls_routes(
        entry: &str,
        max_requests: usize,
        body_for: impl Fn(&str) -> &'static [u8] + Send + 'static,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(max_requests).flatten() {
                let mut reader = BufReader::new(&stream);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let body = body_for(path);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let mut writer = &stream;
                let _ = writer.write_all(resp.as_bytes());
                let _ = writer.write_all(body);
            }
        });
        (format!("http://{addr}{entry}"), handle)
    }

    fn serve_hls_audio_playlist() -> (String, std::thread::JoinHandle<()>) {
        const PLAYLIST: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.bin\n\
#EXTINF:2.0,\n\
seg1.bin\n\
#EXTINF:2.0,\n\
seg2.bin\n\
#EXTINF:2.0,\n\
seg3.bin\n\
#EXT-X-ENDLIST\n";
        serve_hls_routes("/audio.m3u8", 4, |path| match path {
            "/audio.m3u8" => PLAYLIST,
            "/seg0.bin" => b"SEG0",
            "/seg1.bin" => b"SEG1",
            "/seg2.bin" => b"SEG2",
            "/seg3.bin" => b"SEG3",
            _ => b"",
        })
    }

    #[test]
    fn hls_audio_queue_drops_oldest_packets_past_bound() {
        let mut queue = VecDeque::new();
        for batch in 0..3u64 {
            let start = batch * 1000;
            enqueue_audio_packets(
                &mut queue,
                (start..start + 1000).map(|idx| audio_packet(idx * 20)),
            );
            assert!(
                queue.len() <= MAX_AUDIO_QUEUE_PACKETS,
                "audio_queue grew to {}",
                queue.len()
            );
        }
        assert_eq!(queue.len(), MAX_AUDIO_QUEUE_PACKETS);
        let expected_first = (3000 - MAX_AUDIO_QUEUE_PACKETS as u64) * 20;
        assert_eq!(
            queue.front().map(|p| p.pts),
            Some(Duration::from_millis(expected_first))
        );
        assert_eq!(
            queue.back().map(|p| p.pts),
            Some(Duration::from_millis(2999 * 20))
        );
    }

    #[test]
    fn separate_audio_rendition_resync_seeks_stream_and_handles_muxed_queue() {
        let mut muxed =
            VecDeque::from([audio_packet(1000), audio_packet(3000), audio_packet(5000)]);
        assert_eq!(
            resync_hls_audio_queue(&mut muxed, None, Duration::from_secs(3)),
            None
        );
        assert_eq!(
            muxed.iter().map(|p| p.pts).collect::<Vec<_>>(),
            vec![Duration::from_secs(3), Duration::from_secs(5)]
        );

        let (url, server) = serve_hls_audio_playlist();
        let mut stream = HlsStream::open(StreamSource::new(&url)).expect("open audio rendition");
        let seg0 = stream
            .next_segment()
            .expect("seg0 ok")
            .expect("seg0 present");
        assert_eq!(seg0.bytes, b"SEG0");

        let mut separate = VecDeque::from([audio_packet(500), audio_packet(1500)]);
        assert_eq!(
            resync_hls_audio_queue(
                &mut separate,
                Some(&mut stream),
                Duration::from_millis(6500),
            ),
            Some(Duration::from_millis(6500))
        );
        assert!(separate.is_empty());
        let jumped = stream
            .next_segment()
            .expect("seg3 ok")
            .expect("seg3 present");
        assert_eq!(jumped.start, Duration::from_secs(6));
        assert_eq!(jumped.bytes, b"SEG3");

        separate.push_back(audio_packet(7500));
        assert_eq!(
            resync_hls_audio_queue(
                &mut separate,
                Some(&mut stream),
                Duration::from_millis(2500),
            ),
            Some(Duration::from_millis(2500))
        );
        assert!(separate.is_empty());
        let rewound = stream
            .next_segment()
            .expect("seg1 ok")
            .expect("seg1 present");
        assert_eq!(rewound.start, Duration::from_secs(2));
        assert_eq!(rewound.bytes, b"SEG1");
        server.join().expect("server thread");
    }

    #[test]
    fn muxed_hls_skips_first_audio_packet_only_when_consumed_during_init() {
        let mut queue = VecDeque::new();
        let mut probed = Vec::new();
        enqueue_muxed_audio(
            &mut queue,
            vec![audio_packet(0), audio_packet(21), audio_packet(42)],
            |first| {
                probed.push(first.map(<[u8]>::to_vec));
                true
            },
        );
        assert_eq!(probed, vec![Some(vec![0xaa])]);
        assert_eq!(
            queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
            vec![Duration::from_millis(21), Duration::from_millis(42)]
        );

        enqueue_muxed_audio(&mut queue, vec![audio_packet(63), audio_packet(84)], |_| {
            false
        });
        assert_eq!(
            queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
            vec![
                Duration::from_millis(21),
                Duration::from_millis(42),
                Duration::from_millis(63),
                Duration::from_millis(84),
            ]
        );

        let before = queue.len();
        enqueue_muxed_audio(&mut queue, Vec::new(), |first| {
            assert!(first.is_none());
            false
        });
        assert_eq!(queue.len(), before);
    }

    fn serve_hls_master_with_audio_renditions() -> (String, std::thread::JoinHandle<()>) {
        const MASTER: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",DEFAULT=YES,URI=\"en.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Spanish\",URI=\"es.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000,AUDIO=\"a\"\n\
video.m3u8\n";
        const MEDIA: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.bin\n\
#EXTINF:2.0,\n\
seg1.bin\n\
#EXTINF:2.0,\n\
seg2.bin\n\
#EXT-X-ENDLIST\n";
        serve_hls_routes("/master.m3u8", 4, |path| match path {
            "/master.m3u8" => MASTER,
            "/video.m3u8" | "/en.m3u8" | "/es.m3u8" => MEDIA,
            "/seg2.bin" => b"ES_SEG2",
            _ => b"SEG",
        })
    }

    #[test]
    fn selecting_audio_rendition_mid_segment_sets_drop_floor_and_drops_stale_packets() {
        let (url, server) = serve_hls_master_with_audio_renditions();
        let stream = HlsStream::open(StreamSource::new(&url)).expect("open master playlist");
        let renditions = hls_audio_renditions(&stream);
        assert_eq!(renditions.len(), 2);

        let pos = Duration::from_millis(4500);
        let (audio_stream, mut drop_before) = open_rendition_at(&stream, &renditions, 1, pos);
        assert_eq!(drop_before, Some(pos));

        let mut audio_stream = audio_stream.expect("audio rendition stream opens");
        let seg = audio_stream
            .next_segment()
            .expect("seg2 ok")
            .expect("seg2 present");
        assert_eq!(seg.start, Duration::from_secs(4));
        assert_eq!(seg.bytes, b"ES_SEG2");

        let mut queue = VecDeque::new();
        // Segment wholly before drop floor keeps drop_before armed for the next segment.
        enqueue_filtered_audio(
            &mut queue,
            &mut drop_before,
            [audio_packet(4000), audio_packet(4400)],
        );
        assert!(queue.is_empty());
        assert_eq!(drop_before, Some(pos));

        // Packets at or after pos are kept and clear drop_before.
        enqueue_filtered_audio(
            &mut queue,
            &mut drop_before,
            [
                audio_packet(4200),
                audio_packet(4499),
                audio_packet(4500),
                audio_packet(4800),
            ],
        );
        assert_eq!(
            queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
            vec![Duration::from_millis(4500), Duration::from_millis(4800)]
        );
        assert_eq!(drop_before, None);

        server.join().expect("server thread");
    }

    struct RangeServer {
        base_url: String,
        stop: Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for RangeServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(addr) = self.base_url.strip_prefix("http://") {
                let _ = std::net::TcpStream::connect(addr);
            }
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn serve_range_files(files: Vec<(String, Vec<u8>)>) -> RangeServer {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::atomic::AtomicBool,
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind range server");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let files = Arc::new(files);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let files = Arc::clone(&files);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).is_err() {
                        return;
                    }
                    let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                    let mut range_start = None::<u64>;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':')
                            && name.trim().eq_ignore_ascii_case("range")
                            && let Some(spec) = value.trim().strip_prefix("bytes=")
                            && let Some((start, _)) = spec.split_once('-')
                        {
                            range_start = start.trim().parse().ok();
                        }
                    }
                    let mut writer = &stream;
                    let Some((_, body)) = files.iter().find(|(p, _)| p == path) else {
                        let _ = writer.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        return;
                    };
                    let total = body.len() as u64;
                    if let Some(start) = range_start {
                        if start >= total {
                            let hdr = format!(
                                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = writer.write_all(hdr.as_bytes());
                            return;
                        }
                        let slice = &body[start as usize..];
                        let last = total - 1;
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{last}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice.len()
                        );
                        let _ = writer.write_all(hdr.as_bytes());
                        let _ = writer.write_all(slice);
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = writer.write_all(hdr.as_bytes());
                        let _ = writer.write_all(body);
                    }
                });
            }
        });
        RangeServer {
            base_url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }

    fn turn_until(
        event_loop: &mut meridian_loop::Loop,
        timeout: Duration,
        mut pred: impl FnMut() -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            event_loop
                .turn(Some(Duration::from_millis(10)))
                .expect("loop turn");
        }
        pred()
    }

    fn build_dual_stream_fixtures(dir: &std::path::Path) -> Option<Vec<(String, Vec<u8>)>> {
        let v_only = dir.join("video_96.mp4");
        let a_only = dir.join("audio.m4a");
        let muxed = dir.join("muxed_64.mp4");
        let avi = dir.join("fallback_80.avi");
        let ok = super::super::fallback::ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.6:size=96x64:rate=25",
                "-an",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ],
            &v_only,
        ) && super::super::fallback::ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.6",
                "-vn",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ],
            &a_only,
        ) && super::super::fallback::ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x48:d=0.6:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.6",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ],
            &muxed,
        ) && super::super::fallback::ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=green:s=80x48:d=0.6:r=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.6",
                "-c:v",
                "mpeg4",
                "-c:a",
                "mp2",
            ],
            &avi,
        );
        ok.then(|| {
            vec![
                (
                    "/v96.mp4".to_owned(),
                    std::fs::read(&v_only).expect("read v96"),
                ),
                (
                    "/audio.m4a".to_owned(),
                    std::fs::read(&a_only).expect("read audio"),
                ),
                (
                    "/muxed.mp4".to_owned(),
                    std::fs::read(&muxed).expect("read muxed"),
                ),
                (
                    "/clip.avi".to_owned(),
                    std::fs::read(&avi).expect("read avi"),
                ),
            ]
        })
    }

    fn open_url_blocking(
        event_loop: &mut meridian_loop::Loop,
        url: String,
        options: StreamOptions,
        sink: crate::FrameSink,
    ) -> super::super::VideoPlayer {
        let opened: std::rc::Rc<
            std::cell::RefCell<Option<Result<super::super::VideoPlayer, VideoError>>>,
        > = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = std::rc::Rc::clone(&opened);
        meridian_loop::spawn(async move {
            let res = super::super::VideoPlayer::open_url(url, options, sink).await;
            *slot.borrow_mut() = Some(res);
        });
        assert!(
            turn_until(event_loop, Duration::from_secs(5), || {
                opened.borrow().is_some()
            }),
            "open_url timed out"
        );
        opened
            .borrow_mut()
            .take()
            .expect("result")
            .expect("open_url succeeds")
    }

    #[test]
    fn dual_stream_http_playback_syncs_and_switches_between_split_muxed_and_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(files) = build_dual_stream_fixtures(dir.path()) else {
            return;
        };
        let server = serve_range_files(files);
        let v_url = format!("{}/v96.mp4", server.base_url);
        let a_url = format!("{}/audio.m4a", server.base_url);
        let m_url = format!("{}/muxed.mp4", server.base_url);
        let avi_url = format!("{}/clip.avi", server.base_url);

        let mut event_loop = meridian_loop::Loop::new().expect("event loop");
        let sink = crate::FrameSink::headless();
        let options = StreamOptions::new().title("Dual Stream Test").qualities(
            [
                QualityOption::new("96x64 Split", &v_url)
                    .audio_url(&a_url)
                    .resolution(96, 64),
                QualityOption::new("64x48 Muxed", &m_url).resolution(64, 48),
                QualityOption::new("80x48 AVI", &avi_url).resolution(80, 48),
            ],
            0,
        );
        let player = open_url_blocking(&mut event_loop, v_url, options, sink.clone());

        assert!(
            turn_until(&mut event_loop, Duration::from_secs(3), || {
                sink.size() == Some((96, 64))
            }),
            "initial split-stream frame not delivered"
        );
        let state = player.state();
        assert_eq!(state.error, None);
        assert_eq!(state.audio_tracks.len(), 1);
        assert_eq!(state.audio_tracks[0].codec, "AAC");
        assert_eq!(state.active_quality, Some(0));

        // Scrub, seek, rate, volume, mute, play, and pause on dual-stream.
        player.scrub(Duration::from_millis(200));
        assert_eq!(player.state().position, Duration::from_millis(200));
        player.seek(Duration::from_millis(250));
        player.set_rate(1.5);
        player.set_volume(0.6);
        player.set_muted(true);
        player.play();
        assert!(turn_until(&mut event_loop, Duration::from_secs(2), || {
            player.state().playing && player.state().position >= Duration::from_millis(200)
        }));
        player.pause();
        assert!(turn_until(&mut event_loop, Duration::from_secs(2), || {
            !player.state().playing
        }));
        assert_eq!(player.state().error, None);

        // Switch from split dual-stream -> muxed MP4.
        player.select_quality(1);
        assert!(
            turn_until(&mut event_loop, Duration::from_secs(5), || {
                sink.size() == Some((64, 48)) && player.state().active_quality == Some(1)
            }),
            "switch to muxed quality failed: state={:?}",
            player.state()
        );
        assert_eq!(player.state().error, None);
        assert_eq!(player.state().audio_tracks.len(), 1);

        // Switch from muxed MP4 -> HTTP libavformat fallback AVI.
        if meridian_media::avformat::available() {
            player.select_quality(2);
            assert!(
                turn_until(&mut event_loop, Duration::from_secs(5), || {
                    sink.size() == Some((80, 48)) && player.state().active_quality == Some(2)
                }),
                "switch to fallback AVI quality failed: state={:?}",
                player.state()
            );
            assert_eq!(player.state().error, None);
            assert_eq!(player.state().audio_tracks.len(), 1);
            assert_eq!(player.state().audio_tracks[0].codec, "MP2");
        }

        // Switch back -> split dual-stream quality.
        player.select_quality(0);
        assert!(
            turn_until(&mut event_loop, Duration::from_secs(5), || {
                sink.size() == Some((96, 64)) && player.state().active_quality == Some(0)
            }),
            "switch back to split quality failed: state={:?}",
            player.state()
        );
        assert_eq!(player.state().error, None);
        assert_eq!(player.state().audio_tracks.len(), 1);
        assert_eq!(player.state().audio_tracks[0].codec, "AAC");
    }

    #[test]
    fn open_remote_source_fails_fast_when_companion_audio_returns_404() {
        let dir = tempfile::tempdir().expect("tempdir");
        let v_only = dir.path().join("video_only.mp4");
        if !super::super::fallback::ffmpeg_clip(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x48:d=0.2:r=25",
                "-an",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ],
            &v_only,
        ) {
            return;
        }
        let server = serve_range_files(vec![(
            "/video.mp4".to_owned(),
            std::fs::read(&v_only).expect("read video"),
        )]);
        let video_src = StreamSource::new(format!("{}/video.mp4", server.base_url));
        let missing_audio = StreamSource::new(format!("{}/missing.m4a", server.base_url));
        let err = open_remote_source(video_src, Some(missing_audio), None);
        assert!(matches!(err, Err(VideoError::Media(_))));
    }

    #[test]
    fn should_fallback_to_avformat_rejects_transport_io_errors() {
        use meridian_media::container::MediaError;
        assert!(!should_fallback_to_avformat(&MediaError::Io(
            io::Error::new(io::ErrorKind::Interrupted, "canceled")
        )));
        assert!(!should_fallback_to_avformat(&MediaError::Io(
            io::Error::new(io::ErrorKind::TimedOut, "timeout")
        )));
        assert!(!should_fallback_to_avformat(&MediaError::Io(
            io::Error::new(io::ErrorKind::ConnectionReset, "reset")
        )));
        assert!(should_fallback_to_avformat(&MediaError::Io(
            io::Error::new(io::ErrorKind::UnexpectedEof, "short probe")
        )));
        assert!(should_fallback_to_avformat(&MediaError::Invalid(
            "unsupported"
        )));
    }
}
