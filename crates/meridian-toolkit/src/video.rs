//! Hardware-accelerated video player widget, HTTP(S) range and HLS streaming,
//! first-frame poster extraction (MP4 and `WebM`/MKV: H.264 / H.265 / VP8 / VP9
//! / AV1 + AAC / Opus / Vorbis / MP3 / FLAC / ALAC / PCM / AC-3 / E-AC-3),
//! timed subtitle overlay rendering, playback sleep inhibition, MPRIS2 session
//! controls, and realtime video codec handles for calls.
//!
//! Requires the `video` Cargo feature; HTTP(S) range and HLS playback require
//! the `streaming` feature. Enable opt-in `symphonia` for extra software audio
//! codecs (`MP3`, `FLAC`, `ALAC`, `Vorbis`, `PCM`).
//!
//! ```no_run
//! use meridian_toolkit::video::{VideoPlayer, video_player};
//!
//! fn player_view(player: &VideoPlayer) -> meridian_toolkit::View<()> {
//!     video_player(player, |_| ())
//! }
//! ```

mod controls;
mod inhibit;
mod mpris;
mod poster;
#[cfg(feature = "streaming")]
mod stream;
mod subtitles;
mod worker;

use std::{
    any::Any,
    cell::{Cell, RefCell},
    fmt,
    hash::{Hash, Hasher},
    io,
    path::Path,
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::Ordering,
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use meridian_canvas::Transform;
use meridian_media::container::MediaIndex;
#[cfg(feature = "streaming")]
pub use meridian_media::stream::http::{StreamHeaders, StreamSource};
pub use meridian_media::{
    clock::{PLAYBACK_RATES, clamp_rate},
    container::VideoCodec,
    live::{
        DecodedFrame, EncodedFrame, LiveCodecError, LiveEncoderConfig, LiveVideoDecoder,
        LiveVideoEncoder, supported_live_encoders,
    },
    subtitles::{Cue, SubtitleError, Subtitles},
    vpx::available as vpx_available,
};
use meridian_motion::Spring;

#[cfg(feature = "streaming")]
pub use self::stream::{QualityOption, StreamOptions};
use self::worker::{Command, MediaStream, SharedState, describe_audio_tracks};
pub use self::{
    mpris::{MprisIdentity, VideoMetadata},
    poster::{PosterFrame, extract_poster, extract_poster_png},
    subtitles::SubtitleTrackInfo,
};
use crate::{
    FrameSink, View,
    error::ArcError,
    sender::Sender as AppSender,
    subscription::Subscription,
    view::{
        Align, Insets, PointerEvent, Widget, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
        frame_sink_contain,
    },
};

const KEYBOARD_SEEK_STEP: Duration = Duration::from_secs(5);
const KEYBOARD_VOLUME_STEP: f32 = 0.05;

/// Why opening, decoding, or encoding a video frame failed.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum VideoError {
    #[error("video container error: {0}")]
    Media(#[source] ArcError),
    #[error("video decode error: {0}")]
    Decode(#[source] ArcError),
    #[error("video I/O error: {0}")]
    Io(#[source] Arc<io::Error>),
    #[error("PNG encoding failed: {0}")]
    Png(#[source] ArcError),
    #[error("video track produced no decoded frame")]
    NoFrames,
    #[error("invalid video frame dimensions {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("timed out waiting for video decoder to produce a frame")]
    Timeout,
    #[error("video decoder produced an unsupported pixel format")]
    UnsupportedPixelFormat,
}

impl From<io::Error> for VideoError {
    fn from(error: io::Error) -> Self {
        Self::Io(Arc::new(error))
    }
}

/// Metadata for an audio track exposed by [`VideoState::audio_tracks`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioTrackInfo {
    pub index: usize,
    pub label: String,
    pub language: Option<String>,
    pub codec: String,
    pub channels: u8,
}

/// Metadata for a selectable quality level exposed by [`VideoState::qualities`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QualityInfo {
    pub index: usize,
    pub label: String,
    pub resolution: Option<(u32, u32)>,
    pub bandwidth: Option<u64>,
}

/// User actions emitted by [`video_player`] and [`VideoPlayer::controls`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum VideoEvent {
    TogglePlay,
    /// Live seek-bar drag preview (updates displayed scrub time without seeking the decoder).
    Scrub(Duration),
    /// Committed seek (emitted on slider click or drag release).
    Seek(Duration),
    ToggleMute,
    /// Sets audio volume in `0.0..=1.0`, independent of mute state.
    SetVolume(f32),
    /// Sets playback rate clamped to [`PLAYBACK_RATES`] (`0.5..=2.0`).
    SetRate(f32),
    /// Selects an audio track by its index in [`VideoState::audio_tracks`].
    SelectAudioTrack(usize),
    /// Selects a subtitle track by its index in [`VideoState::subtitle_tracks`], or `None` for off.
    SelectSubtitleTrack(Option<usize>),
    /// Selects a quality level by its index in [`VideoState::qualities`].
    SelectQuality(usize),
}

/// Snapshot of a [`VideoPlayer`]'s playback state for rendering UI controls.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct VideoState {
    pub playing: bool,
    pub ended: bool,
    pub buffering: bool,
    pub buffered: Duration,
    pub muted: bool,
    pub volume: f32,
    pub rate: f32,
    pub has_audio: bool,
    pub position: Duration,
    pub duration: Duration,
    pub coded_size: (u32, u32),
    pub transform: Transform,
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub active_audio_track: Option<usize>,
    pub subtitle_tracks: Vec<SubtitleTrackInfo>,
    pub active_subtitle_track: Option<usize>,
    pub subtitle_lines: Vec<String>,
    pub qualities: Vec<QualityInfo>,
    pub active_quality: Option<usize>,
    pub error: Option<String>,
}

/// Controller for hardware-accelerated MP4, MKV, `WebM`, and (with `streaming`)
/// HTTP(S)/HLS video playback backed by a [`FrameSink`].
///
/// Frames are pushed directly from a background decode thread into `FrameSink`
/// without rebuilding views; display rotation metadata is applied on the GPU via
/// [`Transform`]. Clones share the same underlying playback worker.
#[derive(Clone)]
pub struct VideoPlayer(Rc<VideoPlayerInner>);

