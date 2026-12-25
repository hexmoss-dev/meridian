//! Local and remote media opening, worker thread spawning, and app quality swaps.

#[cfg(feature = "streaming")]
use std::rc::{Rc, Weak};
#[cfg(feature = "streaming")]
use std::sync::{PoisonError, atomic::Ordering};
use std::{
    fs::File,
    io,
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use meridian_canvas::Transform;
use meridian_media::{avformat::AvformatDemuxer, container::MediaIndex};

#[cfg(feature = "streaming")]
use super::{AudioTrackInfo, StreamOptions, stream};
use super::{
    VideoError, VideoPlayer, VideoPlayerInner, fallback,
    worker::{self, Command, MediaStream, SharedState, describe_audio_tracks},
};
use crate::{FrameSink, error::ArcError};

pub(super) struct WorkerHandle {
    pub(super) commands: Sender<Command>,
    pub(super) worker: JoinHandle<()>,
    #[cfg(feature = "streaming")]
    pub(super) cancel_readers: Vec<meridian_media::stream::http::StreamCancel>,
}

impl VideoPlayer {
    /// Opens an MP4, MKV, or `WebM` file for playback into `sink`, displaying the
    /// first frame paused.
    ///
    /// Reads container headers synchronously; prefer [`Self::open_async`] when
    /// opening files directly on the UI thread.
    ///
    /// # Errors
    /// When the file cannot be opened or parsed, or the playback thread fails to start.
    pub fn open(path: impl AsRef<Path>, sink: FrameSink) -> Result<Self, VideoError> {
        Self::open_inner(path.as_ref(), sink, None)
    }

    /// Opens an MP4, MKV, or `WebM` file for playback into `sink` without
    /// blocking the UI thread while parsing container headers.
    ///
    /// # Errors
    /// When the file cannot be opened or parsed, or the playback thread fails to start.
    pub async fn open_async(path: impl AsRef<Path>, sink: FrameSink) -> Result<Self, VideoError> {
        let path = path.as_ref().to_path_buf();
        let media_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Video")
            .to_owned();
        let opened = meridian_loop::off_thread(move || open_local_file(&path))
            .await
            .map_err(|_| {
                VideoError::Io(Arc::new(io::Error::other(
                    "video index loader thread panicked",
                )))
            })??;
        Self::from_opened_file(opened, &media_name, sink, None, Duration::ZERO)
    }

    /// Opens an MP4, MKV, or `WebM` file for playback into `sink` and calls `notify`
    /// when playback position or state changes.
    ///
    /// # Errors
    /// When the file cannot be opened or parsed, or the playback thread fails to start.
    pub fn open_notifying(
        path: impl AsRef<Path>,
        sink: FrameSink,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, VideoError> {
        Self::open_inner(path.as_ref(), sink, Some(Box::new(notify)))
    }

    fn open_inner(
        path: &Path,
        sink: FrameSink,
        notify: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, VideoError> {
        let opened = open_local_file(path)?;
        let media_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Video")
            .to_owned();
        Self::from_opened_file(opened, &media_name, sink, notify, Duration::ZERO)
    }

    fn from_opened_file(
        opened: OpenedFile,
        media_name: &str,
        sink: FrameSink,
        notify: Option<Box<dyn Fn() + Send + Sync>>,
        start_at: Duration,
    ) -> Result<Self, VideoError> {
        match opened {
            OpenedFile::Container(index, file) => {
                Self::from_stream(*index, file, media_name, sink, notify, start_at)
            }
            OpenedFile::Fallback(demuxer) => {
                Self::from_fallback(demuxer, media_name, sink, notify, start_at)
            }
        }
    }

    /// Opens an HTTP(S) range stream, split video + audio URL pair, or
    /// unencrypted HLS (`.m3u8`) playlist into `sink` without blocking the UI
    /// thread.
    ///
    /// Supports custom headers, mirror failover, resume seek
    /// ([`StreamOptions::start_at`]), synchronized companion audio
    /// ([`StreamOptions::audio_url`] / [`super::QualityOption::audio_url`]), HLS
    /// variants/renditions, and app-supplied quality choices
    /// ([`StreamOptions::qualities`]).
    ///
    /// # Errors
    /// When the remote stream cannot be reached, parsed, or started.
    #[cfg(feature = "streaming")]
    pub async fn open_url(
        url: impl Into<String>,
        options: StreamOptions,
        sink: FrameSink,
    ) -> Result<Self, VideoError> {
        let url = url.into();
        let media_name = options
            .title
            .clone()
            .unwrap_or_else(|| stream::media_name_from_url(&url));
        let initial_app_q = (!options.qualities.is_empty())
            .then(|| options.initial_quality.min(options.qualities.len() - 1));
        let companion_url = options.audio_url.clone().or_else(|| {
            initial_app_q
                .and_then(|idx| options.qualities.get(idx))
                .filter(|opt| opt.url == url)
                .and_then(|opt| opt.audio_url.clone())
        });
        let source = stream::build_source(url, options.mirrors.clone(), options.headers.clone());
        let audio_source = companion_url
            .map(|audio_url| stream::build_source(audio_url, Vec::new(), options.headers.clone()));
        let opened = meridian_loop::off_thread(move || {
            stream::open_remote_source(source, audio_source, None)
        })
        .await
        .map_err(|_| stream::off_thread_io_error())??;
        Self::from_opened_stream(opened, media_name, &options, sink)
    }

    #[cfg(feature = "streaming")]
    fn from_opened_stream(
        opened: stream::OpenedStream,
        media_name: String,
        options: &StreamOptions,
        sink: FrameSink,
    ) -> Result<Self, VideoError> {
        let app_qualities = (!options.qualities.is_empty()).then(|| stream::AppQualities {
            options: options.qualities.clone(),
            headers: options.headers.clone(),
            media_name: media_name.clone(),
        });
        let initial_app_q = (!options.qualities.is_empty())
            .then(|| options.initial_quality.min(options.qualities.len() - 1));
        let ctx = RemotePlayerContext {
            media_name,
            options,
            initial_app_q,
            app_qualities,
            sink,
        };
        match opened {
            stream::OpenedStream::Container {
                index,
                reader,
                companion_audio,
            } => open_container_player(*index, reader, companion_audio, ctx),
            stream::OpenedStream::Fallback {
                demuxer,
                cancel,
                companion_audio,
            } => open_fallback_player(demuxer, cancel, companion_audio, ctx),
            stream::OpenedStream::Hls { stream } => open_hls_player(*stream, ctx),
        }
    }

    fn from_stream<R: MediaStream>(
        index: MediaIndex,
        stream: R,
        media_name: &str,
        sink: FrameSink,
        notify: Option<Box<dyn Fn() + Send + Sync>>,
        start_at: Duration,
    ) -> Result<Self, VideoError> {
        if index.video.samples.is_empty() {
            return Err(VideoError::NoFrames);
        }
        let coded_size = (index.video.width, index.video.height);
        let transform =
            Transform::from_wire(index.video.orientation.transform_wire()).unwrap_or_default();
        let audio_tracks = describe_audio_tracks(&index.audio);
        let shared = Arc::new(SharedState::new(
            coded_size,
            index.duration(),
            audio_tracks,
            Vec::new(),
            notify,
        ));
        let worker_gen = shared.active_worker_gen();
        let (commands, worker) = spawn_container_worker(
            index,
            stream,
            #[cfg(feature = "streaming")]
            None,
            sink.pusher(),
            Arc::clone(&shared),
            worker::RunOptions {
                media_name: media_name.to_owned(),
                start_at,
                auto_play: false,
                worker_gen,
            },
        )?;
        Ok(Self(VideoPlayerInner::new(
            sink,
            transform,
            shared,
            WorkerHandle {
                commands,
                worker,
                #[cfg(feature = "streaming")]
                cancel_readers: Vec::new(),
            },
            media_name.to_owned(),
            #[cfg(feature = "streaming")]
            None,
        )))
    }

    fn from_fallback<R: MediaStream>(
        demuxer: Box<AvformatDemuxer<R>>,
        media_name: &str,
        sink: FrameSink,
        notify: Option<Box<dyn Fn() + Send + Sync>>,
        start_at: Duration,
    ) -> Result<Self, VideoError> {
        let video = demuxer.video().ok_or(VideoError::NoFrames)?;
        let coded_size = fallback_coded_size(video);
        let transform =
            Transform::from_wire(video.orientation.transform_wire()).unwrap_or_default();
        let audio_tracks = fallback::describe_avformat_audio_tracks(demuxer.audio_tracks());
        let shared = Arc::new(SharedState::new(
            coded_size,
            demuxer.duration(),
            audio_tracks,
            Vec::new(),
            notify,
        ));
        let worker_gen = shared.active_worker_gen();
        let (commands, worker) = spawn_avformat_worker(
            demuxer,
            #[cfg(feature = "streaming")]
            None,
            sink.pusher(),
            Arc::clone(&shared),
            worker::RunOptions {
                media_name: media_name.to_owned(),
                start_at,
                auto_play: false,
                worker_gen,
            },
        )?;
        Ok(Self(VideoPlayerInner::new(
            sink,
            transform,
            shared,
            WorkerHandle {
                commands,
                worker,
                #[cfg(feature = "streaming")]
                cancel_readers: Vec::new(),
            },
            media_name.to_owned(),
            #[cfg(feature = "streaming")]
            None,
        )))
    }

    #[cfg(feature = "streaming")]
    pub(super) fn swap_app_quality(&self, app_q: &stream::AppQualities, index: usize) {
        let Some(opt) = app_q.options.get(index) else {
            return;
        };
        if let Some(prev) = self.0.pending_swap_cancel.borrow_mut().take() {
            prev.cancel();
        }
        let state = self.state();
        let swap_id = self.0.swap_gen.get().wrapping_add(1);
        self.0.swap_gen.set(swap_id);
        if state.active_quality == Some(index) {
            self.0.shared.set_buffering(false, state.position);
            return;
        }
        self.0.shared.set_buffering(true, state.position);
        self.0.shared.signal();

        let cancel = meridian_media::stream::http::CancelFlag::new();
        *self.0.pending_swap_cancel.borrow_mut() = Some(cancel.clone());
        let source =
            stream::build_source(opt.url.clone(), opt.mirrors.clone(), app_q.headers.clone());
        let audio_source = opt
            .audio_url
            .clone()
            .map(|audio_url| stream::build_source(audio_url, Vec::new(), app_q.headers.clone()));
        let media_name = app_q.media_name.clone();
        let weak: Weak<VideoPlayerInner> = Rc::downgrade(&self.0);
        meridian_loop::spawn(async move {
            let opened = meridian_loop::off_thread(move || {
                stream::open_remote_source(source, audio_source, Some(&cancel))
            })
            .await
            .map_err(|_| stream::off_thread_io_error())
            .and_then(|res| res);
            finish_app_quality_swap(&weak, swap_id, index, media_name, opened);
        });
    }
}

enum OpenedFile {
    Container(Box<MediaIndex>, File),
    Fallback(Box<AvformatDemuxer<File>>),
}

fn open_local_file(path: &Path) -> Result<OpenedFile, VideoError> {
    let native_err = match MediaIndex::open(path) {
        Ok((index, file)) if !index.video.samples.is_empty() => {
            return Ok(OpenedFile::Container(Box::new(index), file));
        }
        Ok(_) => return Err(VideoError::NoFrames),
        Err(err) => err,
    };
    if !fallback::should_fallback_to_avformat(&native_err) {
        return Err(VideoError::Media(ArcError::new(native_err)));
    }
    if let Ok(file) = File::open(path) {
        match AvformatDemuxer::open(file) {
            Ok(demuxer) => return Ok(OpenedFile::Fallback(Box::new(demuxer))),
            Err(err) => tracing::debug!(%err, "libavformat local demux fallback failed"),
        }
    }
    Err(VideoError::Media(ArcError::new(native_err)))
}

fn fallback_coded_size(video: &meridian_media::avformat::AvformatVideoInfo) -> (u32, u32) {
    if video.width > 0 && video.height > 0 {
        (video.width, video.height)
    } else {
        (640, 360)
    }
}

fn spawn_container_worker<R: MediaStream>(
    index: MediaIndex,
    stream: R,
    #[cfg(feature = "streaming")] companion_audio: Option<fallback::CompanionAudio<R>>,
    pusher: crate::FramePusher,
    shared: Arc<SharedState>,
    options: worker::RunOptions,
) -> Result<(Sender<Command>, JoinHandle<()>), VideoError> {
    let (commands, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("meridian-media".to_owned())
        .spawn(move || {
            worker::run(
                index,
                stream,
                #[cfg(feature = "streaming")]
                companion_audio,
                pusher,
                shared,
                rx,
                options,
            );
        })?;
    Ok((commands, worker))
}

fn spawn_avformat_worker<R: MediaStream>(
    demuxer: Box<AvformatDemuxer<R>>,
    #[cfg(feature = "streaming")] companion_audio: Option<fallback::CompanionAudio<R>>,
    pusher: crate::FramePusher,
    shared: Arc<SharedState>,
    options: worker::RunOptions,
) -> Result<(Sender<Command>, JoinHandle<()>), VideoError> {
    let (commands, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("meridian-media".to_owned())
        .spawn(move || {
            fallback::run_avformat(
                demuxer,
                #[cfg(feature = "streaming")]
                companion_audio,
                pusher,
                shared,
                rx,
                options,
            );
        })?;
    Ok((commands, worker))
}

#[cfg(feature = "streaming")]
fn spawn_hls_worker(
    hls: meridian_media::stream::hls::HlsStream,
    pusher: crate::FramePusher,
    shared: Arc<SharedState>,
    options: stream::hls::HlsRunOptions,
) -> Result<(Sender<Command>, JoinHandle<()>), VideoError> {
    let (commands, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("meridian-hls".to_owned())
        .spawn(move || stream::hls::run_hls(hls, pusher, shared, rx, options))?;
    Ok((commands, worker))
}

#[cfg(feature = "streaming")]
struct RemotePlayerContext<'a> {
    media_name: String,
    options: &'a StreamOptions,
    initial_app_q: Option<usize>,
    app_qualities: Option<stream::AppQualities>,
    sink: FrameSink,
}

#[cfg(feature = "streaming")]
struct RemoteStreamMeta {
    coded_size: (u32, u32),
    transform: Transform,
    duration: Duration,
    audio_tracks: Vec<AudioTrackInfo>,
}

#[cfg(feature = "streaming")]
fn split_cancel_and_companion(
    primary: meridian_media::stream::http::StreamCancel,
    companion_audio: Option<stream::OpenedCompanionAudio>,
) -> (
    Vec<meridian_media::stream::http::StreamCancel>,
    Option<fallback::CompanionAudio<meridian_media::stream::http::HttpReader>>,
) {
    let mut cancel_readers = vec![primary];
    let companion = companion_audio.map(|opened| {
        cancel_readers.push(opened.cancel);
        opened.source
    });
    (cancel_readers, companion)
}

#[cfg(feature = "streaming")]
fn open_remote_player(
    meta: RemoteStreamMeta,
    cancel_readers: Vec<meridian_media::stream::http::StreamCancel>,
    ctx: RemotePlayerContext<'_>,
    spawn: impl FnOnce(
        crate::FramePusher,
        Arc<SharedState>,
        worker::RunOptions,
    ) -> Result<(Sender<Command>, JoinHandle<()>), VideoError>,
) -> Result<VideoPlayer, VideoError> {
    let qualities = stream::quality_infos_from_options(&ctx.options.qualities);
    let shared = Arc::new(SharedState::new(
        meta.coded_size,
        meta.duration,
        meta.audio_tracks,
        qualities,
        None,
    ));
    shared
        .catalog
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active_quality = ctx.initial_app_q;
    let worker_gen = shared.active_worker_gen();
    let (commands, worker) = spawn(
        ctx.sink.pusher(),
        Arc::clone(&shared),
        worker::RunOptions {
            media_name: ctx.media_name.clone(),
            start_at: ctx.options.start_at,
            auto_play: false,
            worker_gen,
        },
    )?;
    Ok(VideoPlayer(VideoPlayerInner::new(
        ctx.sink,
        meta.transform,
        shared,
        WorkerHandle {
            commands,
            worker,
            cancel_readers,
        },
        ctx.media_name,
        ctx.app_qualities,
    )))
}

#[cfg(feature = "streaming")]
fn open_container_player(
    index: MediaIndex,
    reader: meridian_media::stream::http::HttpReader,
    companion_audio: Option<stream::OpenedCompanionAudio>,
    ctx: RemotePlayerContext<'_>,
) -> Result<VideoPlayer, VideoError> {
    if index.video.samples.is_empty() {
        return Err(VideoError::NoFrames);
    }
    let audio_tracks = companion_audio.as_ref().map_or_else(
        || describe_audio_tracks(&index.audio),
        |companion| companion.source.describe_tracks(),
    );
    let meta = RemoteStreamMeta {
        coded_size: (index.video.width, index.video.height),
        transform: Transform::from_wire(index.video.orientation.transform_wire())
            .unwrap_or_default(),
        duration: index.duration(),
        audio_tracks,
    };
    let (cancel_readers, companion) =
        split_cancel_and_companion(reader.cancel_handle(), companion_audio);
    open_remote_player(meta, cancel_readers, ctx, |pusher, shared, run_opts| {
        spawn_container_worker(index, reader, companion, pusher, shared, run_opts)
    })
}

#[cfg(feature = "streaming")]
fn open_fallback_player(
    demuxer: Box<AvformatDemuxer<meridian_media::stream::http::HttpReader>>,
    cancel: meridian_media::stream::http::StreamCancel,
    companion_audio: Option<stream::OpenedCompanionAudio>,
    ctx: RemotePlayerContext<'_>,
) -> Result<VideoPlayer, VideoError> {
    let video = demuxer.video().ok_or(VideoError::NoFrames)?;
    let audio_tracks = companion_audio.as_ref().map_or_else(
        || fallback::describe_avformat_audio_tracks(demuxer.audio_tracks()),
        |companion| companion.source.describe_tracks(),
    );
    let meta = RemoteStreamMeta {
        coded_size: fallback_coded_size(video),
        transform: Transform::from_wire(video.orientation.transform_wire()).unwrap_or_default(),
        duration: demuxer.duration(),
        audio_tracks,
    };
    let (cancel_readers, companion) = split_cancel_and_companion(cancel, companion_audio);
    open_remote_player(meta, cancel_readers, ctx, |pusher, shared, run_opts| {
        spawn_avformat_worker(demuxer, companion, pusher, shared, run_opts)
    })
}

#[cfg(feature = "streaming")]
fn open_hls_player(
    hls: meridian_media::stream::hls::HlsStream,
    ctx: RemotePlayerContext<'_>,
) -> Result<VideoPlayer, VideoError> {
    let qualities = if ctx.options.qualities.is_empty() {
        stream::quality_infos_from_variants(hls.variants())
    } else {
        stream::quality_infos_from_options(&ctx.options.qualities)
    };
    let coded_size = hls
        .variants()
        .first()
        .and_then(|v| v.resolution)
        .unwrap_or((640, 360));
    let shared = Arc::new(SharedState::new(
        coded_size,
        hls.duration(),
        Vec::new(),
        qualities,
        None,
    ));
    if let Some(active) = ctx.initial_app_q {
        shared
            .catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_quality = Some(active);
    }
    let worker_gen = shared.active_worker_gen();
    let (commands, worker) = spawn_hls_worker(
        hls,
        ctx.sink.pusher(),
        Arc::clone(&shared),
        stream::hls::HlsRunOptions {
            media_name: ctx.media_name.clone(),
            start_at: ctx.options.start_at,
            auto_play: false,
            worker_gen,
        },
    )?;
    Ok(VideoPlayer(VideoPlayerInner::new(
        ctx.sink,
        Transform::Normal,
        shared,
        WorkerHandle {
            commands,
            worker,
            cancel_readers: Vec::new(),
        },
        ctx.media_name,
        ctx.app_qualities,
    )))
}

#[cfg(feature = "streaming")]
fn update_swapped_metadata(
    inner: &VideoPlayerInner,
    transform: Transform,
    coded_size: Option<(u32, u32)>,
    duration: Duration,
    audio_tracks: Vec<AudioTrackInfo>,
) {
    *inner.transform.borrow_mut() = transform;
    if let Some(size) = coded_size {
        *inner
            .shared
            .coded_size
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = size;
    }
    let dur_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    inner.shared.duration_ms.store(dur_ms, Ordering::Release);
    let active_audio = (!audio_tracks.is_empty()).then_some(0);
    let mut catalog = inner
        .shared
        .catalog
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    catalog.audio_tracks = audio_tracks;
    catalog.active_audio_track = active_audio;
}

#[cfg(feature = "streaming")]
fn start_swapped_worker(
    inner: &VideoPlayerInner,
    opened: stream::OpenedStream,
    media_name: String,
    start_at: Duration,
    auto_play: bool,
    worker_gen: u64,
) -> Result<WorkerHandle, VideoError> {
    let run_opts = worker::RunOptions {
        media_name: media_name.clone(),
        start_at,
        auto_play,
        worker_gen,
    };
    match opened {
        stream::OpenedStream::Container {
            index,
            reader,
            companion_audio,
        } => {
            let audio_tracks = companion_audio.as_ref().map_or_else(
                || describe_audio_tracks(&index.audio),
                |companion| companion.source.describe_tracks(),
            );
            update_swapped_metadata(
                inner,
                Transform::from_wire(index.video.orientation.transform_wire()).unwrap_or_default(),
                Some((index.video.width, index.video.height)),
                index.duration(),
                audio_tracks,
            );
            let (cancel_readers, companion) =
                split_cancel_and_companion(reader.cancel_handle(), companion_audio);
            let (commands, worker) = spawn_container_worker(
                *index,
                reader,
                companion,
                inner.sink.pusher(),
                Arc::clone(&inner.shared),
                run_opts,
            )?;
            Ok(WorkerHandle {
                commands,
                worker,
                cancel_readers,
            })
        }
        stream::OpenedStream::Fallback {
            demuxer,
            cancel,
            companion_audio,
        } => {
            let video = demuxer.video().ok_or(VideoError::NoFrames)?;
            let audio_tracks = companion_audio.as_ref().map_or_else(
                || fallback::describe_avformat_audio_tracks(demuxer.audio_tracks()),
                |companion| companion.source.describe_tracks(),
            );
            update_swapped_metadata(
                inner,
                Transform::from_wire(video.orientation.transform_wire()).unwrap_or_default(),
                Some(fallback_coded_size(video)),
                demuxer.duration(),
                audio_tracks,
            );
            let (cancel_readers, companion) = split_cancel_and_companion(cancel, companion_audio);
            let (commands, worker) = spawn_avformat_worker(
                demuxer,
                companion,
                inner.sink.pusher(),
                Arc::clone(&inner.shared),
                run_opts,
            )?;
            Ok(WorkerHandle {
                commands,
                worker,
                cancel_readers,
            })
        }
        stream::OpenedStream::Hls { stream: hls } => {
            update_swapped_metadata(inner, Transform::Normal, None, hls.duration(), Vec::new());
            let (commands, worker) = spawn_hls_worker(
                *hls,
                inner.sink.pusher(),
                Arc::clone(&inner.shared),
                stream::hls::HlsRunOptions {
                    media_name,
                    start_at,
                    auto_play,
                    worker_gen,
                },
            )?;
            Ok(WorkerHandle {
                commands,
                worker,
                cancel_readers: Vec::new(),
            })
        }
    }
}

#[cfg(feature = "streaming")]
fn finish_app_quality_swap(
    weak: &Weak<VideoPlayerInner>,
    swap_id: u64,
    index: usize,
    media_name: String,
    opened: Result<stream::OpenedStream, VideoError>,
) {
    let Some(inner) = weak.upgrade() else {
        return;
    };
    if inner.swap_gen.get() != swap_id {
        return;
    }
    *inner.pending_swap_cancel.borrow_mut() = None;
    let opened = match opened {
        Ok(opened) => opened,
        Err(error) => {
            inner.shared.set_error(error.to_string());
            return;
        }
    };
    let current = inner.state();
    inner
        .shared
        .catalog
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active_quality = Some(index);
    install_swapped_stream(
        &inner,
        opened,
        media_name,
        current.position,
        current.playing,
    );
}

#[cfg(feature = "streaming")]
fn install_swapped_stream(
    inner: &VideoPlayerInner,
    opened: stream::OpenedStream,
    media_name: String,
    start_at: Duration,
    auto_play: bool,
) {
    let worker_gen = inner.shared.advance_worker_gen();
    for cancel in inner.cancel_readers.borrow_mut().drain(..) {
        cancel.cancel();
    }
    let _ = inner
        .commands
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send(Command::Stop);
    drop(inner.worker.borrow_mut().take());
    inner.shared.clear_error();
    match start_swapped_worker(inner, opened, media_name, start_at, auto_play, worker_gen) {
        Ok(handle) => {
            *inner
                .commands
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = handle.commands;
            *inner.worker.borrow_mut() = Some(handle.worker);
            *inner.cancel_readers.borrow_mut() = handle.cancel_readers;
            inner.shared.set_buffering(false, start_at);
            inner.shared.signal();
        }
        Err(error) => inner.shared.set_error(error.to_string()),
    }
}
