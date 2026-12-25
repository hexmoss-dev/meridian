//! HTTP(S) range streaming (MP4/MKV) and unencrypted HLS (`.m3u8`, MPEG-TS and
//! fragmented MP4) playback for [`super::VideoPlayer`].

pub(super) mod hls;

use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
    time::Duration,
};

use meridian_media::{
    avformat::AvformatDemuxer,
    container::{MediaAudioIndex, MediaIndex},
    stream::{
        hls::{HlsStream, Variant},
        http::{CancelFlag, HttpError, HttpReader, StreamCancel, StreamHeaders, StreamSource},
    },
    subtitles::fetch as fetch_subtitles,
};

use super::{
    QualityInfo, VideoError,
    fallback::{CompanionAudio, should_fallback_to_avformat},
    worker::MediaStream,
};
use crate::error::ArcError;

const HTTP_BUFFERING_THRESHOLD_BYTES: u64 = 64 << 10;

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

pub(super) fn off_thread_io_error() -> VideoError {
    VideoError::Io(Arc::new(io::Error::other(
        "video stream loader thread panicked",
    )))
}

#[cfg(test)]
mod tests;