struct VideoPlayerInner {
    sink: FrameSink,
    transform: RefCell<Transform>,
    shared: Arc<SharedState>,
    commands: Arc<Mutex<Sender<Command>>>,
    worker: RefCell<Option<JoinHandle<()>>>,
    media_name: String,
    inhibitor: Arc<inhibit::SleepInhibitor>,
    metadata: Arc<Mutex<(VideoMetadata, u64)>>,
    mpris: RefCell<Option<mpris::MprisHandle>>,
    controls: RefCell<controls::ControlsAutoHide>,
    #[cfg(feature = "streaming")]
    app_qualities: Option<stream::AppQualities>,
    #[cfg(feature = "streaming")]
    swap_gen: Cell<u64>,
    #[cfg(feature = "streaming")]
    cancel_reader: RefCell<Option<meridian_media::stream::http::StreamCancel>>,
}

struct WorkerHandle {
    commands: Sender<Command>,
    worker: JoinHandle<()>,
    #[cfg(feature = "streaming")]
    cancel_reader: Option<meridian_media::stream::http::StreamCancel>,
}

impl VideoPlayerInner {
    fn new(
        sink: FrameSink,
        transform: Transform,
        shared: Arc<SharedState>,
        handle: WorkerHandle,
        media_name: String,
        #[cfg(feature = "streaming")] app_qualities: Option<stream::AppQualities>,
    ) -> Rc<Self> {
        let inhibitor = Arc::new(inhibit::SleepInhibitor::new(
            Arc::clone(&shared),
            media_name.clone(),
        ));
        Rc::new(Self {
            sink,
            transform: RefCell::new(transform),
            shared,
            commands: Arc::new(Mutex::new(handle.commands)),
            worker: RefCell::new(Some(handle.worker)),
            media_name,
            inhibitor,
            metadata: Arc::new(Mutex::new((VideoMetadata::default(), 0))),
            mpris: RefCell::new(None),
            controls: RefCell::new(controls::ControlsAutoHide::new()),
            #[cfg(feature = "streaming")]
            app_qualities,
            #[cfg(feature = "streaming")]
            swap_gen: Cell::new(0),
            #[cfg(feature = "streaming")]
            cancel_reader: RefCell::new(handle.cancel_reader),
        })
    }

    fn state(&self) -> VideoState {
        let position_ms = self
            .shared
            .scrub_position_ms()
            .unwrap_or_else(|| self.shared.position_ms.load(Ordering::Acquire));
        let position = Duration::from_millis(position_ms);
        let coded_size = *self
            .shared
            .coded_size
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (audio_tracks, active_audio_track, qualities, active_quality) = {
            let catalog = self
                .shared
                .catalog
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (
                catalog.audio_tracks.clone(),
                catalog.active_audio_track,
                catalog.qualities.clone(),
                catalog.active_quality,
            )
        };
        let (subtitle_tracks, active_subtitle_track, subtitle_lines) =
            self.shared.subtitle_snapshot(position);
        VideoState {
            playing: self.shared.playing.load(Ordering::Acquire),
            ended: self.shared.ended.load(Ordering::Acquire),
            buffering: self.shared.buffering.load(Ordering::Acquire),
            buffered: Duration::from_millis(self.shared.buffered_ms.load(Ordering::Acquire)),
            muted: self.shared.muted.load(Ordering::Acquire),
            volume: self.shared.volume(),
            rate: self.shared.rate(),
            has_audio: self.shared.has_audio.load(Ordering::Acquire),
            position,
            duration: Duration::from_millis(self.shared.duration_ms.load(Ordering::Acquire)),
            coded_size,
            transform: *self.transform.borrow(),
            audio_tracks,
            active_audio_track,
            subtitle_tracks,
            active_subtitle_track,
            subtitle_lines,
            qualities,
            active_quality,
            error: self.shared.error_message(),
        }
    }

    fn show_controls_and_cancel(&self) {
        let was_hidden = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            controls.hidden = false;
            controls.scrubbing = false;
            controls.cancel();
            was_hidden
        };
        if was_hidden {
            self.shared.signal();
        }
    }

    fn note_controls_activity(self: &Rc<Self>) {
        let was_hidden = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            controls.hidden = false;
            controls.cancel();
            if !controls.is_held() && controls::ControlsAutoHide::can_auto_hide(&self.state()) {
                let delay = controls.delay;
                controls.timer = Some(arm_controls_hide_timer(self, delay));
            }
            was_hidden
        };
        if was_hidden {
            self.shared.signal();
        }
    }

    fn update_controls_hold(self: &Rc<Self>, update: impl FnOnce(&mut controls::ControlsAutoHide)) {
        let revealed = {
            let mut controls = self.controls.borrow_mut();
            let was_hidden = controls.hidden;
            let was_held = controls.is_held();
            update(&mut controls);
            if controls.is_held() {
                controls.hidden = false;
                controls.cancel();
            } else if (was_held || controls.timer.is_none())
                && !controls.hidden
                && controls::ControlsAutoHide::can_auto_hide(&self.state())
            {
                let delay = controls.delay;
                controls.timer = Some(arm_controls_hide_timer(self, delay));
            }
            was_hidden && !controls.hidden
        };
        if revealed {
            self.shared.signal();
        }
    }

    fn sync_controls_visibility(self: &Rc<Self>, state: &VideoState) -> bool {
        let mut controls = self.controls.borrow_mut();
        if !controls::ControlsAutoHide::can_auto_hide(state) || controls.is_held() {
            controls.hidden = false;
            controls.cancel();
            return true;
        }
        if !controls.hidden && controls.timer.is_none() {
            let delay = controls.delay;
            controls.timer = Some(arm_controls_hide_timer(self, delay));
        }
        !controls.hidden
    }

    fn mpris_context(&self) -> mpris::MprisContext {
        mpris::MprisContext {
            shared: Arc::clone(&self.shared),
            commands: Arc::clone(&self.commands),
            inhibitor: Arc::clone(&self.inhibitor),
            metadata: Arc::clone(&self.metadata),
            media_name: self.media_name.clone(),
        }
    }
}

impl PartialEq for VideoPlayer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for VideoPlayer {}

