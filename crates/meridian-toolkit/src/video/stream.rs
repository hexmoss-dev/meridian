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
mod tests;