impl Hash for VideoPlayer {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for VideoPlayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let coded_size = *self
            .0
            .shared
            .coded_size
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("VideoPlayer")
            .field("coded_size", &coded_size)
            .field("transform", &*self.0.transform.borrow())
            .finish()
    }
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
        let (index, file) = meridian_loop::off_thread(move || MediaIndex::open(&path))
            .await
            .map_err(|_| {
                VideoError::Io(Arc::new(io::Error::other(
                    "video index loader thread panicked",
                )))
            })?
            .map_err(|err| VideoError::Media(ArcError::new(err)))?;
        Self::from_stream(index, file, &media_name, sink, None, Duration::ZERO)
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
        let (index, file) =
            MediaIndex::open(path).map_err(|err| VideoError::Media(ArcError::new(err)))?;
        let media_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Video")
            .to_owned();
        Self::from_stream(index, file, &media_name, sink, notify, Duration::ZERO)
    }

    /// Opens an HTTP(S) range MP4/MKV stream or unencrypted HLS (`.m3u8`)
    /// playlist into `sink` without blocking the UI thread.
    ///
    /// Supports custom headers, mirror failover, resume seek
    /// ([`StreamOptions::start_at`]), HLS variants/renditions, and app-supplied
    /// quality choices ([`StreamOptions::qualities`]).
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
        let source = stream::build_source(url, options.mirrors.clone(), options.headers.clone());
        let opened = meridian_loop::off_thread(move || stream::open_remote_source(source))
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
        match opened {
            stream::OpenedStream::Container { index, reader } => open_container_player(
                index,
                reader,
                media_name,
                options,
                initial_app_q,
                app_qualities,
                sink,
            ),
            stream::OpenedStream::Hls { stream } => open_hls_player(
                *stream,
                media_name,
                options,
                initial_app_q,
                app_qualities,
                sink,
            ),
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
                cancel_reader: None,
            },
            media_name.to_owned(),
            #[cfg(feature = "streaming")]
            None,
        )))
    }

    fn send_cmd(&self, cmd: Command) {
        let _ = self
            .0
            .commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(cmd);
    }

    /// Whether the overlaid transport controls are currently visible rather than
    /// auto-hidden during idle playback.
    pub fn controls_visible(&self) -> bool {
        !self.0.controls.borrow().hidden
    }

    /// Starts or resumes playback.
    pub fn play(&self) {
        self.0.shared.stopped.store(false, Ordering::Release);
        self.0.inhibitor.ensure_started();
        self.0.note_controls_activity();
        self.send_cmd(Command::Play);
    }

    /// Pauses playback at the current frame.
    pub fn pause(&self) {
        self.0.shared.stopped.store(false, Ordering::Release);
        self.0.show_controls_and_cancel();
        self.send_cmd(Command::Pause);
    }

    /// Stops playback immediately and asks the decode worker thread to exit.
    pub fn stop(&self) {
        self.0.shared.playing.store(false, Ordering::Release);
        self.0.shared.buffering.store(false, Ordering::Release);
        self.0.shared.stopped.store(true, Ordering::Release);
        self.0.show_controls_and_cancel();
        self.0.shared.signal();
        self.send_cmd(Command::Stop);
    }

    /// Toggles between playing and paused states.
    pub fn toggle_play(&self) {
        if self.0.shared.playing.load(Ordering::Acquire) {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Previews a scrub position while dragging the seek bar without seeking the
    /// underlying decoder until [`Self::seek`] is called.
    pub fn scrub(&self, position: Duration) {
        self.0.update_controls_hold(|controls| {
            controls.scrubbing = true;
        });
        let _ = self.0.shared.set_scrub(position);
    }

    /// Seeks to `position` (clamped to the video's duration).
    pub fn seek(&self, position: Duration) {
        self.0.update_controls_hold(|controls| {
            controls.scrubbing = false;
        });
        self.0.note_controls_activity();
        // Hold the target position in `scrub` until the worker finishes `seek_to`
        // so the seek bar does not snap back to the pre-seek timestamp mid-decode.
        let generation = self.0.shared.set_scrub(position);
        self.send_cmd(Command::Seek(position, generation));
    }

    /// Mutes or unmutes audio playback without altering [`Self::volume`].
    pub fn set_muted(&self, muted: bool) {
        self.0.note_controls_activity();
        self.send_cmd(Command::SetMuted(muted));
    }

    /// Toggles audio mute.
    pub fn toggle_mute(&self) {
        let muted = self.0.shared.muted.load(Ordering::Acquire);
        self.set_muted(!muted);
    }

    /// Sets audio volume in `0.0..=1.0`, independent of mute state.
    pub fn set_volume(&self, volume: f32) {
        self.0.note_controls_activity();
        let clamped = self.0.shared.set_volume(volume);
        self.send_cmd(Command::SetVolume(clamped));
    }

    /// Current audio volume in `0.0..=1.0`.
    pub fn volume(&self) -> f32 {
        self.0.shared.volume()
    }

    /// Sets playback speed clamped to [`PLAYBACK_RATES`] (`0.5..=2.0`).
    pub fn set_rate(&self, rate: f32) {
        self.0.note_controls_activity();
        let clamped = self.0.shared.set_rate(rate);
        self.send_cmd(Command::SetRate(clamped));
    }

    /// Current playback speed in [`PLAYBACK_RATES`].
    pub fn rate(&self) -> f32 {
        self.0.shared.rate()
    }

    /// Selects an audio track by its index in [`VideoState::audio_tracks`].
    pub fn select_audio_track(&self, index: usize) {
        self.0.note_controls_activity();
        self.send_cmd(Command::SelectAudioTrack(index));
    }

    /// Parses `WebVTT` or `SubRip` subtitle text and adds it as a track, returning
    /// its track index. The first added track becomes active automatically.
    ///
    /// # Errors
    /// When the subtitle text exceeds parser bounds or is malformed `WebVTT`.
    pub fn add_subtitles(
        &self,
        text: &str,
        label: impl Into<String>,
        language: Option<String>,
    ) -> Result<usize, VideoError> {
        let index = self
            .0
            .shared
            .subtitles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .add_parsed(text, label.into(), language)?;
        self.0.shared.signal();
        Ok(index)
    }

    /// Selects a subtitle track by its index, or `None` to hide subtitles.
    pub fn select_subtitle_track(&self, index: Option<usize>) {
        self.0.note_controls_activity();
        let changed = self
            .0
            .shared
            .subtitles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .select(index);
        if changed {
            self.0.shared.signal();
        }
    }

    /// Fetches and parses a remote `WebVTT` or `SubRip` subtitle file over
    /// HTTP(S) without blocking the UI thread and registers it as a track.
    ///
    /// # Errors
    /// When fetching fails or the subtitle file exceeds parser bounds.
    #[cfg(feature = "streaming")]
    pub async fn add_subtitle_url(
        &self,
        source: StreamSource,
        label: impl Into<String>,
        language: Option<String>,
    ) -> Result<usize, VideoError> {
        let subtitles = meridian_loop::off_thread(move || stream::fetch_remote_subtitles(&source))
            .await
            .map_err(|_| stream::off_thread_io_error())??;
        let index = self
            .0
            .shared
            .subtitles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .add_subtitles(subtitles, label.into(), language);
        self.0.shared.signal();
        Ok(index)
    }

    /// Switches playback quality to `index` in [`VideoState::qualities`],
    /// preserving the current playback position and play/pause state.
    #[cfg(feature = "streaming")]
    pub fn select_quality(&self, index: usize) {
        self.0.note_controls_activity();
        if let Some(app_q) = &self.0.app_qualities {
            self.swap_app_quality(app_q, index);
            return;
        }
        self.send_cmd(Command::SelectQuality(index));
    }

    #[cfg(feature = "streaming")]
    fn swap_app_quality(&self, app_q: &stream::AppQualities, index: usize) {
        let Some(opt) = app_q.options.get(index) else {
            return;
        };
        let state = self.state();
        if state.active_quality == Some(index) {
            return;
        }
        let swap_id = self.0.swap_gen.get().wrapping_add(1);
        self.0.swap_gen.set(swap_id);
        self.0.shared.set_buffering(true, state.position);
        self.0
            .shared
            .catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_quality = Some(index);
        self.0.shared.signal();

        let source =
            stream::build_source(opt.url.clone(), opt.mirrors.clone(), app_q.headers.clone());
        let media_name = app_q.media_name.clone();
        let weak: Weak<VideoPlayerInner> = Rc::downgrade(&self.0);
        meridian_loop::spawn(async move {
            let opened =
                meridian_loop::off_thread(move || stream::open_remote_source(source)).await;
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if inner.swap_gen.get() != swap_id {
                return;
            }
            let opened = match opened {
                Ok(Ok(opened)) => opened,
                Ok(Err(error)) => {
                    inner.shared.set_error(error.to_string());
                    return;
                }
                Err(_) => {
                    inner
                        .shared
                        .set_error(stream::off_thread_io_error().to_string());
                    return;
                }
            };
            install_swapped_stream(&inner, opened, media_name, state.position, state.playing);
        });
    }

    /// Registers this player on the session D-Bus under `org.mpris.MediaPlayer2`
    /// and `org.mpris.MediaPlayer2.Player`.
    ///
    /// Gracefully no-ops when no session bus is reachable. Replacing an active
    /// registration unregisters the previous name first.
    pub fn enable_mpris(&self, identity: MprisIdentity) {
        *self.0.mpris.borrow_mut() = None;
        let (handle, _) = mpris::MprisHandle::start(self.0.mpris_context(), identity, None);
        *self.0.mpris.borrow_mut() = Some(handle);
    }

    /// Sets track metadata advertised over MPRIS (`xesam:title`, `xesam:artist`,
    /// `xesam:album`, `mpris:artUrl`).
    pub fn set_metadata(&self, metadata: VideoMetadata) {
        {
            let mut slot = self
                .0
                .metadata
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            slot.0 = metadata;
            slot.1 = slot.1.wrapping_add(1);
        }
        self.0.shared.signal();
    }

    /// Attaches a private D-Bus connection for sleep inhibition tests.
    #[cfg(feature = "testing")]
    #[doc(hidden)]
    pub fn attach_inhibit_bus(&self, bus: zbus::Connection) {
        self.0.inhibitor.attach_bus(bus);
    }

    /// Starts MPRIS on a private D-Bus connection for tests, returning the claimed bus name.
    #[cfg(feature = "testing")]
    #[doc(hidden)]
    pub fn enable_mpris_on_bus(&self, identity: MprisIdentity, bus: zbus::Connection) -> String {
        *self.0.mpris.borrow_mut() = None;
        let (handle, bus_name) =
            mpris::MprisHandle::start(self.0.mpris_context(), identity, Some(bus));
        *self.0.mpris.borrow_mut() = Some(handle);
        bus_name
    }

    /// Applies a [`VideoEvent`] emitted by [`video_player`] or [`Self::controls`].
    pub fn apply(&self, event: VideoEvent) {
        match event {
            VideoEvent::TogglePlay => self.toggle_play(),
            VideoEvent::Scrub(position) => self.scrub(position),
            VideoEvent::Seek(position) => self.seek(position),
            VideoEvent::ToggleMute => self.toggle_mute(),
            VideoEvent::SetVolume(volume) => self.set_volume(volume),
            VideoEvent::SetRate(rate) => self.set_rate(rate),
            VideoEvent::SelectAudioTrack(index) => self.select_audio_track(index),
            VideoEvent::SelectSubtitleTrack(index) => self.select_subtitle_track(index),
            VideoEvent::SelectQuality(index) => {
                #[cfg(feature = "streaming")]
                self.select_quality(index);
                #[cfg(not(feature = "streaming"))]
                let _ = index;
            }
        }
    }

    /// Subscribes to playback state snapshots whenever position, play/pause,
    /// buffering, track selection, end-of-stream, or error state changes.
    pub fn updates(&self) -> Subscription<VideoState> {
        Subscription::new(self.clone(), watch_updates)
    }

    /// Current playback state snapshot.
    pub fn state(&self) -> VideoState {
        self.0.state()
    }

    /// The underlying [`FrameSink`] displaying decoded video frames.
    pub fn sink(&self) -> &FrameSink {
        &self.0.sink
    }

    /// Display rotation parsed from the container metadata.
    pub fn transform(&self) -> Transform {
        *self.0.transform.borrow()
    }

    /// Video picture surface alone (`FrameFit::Contain` + GPU `tkhd` rotation),
    /// suitable as the stage of a [`crate::Lightbox`].
    #[track_caller]
    pub fn surface<M>(&self) -> View<M> {
        frame_sink_contain(&self.0.sink)
            .image_transform(self.transform())
            .expand()
    }

    /// Timed subtitle cue overlay positioned over the bottom of the stage, or
    /// `None` when no cue is active at the current playback position.
    #[track_caller]
    pub fn subtitle_overlay<M>(&self) -> Option<View<M>> {
        let state = self.state();
        subtitles::subtitle_overlay(&state.subtitle_lines)
    }

    /// Compact floating transport controls (play/pause, buffering indicator,
    /// elapsed time, seek bar, total duration, mute toggle, volume slider,
    /// speed selector, and track/subtitle/quality popovers when options exist),
    /// suitable for [`crate::Lightbox::bottom`].
    #[track_caller]
    pub fn controls<M: Clone + 'static>(&self, map: impl Fn(VideoEvent) -> M + 'static) -> View<M> {
        controls::controls_view(&self.state(), map)
    }
}

impl Drop for VideoPlayerInner {
    fn drop(&mut self) {
        *self.mpris.borrow_mut() = None;
        self.inhibitor.shutdown();
        self.shared.advance_worker_gen();
        #[cfg(feature = "streaming")]
        if let Some(cancel) = self.cancel_reader.borrow_mut().take() {
            cancel.cancel();
        }
        let _ = self
            .commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Command::Stop);
        // Detach instead of joining on the UI main loop: the worker may be
        // waiting on main-loop dmabuf release callbacks or PipeWire teardown.
        drop(self.worker.borrow_mut().take());
    }
}

fn spawn_container_worker<R: MediaStream>(
    index: MediaIndex,
    stream: R,
    pusher: crate::FramePusher,
    shared: Arc<SharedState>,
    options: worker::RunOptions,
) -> Result<(Sender<Command>, JoinHandle<()>), VideoError> {
    let (commands, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("meridian-media".to_owned())
        .spawn(move || worker::run(index, stream, pusher, shared, rx, options))?;
    Ok((commands, worker))
}

#[cfg(feature = "streaming")]
fn spawn_hls_worker(
    hls: meridian_media::stream::hls::HlsStream,
    pusher: crate::FramePusher,
    shared: Arc<SharedState>,
    options: stream::HlsRunOptions,
) -> Result<(Sender<Command>, JoinHandle<()>), VideoError> {
    let (commands, rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("meridian-hls".to_owned())
        .spawn(move || stream::run_hls(hls, pusher, shared, rx, options))?;
    Ok((commands, worker))
}

#[cfg(feature = "streaming")]
fn open_container_player(
    index: MediaIndex,
    reader: meridian_media::stream::http::HttpReader,
    media_name: String,
    options: &StreamOptions,
    initial_app_q: Option<usize>,
    app_qualities: Option<stream::AppQualities>,
    sink: FrameSink,
) -> Result<VideoPlayer, VideoError> {
    if index.video.samples.is_empty() {
        return Err(VideoError::NoFrames);
    }
    let coded_size = (index.video.width, index.video.height);
    let transform =
        Transform::from_wire(index.video.orientation.transform_wire()).unwrap_or_default();
    let qualities = stream::quality_infos_from_options(&options.qualities);
    let shared = Arc::new(SharedState::new(
        coded_size,
        index.duration(),
        describe_audio_tracks(&index.audio),
        qualities,
        None,
    ));
    shared
        .catalog
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active_quality = initial_app_q;
    let cancel_reader = reader.cancel_handle();
    let worker_gen = shared.active_worker_gen();
    let (commands, worker) = spawn_container_worker(
        index,
        reader,
        sink.pusher(),
        Arc::clone(&shared),
        worker::RunOptions {
            media_name: media_name.clone(),
            start_at: options.start_at,
            auto_play: false,
            worker_gen,
        },
    )?;
    Ok(VideoPlayer(VideoPlayerInner::new(
        sink,
        transform,
        shared,
        WorkerHandle {
            commands,
            worker,
            cancel_reader: Some(cancel_reader),
        },
        media_name,
        app_qualities,
    )))
}

#[cfg(feature = "streaming")]
fn open_hls_player(
    hls: meridian_media::stream::hls::HlsStream,
    media_name: String,
    options: &StreamOptions,
    initial_app_q: Option<usize>,
    app_qualities: Option<stream::AppQualities>,
    sink: FrameSink,
) -> Result<VideoPlayer, VideoError> {
    let qualities = if options.qualities.is_empty() {
        stream::quality_infos_from_variants(hls.variants())
    } else {
        stream::quality_infos_from_options(&options.qualities)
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
    if let Some(active) = initial_app_q {
        shared
            .catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_quality = Some(active);
    }
    let worker_gen = shared.active_worker_gen();
    let (commands, worker) = spawn_hls_worker(
        hls,
        sink.pusher(),
        Arc::clone(&shared),
        stream::HlsRunOptions {
            media_name: media_name.clone(),
            start_at: options.start_at,
            auto_play: false,
            worker_gen,
        },
    )?;
    Ok(VideoPlayer(VideoPlayerInner::new(
        sink,
        Transform::Normal,
        shared,
        WorkerHandle {
            commands,
            worker,
            cancel_reader: None,
        },
        media_name,
        app_qualities,
    )))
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
    match opened {
        stream::OpenedStream::Container { index, reader } => {
            *inner.transform.borrow_mut() =
                Transform::from_wire(index.video.orientation.transform_wire()).unwrap_or_default();
            *inner
                .shared
                .coded_size
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = (index.video.width, index.video.height);
            let dur_ms = u64::try_from(index.duration().as_millis()).unwrap_or(u64::MAX);
            inner.shared.duration_ms.store(dur_ms, Ordering::Release);
            inner
                .shared
                .catalog
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .audio_tracks = describe_audio_tracks(&index.audio);
            let cancel_reader = Some(reader.cancel_handle());
            let (commands, worker) = spawn_container_worker(
                index,
                reader,
                inner.sink.pusher(),
                Arc::clone(&inner.shared),
                worker::RunOptions {
                    media_name,
                    start_at,
                    auto_play,
                    worker_gen,
                },
            )?;
            Ok(WorkerHandle {
                commands,
                worker,
                cancel_reader,
            })
        }
        stream::OpenedStream::Hls { stream: hls } => {
            *inner.transform.borrow_mut() = Transform::Normal;
            let dur_ms = u64::try_from(hls.duration().as_millis()).unwrap_or(u64::MAX);
            inner.shared.duration_ms.store(dur_ms, Ordering::Release);
            let (commands, worker) = spawn_hls_worker(
                *hls,
                inner.sink.pusher(),
                Arc::clone(&inner.shared),
                stream::HlsRunOptions {
                    media_name,
                    start_at,
                    auto_play,
                    worker_gen,
                },
            )?;
            Ok(WorkerHandle {
                commands,
                worker,
                cancel_reader: None,
            })
        }
    }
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
    if let Some(cancel) = inner.cancel_reader.borrow_mut().take() {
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
            *inner.cancel_reader.borrow_mut() = handle.cancel_reader;
            inner.shared.set_buffering(false, start_at);
            inner.shared.signal();
        }
        Err(error) => inner.shared.set_error(error.to_string()),
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "Subscription::new requires an Option<Box<dyn Any>> starter"
)]
fn watch_updates(player: VideoPlayer, sender: AppSender<VideoState>) -> Option<Box<dyn Any>> {
    let (tx, rx) = async_channel::bounded::<()>(1);
    player
        .0
        .shared
        .watchers
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(tx);
    let task = meridian_loop::Task::start(async move {
        while rx.recv().await.is_ok() {
            sender.send(player.state());
        }
    });
    Some(Box::new(task))
}

fn arm_controls_hide_timer(inner: &Rc<VideoPlayerInner>, delay: Duration) -> meridian_loop::Source {
    let weak = Rc::downgrade(inner);
    meridian_loop::after(delay, move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let hid = {
            let mut controls = inner.controls.borrow_mut();
            controls.timer = None;
            if controls.is_held() || !controls::ControlsAutoHide::can_auto_hide(&inner.state()) {
                false
            } else if !controls.hidden {
                controls.hidden = true;
                true
            } else {
                false
            }
        };
        if hid {
            inner.shared.signal();
        }
    })
}

struct ControlsMount {
    inner: Weak<VideoPlayerInner>,
    armed: Cell<bool>,
}

impl PartialEq for ControlsMount {
    fn eq(&self, other: &Self) -> bool {
        self.inner.ptr_eq(&other.inner)
    }
}

impl Drop for ControlsMount {
    fn drop(&mut self) {
        if self.armed.get()
            && let Some(inner) = self.inner.upgrade()
        {
            inner.controls.borrow_mut().reset_on_unmount();
        }
    }
}

fn mount_controls_guard<M>(mount: &ControlsMount) -> View<M> {
    mount.armed.set(true);
    crate::empty()
}

#[track_caller]
fn auto_hide_controls<M: Clone + 'static>(
    inner: &Rc<VideoPlayerInner>,
    state: &VideoState,
    map: &Rc<dyn Fn(VideoEvent) -> M>,
) -> View<M> {
    // Keep the event mapper pure: controls_view evaluates it eagerly for button
    // messages on every rebuild, while VideoPlayer::apply records real activity.
    let controls_map = Rc::clone(map);
    let hover_inner = Rc::clone(inner);
    let focus_inner = Rc::clone(inner);
    let mut bar = controls::controls_view(state, move |event| controls_map(event))
        .align(Align::Fill, Align::End)
        .margin(Insets::all(12.0))
        .on_pointer_direct(move |event| {
            let hovered = !matches!(event, PointerEvent::Leave);
            hover_inner.update_controls_hold(|c| c.hovered = hovered);
            false
        })
        .fade_transition(Spring::QUICK)
        .key("video-controls");
    bar.run_mut().focus = Some(Rc::new(move |focused| {
        focus_inner.update_controls_hold(|c| c.focused = focused);
    }));
    bar
}

/// Complete video player widget combining [`VideoPlayer::surface`], timed
/// subtitle cues, overlaid floating transport controls that auto-hide after
/// idle playback, and non-conflicting keyboard shortcuts (`Space` play/pause,
/// `m` mute, `Left`/`Right` seek ±5 s, `Up`/`Down` volume ±5%).
#[track_caller]
pub fn video_player<M: Clone + 'static>(
    player: &VideoPlayer,
    map: impl Fn(VideoEvent) -> M + 'static,
) -> View<M> {
    let state = player.state();
    let visible = player.0.sync_controls_visibility(&state);
    let map: Rc<dyn Fn(VideoEvent) -> M> = Rc::new(map);
    let back = state.position.saturating_sub(KEYBOARD_SEEK_STEP);
    let forward = (state.position + KEYBOARD_SEEK_STEP).min(state.duration);
    let louder = (state.volume + KEYBOARD_VOLUME_STEP).clamp(0.0, 1.0);
    let quieter = (state.volume - KEYBOARD_VOLUME_STEP).clamp(0.0, 1.0);
    let mount_guard = crate::view::memo(
        ControlsMount {
            inner: Rc::downgrade(&player.0),
            armed: Cell::new(false),
        },
        mount_controls_guard,
    )
    .key("video-controls-mount");
    let controls = visible.then(|| auto_hide_controls(&player.0, &state, &map));
    let subs = subtitles::subtitle_overlay(&state.subtitle_lines);
    let pointer_inner = Rc::clone(&player.0);
    let touch_inner = Rc::clone(&player.0);
    let key_inner = Rc::clone(&player.0);
    let mut view: View<M> = crate::overlay![player.surface(), mount_guard, ..subs, ..controls]
        .expand()
        .on_pointer_direct(move |event| {
            if !matches!(event, PointerEvent::Leave) {
                pointer_inner.note_controls_activity();
            }
            false
        })
        .on_key_direct(move |keystroke| {
            if keystroke.pressed {
                key_inner.note_controls_activity();
            }
            false
        })
        .shortcut("Space", map(VideoEvent::TogglePlay))
        .shortcut("m", map(VideoEvent::ToggleMute))
        .shortcut("Left", map(VideoEvent::Seek(back)))
        .shortcut("Right", map(VideoEvent::Seek(forward)))
        .into();
    view.run_mut().touch_activity = Some(Rc::new(move || {
        touch_inner.note_controls_activity();
    }));
    if state.has_audio {
        view.shortcut("Up", map(VideoEvent::SetVolume(louder)))
            .shortcut("Down", map(VideoEvent::SetVolume(quieter)))
    } else {
        view
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use meridian_style::{Choices, Style};

    use super::*;
    use crate::{
        App, Body, Context, Page, button,
        input::Fingers,
        testing::AppDriver,
        view::{Finger, Key, Modifiers},
    };

    const SHORT_HIDE_DELAY: Duration = Duration::from_millis(30);

    fn test_player() -> VideoPlayer {
        let shared = Arc::new(SharedState::new(
            (640, 360),
            Duration::from_secs(45),
            vec![AudioTrackInfo {
                index: 0,
                label: "English".to_owned(),
                language: Some("en".to_owned()),
                codec: "AAC".to_owned(),
                channels: 2,
            }],
            Vec::new(),
            None,
        ));
        let (tx, _rx) = mpsc::channel();
        let worker = thread::spawn(|| {});
        let inner = VideoPlayerInner::new(
            FrameSink::headless(),
            Transform::Normal,
            shared,
            WorkerHandle {
                commands: tx,
                worker,
                #[cfg(feature = "streaming")]
                cancel_reader: None,
            },
            "Test".to_owned(),
            #[cfg(feature = "streaming")]
            None,
        );
        inner.controls.borrow_mut().delay = SHORT_HIDE_DELAY;
        VideoPlayer(inner)
    }

    fn set_playback(
        player: &VideoPlayer,
        playing: bool,
        ended: bool,
        buffering: bool,
        error: Option<&str>,
    ) {
        player.0.shared.playing.store(playing, Ordering::Release);
        player.0.shared.ended.store(ended, Ordering::Release);
        player
            .0
            .shared
            .buffering
            .store(buffering, Ordering::Release);
        if let Some(message) = error {
            player.0.shared.set_error(message.to_owned());
        } else {
            player.0.shared.clear_error();
            player.0.shared.signal();
        }
    }

    fn spin_driver(driver: &mut AppDriver<AutoHideApp>, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            driver.settle();
            thread::sleep(Duration::from_millis(5));
        }
        driver.settle();
    }

    #[derive(Clone)]
    enum AutoHideMsg {
        Video(VideoEvent),
        State,
        Outside,
        SetMounted(bool),
    }

    struct AutoHideApp {
        player: VideoPlayer,
        mounted: bool,
    }

    impl App for AutoHideApp {
        type Message = AutoHideMsg;

        fn update(&mut self, message: AutoHideMsg) {
            match message {
                AutoHideMsg::Video(event) => self.player.apply(event),
                AutoHideMsg::State | AutoHideMsg::Outside => {}
                AutoHideMsg::SetMounted(mounted) => self.mounted = mounted,
            }
        }

        fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<AutoHideMsg>> {
            vec![self.player.updates().map(|_| AutoHideMsg::State)]
        }

        fn body(&self, _cx: &Context) -> Body<AutoHideMsg> {
            let content: View<AutoHideMsg> = if self.mounted {
                crate::column![
                    button("Outside").on_press(AutoHideMsg::Outside),
                    video_player(&self.player, AutoHideMsg::Video).expand(),
                ]
                .expand()
                .into()
            } else {
                button("Outside").on_press(AutoHideMsg::Outside).into()
            };
            Body::page(Page::new(content).title("Player"))
        }
    }

    fn keyed_bounds<M>(
        root: &crate::tree::Node<M>,
        name: &'static str,
    ) -> Option<(f32, f32, f32, f32)> {
        fn find_key<M>(node: &crate::tree::Node<M>, key: Key) -> Option<&crate::tree::Node<M>> {
            if node.key == Some(key) {
                return Some(node);
            }
            node.children
                .iter()
                .filter(|child| node.shown.shows(child))
                .find_map(|child| find_key(child, key))
        }
        let id = find_key(root, Key::of(name)).and_then(crate::input::id_of)?;
        let (node, frame) = crate::input::find(root, id, crate::input::Frame::SURFACE)?;
        Some((frame.x, frame.y, node.place.width, node.place.height))
    }

    fn spin_loop(event_loop: &mut meridian_loop::Loop, duration: Duration) {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            event_loop
                .turn(Some(Duration::from_millis(5)))
                .expect("loop turns");
        }
    }

    #[test]
    fn controls_stay_visible_when_paused_loading_ended_or_errored() {
        let player = test_player();
        let tracked = player.clone();
        let mut driver = AppDriver::new(move |_| AutoHideApp {
            player: tracked,
            mounted: true,
        });

        for (label, playing, ended, buffering, error, expected_button) in [
            ("paused", false, false, false, None, "Play"),
            ("buffering", true, false, true, None, "Pause"),
            ("ended", false, true, false, None, "Replay"),
            (
                "errored",
                false,
                false,
                false,
                Some("decode failed"),
                "Play",
            ),
        ] {
            set_playback(&player, playing, ended, buffering, error);
            spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
            assert!(
                driver.shows(expected_button),
                "{label}: controls must stay visible"
            );
            assert!(
                player.0.controls.borrow().timer.is_none(),
                "{label}: idle hide timer must not stay armed"
            );
        }
        // Even if playing stays true alongside an error, auto-hide stays disabled.
        player.0.shared.set_error("stream error".to_owned());
        player.0.shared.playing.store(true, Ordering::Release);
        player.0.shared.signal();
        spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
        assert!(driver.shows("Pause"));
        assert!(player.0.controls.borrow().timer.is_none());
    }

    #[test]
    fn controls_auto_hide_while_playing_and_reappear_on_key_or_pause() {
        let player = test_player();
        let tracked = player.clone();
        let mut driver = AppDriver::new(move |_| AutoHideApp {
            player: tracked,
            mounted: true,
        });

        set_playback(&player, true, false, false, None);
        driver.settle();
        assert!(driver.shows("Pause"), "controls start visible when playing");

        driver.run_until("controls auto-hide after idle", |app| !app.shows("Pause"));
        assert!(
            player.0.controls.borrow().timer.is_none(),
            "hide timer must be cleared once hidden"
        );

        driver.shortcut("Right");
        assert!(
            driver.shows("Pause"),
            "keyboard shortcut must immediately reveal controls"
        );
        driver.run_until("controls hide again after key idle", |app| {
            !app.shows("Pause")
        });

        player.pause();
        set_playback(&player, false, false, false, None);
        driver.settle();
        assert!(
            driver.shows("Play"),
            "pausing must immediately restore controls"
        );
        assert!(player.0.controls.borrow().timer.is_none());
    }

    #[test]
    fn controls_stay_visible_while_focused_or_scrubbing() {
        let player = test_player();
        let tracked = player.clone();
        let mut driver = AppDriver::new(move |_| AutoHideApp {
            player: tracked,
            mounted: true,
        });

        set_playback(&player, true, false, false, None);
        driver.settle();
        driver.focus("Pause");
        spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
        assert!(
            driver.shows("Pause"),
            "controls must stay visible while a control has keyboard focus"
        );

        driver.focus("Outside");
        driver.run_until("controls hide after focus leaves", |app| {
            !app.shows("Pause")
        });

        player.scrub(Duration::from_secs(10));
        driver.settle();
        assert!(driver.shows("Pause"), "scrubbing must show controls");
        spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
        assert!(
            driver.shows("Pause"),
            "controls must stay visible while scrubbing"
        );

        player.seek(Duration::from_secs(10));
        driver.run_until("controls hide after seek finishes", |app| {
            !app.shows("Pause")
        });
    }

    fn build_stage_player(player: &VideoPlayer, style: &Style) -> crate::tree::Node<&'static str> {
        let view: View<&'static str> = crate::overlay![
            crate::empty().expand().on_press("stage"),
            video_player(player, |_| "video"),
        ]
        .expand()
        .into();
        crate::draw::drawn(view.styled_in(style), 640.0, 360.0)
    }

    fn send_input<M: Clone>(
        fingers: &mut Fingers,
        root: &mut crate::tree::Node<M>,
        input: &crate::seat::Input,
    ) -> Vec<M> {
        let now = Instant::now();
        let mut told = Vec::new();
        fingers.take(root, input, now, now, &mut told, &mut Vec::new());
        told
    }

    #[test]
    fn controls_stay_visible_while_hovered_and_pass_clicks_when_hidden() {
        let mut event_loop = meridian_loop::Loop::new().expect("loop");
        let style = Style::new(Choices::default());
        let player = test_player();
        set_playback(&player, true, false, false, None);

        let mut root = build_stage_player(&player, &style);
        let (cx, cy, cw, ch) = keyed_bounds(&root, "video-controls").expect("controls visible");
        let controls_pt = (cx + cw / 2.0, cy + ch / 2.0);
        let mut fingers = Fingers::default();

        send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Moved {
                by: Finger::Pointer,
                x: controls_pt.0,
                y: controls_pt.1,
            },
        );
        spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
        assert!(
            !player.0.controls.borrow().hidden,
            "controls must stay visible while pointer hovers controls bar"
        );

        send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Moved {
                by: Finger::Pointer,
                x: 100.0,
                y: 100.0,
            },
        );
        spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
        assert!(
            player.0.controls.borrow().hidden,
            "controls must auto-hide after pointer leaves controls bar"
        );

        root = build_stage_player(&player, &style);
        assert!(
            keyed_bounds(&root, "video-controls").is_none(),
            "hidden controls must not remain in hit-test tree"
        );
        let mut told = send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Down {
                by: Finger::Pointer,
                x: controls_pt.0,
                y: controls_pt.1,
                keys: Modifiers::default(),
            },
        );
        told.extend(send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Up {
                by: Finger::Pointer,
            },
        ));
        assert_eq!(
            told,
            vec!["stage"],
            "hidden controls must not intercept clicks meant for the stage"
        );
        assert!(
            !player.0.controls.borrow().hidden,
            "clicking while hidden must re-reveal controls"
        );
    }

    #[test]
    fn controls_reappear_on_pointer_move_and_touch_tap() {
        let mut event_loop = meridian_loop::Loop::new().expect("loop");
        let style = Style::new(Choices::default());
        let player = test_player();
        set_playback(&player, true, false, false, None);

        let _initial = build_stage_player(&player, &style);
        spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
        assert!(player.0.controls.borrow().hidden);

        let mut fingers = Fingers::default();
        let mut root = build_stage_player(&player, &style);
        send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Moved {
                by: Finger::Pointer,
                x: 110.0,
                y: 100.0,
            },
        );
        assert!(
            !player.0.controls.borrow().hidden,
            "pointer movement must immediately re-reveal controls"
        );

        spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
        assert!(player.0.controls.borrow().hidden);
        root = build_stage_player(&player, &style);
        send_input(
            &mut fingers,
            &mut root,
            &crate::seat::Input::Down {
                by: Finger::Touch(1),
                x: 100.0,
                y: 100.0,
                keys: Modifiers::default(),
            },
        );
        assert!(
            !player.0.controls.borrow().hidden,
            "touch tap must immediately re-reveal controls"
        );
    }

    #[test]
    fn unmounting_video_player_cancels_hide_timer() {
        let player = test_player();
        let tracked = player.clone();
        let mut driver = AppDriver::new(move |_| AutoHideApp {
            player: tracked,
            mounted: true,
        });

        set_playback(&player, true, false, false, None);
        driver.settle();
        assert!(
            player.0.controls.borrow().timer.is_some(),
            "hide timer must be armed while playing"
        );

        driver.send(AutoHideMsg::SetMounted(false));
        assert!(
            player.0.controls.borrow().timer.is_none(),
            "unmounting video_player must immediately cancel the hide timer"
        );
    }

    #[test]
    fn controls_auto_hide_when_video_player_is_sole_page_child() {
        struct SoloPlayerApp {
            player: VideoPlayer,
        }

        impl App for SoloPlayerApp {
            type Message = AutoHideMsg;

            fn update(&mut self, message: AutoHideMsg) {
                if let AutoHideMsg::Video(event) = message {
                    self.player.apply(event);
                }
            }

            fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<AutoHideMsg>> {
                vec![self.player.updates().map(|_| AutoHideMsg::State)]
            }

            fn body(&self, _cx: &Context) -> Body<AutoHideMsg> {
                Body::page(
                    Page::new(video_player(&self.player, AutoHideMsg::Video).expand())
                        .title("Solo"),
                )
            }
        }

        let player = test_player();
        let tracked = player.clone();
        let mut driver = AppDriver::new(move |_| SoloPlayerApp { player: tracked });

        set_playback(&player, true, false, false, None);
        driver.settle();
        assert!(driver.shows("Pause"), "controls start visible when playing");
        let start = Instant::now();
        let mut tick_ms = 10_u64;
        while start.elapsed() < SHORT_HIDE_DELAY * 6 {
            player.0.shared.set_position(Duration::from_millis(tick_ms));
            player.0.shared.signal();
            tick_ms += 10;
            driver.settle();
            if !driver.shows("Pause") {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let controls = player.0.controls.borrow();
        assert!(
            !driver.shows("Pause"),
            "controls must auto-hide during continuous position ticks: hidden={} hovered={} focused={} scrubbing={} timer={}",
            controls.hidden,
            controls.hovered,
            controls.focused,
            controls.scrubbing,
            controls.timer.is_some()
        );
    }
}
