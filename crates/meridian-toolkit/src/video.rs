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
mod fallback;
mod inhibit;
mod mpris;
mod open;
mod poster;
#[cfg(feature = "streaming")]
mod stream;
mod subtitles;
mod types;
mod widget;
mod worker;

#[cfg(feature = "streaming")]
use std::cell::Cell;
use std::{
    any::Any,
    cell::RefCell,
    fmt,
    hash::{Hash, Hasher},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError, atomic::Ordering, mpsc::Sender},
    thread::JoinHandle,
    time::Duration,
};

use meridian_canvas::Transform;
#[cfg(feature = "streaming")]
pub use meridian_media::stream::http::{StreamHeaders, StreamSource};
pub use meridian_media::{
    clock::{PLAYBACK_RATES, clamp_rate},
    container::VideoCodec,
    decode::{DecodeBuffers, DecodeError, Decoder, Fed, ShmBuffer},
    gpu::{ColorEncoding, Planes, YuvMatrix},
    live::{
        DecodedFrame, EncodedFrame, LiveCodecError, LiveEncoderConfig, LiveVideoDecoder,
        LiveVideoEncoder, supported_live_encoders,
    },
    subtitles::{Cue, SubtitleError, Subtitles},
    vpx::available as vpx_available,
};

#[cfg(feature = "streaming")]
pub use self::stream::{QualityOption, StreamOptions};
#[cfg(test)]
use self::widget::KEYBOARD_SEEK_STEP;
pub use self::{
    mpris::{MprisIdentity, VideoMetadata},
    poster::{PosterFrame, extract_poster, extract_poster_png},
    subtitles::SubtitleTrackInfo,
    types::{AudioTrackInfo, QualityInfo, VideoError, VideoEvent, VideoState},
    widget::video_player,
};
use self::{
    open::WorkerHandle,
    worker::{Command, SharedState},
};
use crate::{
    FrameSink, View,
    sender::Sender as AppSender,
    subscription::Subscription,
    view::{WidgetLayout, WidgetLook, frame_sink_contain},
};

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
    mpris_raise: Arc<Mutex<Option<mpris::RaiseCallback>>>,
    mpris: RefCell<Option<mpris::MprisHandle>>,
    controls: RefCell<controls::ControlsAutoHide>,
    #[cfg(feature = "streaming")]
    app_qualities: Option<stream::AppQualities>,
    #[cfg(feature = "streaming")]
    swap_gen: Cell<u64>,
    #[cfg(feature = "streaming")]
    pending_swap_cancel: RefCell<Option<meridian_media::stream::http::CancelFlag>>,
    #[cfg(feature = "streaming")]
    cancel_readers: RefCell<Vec<meridian_media::stream::http::StreamCancel>>,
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
            mpris_raise: Arc::new(Mutex::new(None)),
            mpris: RefCell::new(None),
            controls: RefCell::new(controls::ControlsAutoHide::new()),
            #[cfg(feature = "streaming")]
            app_qualities,
            #[cfg(feature = "streaming")]
            swap_gen: Cell::new(0),
            #[cfg(feature = "streaming")]
            pending_swap_cancel: RefCell::new(None),
            #[cfg(feature = "streaming")]
            cancel_readers: RefCell::new(handle.cancel_readers),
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

    fn mpris_context(&self) -> mpris::MprisContext {
        mpris::MprisContext {
            shared: Arc::clone(&self.shared),
            commands: Arc::clone(&self.commands),
            inhibitor: Arc::clone(&self.inhibitor),
            metadata: Arc::clone(&self.metadata),
            on_raise: Arc::clone(&self.mpris_raise),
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

    /// Reveals the overlaid transport controls and resets their idle auto-hide
    /// timer.
    pub fn note_controls_activity(&self) {
        self.0.note_controls_activity();
    }

    /// Holds the overlaid transport controls visible while `held` is true, or
    /// releases the hold so idle auto-hide resumes.
    pub fn hold_controls(&self, held: bool) {
        self.0.update_controls_hold(|controls| {
            controls.external_hold = held;
        });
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

    /// Seeks to `position` (clamped to the video's duration when known).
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

    /// Registers a callback invoked when a session controller calls
    /// `org.mpris.MediaPlayer2.Raise`, flipping `CanRaise` to `true`.
    /// Typically forwards a message via [`crate::RemoteSender`] so the app can
    /// call [`crate::Sender::raise`] on the main loop.
    pub fn set_mpris_raise(&self, on_raise: impl Fn() + Send + Sync + 'static) {
        *self
            .0
            .mpris_raise
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(on_raise));
        self.0.shared.signal();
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
        controls::controls_view_held(&self.state(), map, Some(&self.0))
    }
}

impl Drop for VideoPlayerInner {
    fn drop(&mut self) {
        *self.mpris.borrow_mut() = None;
        self.inhibitor.shutdown();
        self.shared.advance_worker_gen();
        #[cfg(feature = "streaming")]
        if let Some(cancel) = self.pending_swap_cancel.borrow_mut().take() {
            cancel.cancel();
        }
        #[cfg(feature = "streaming")]
        for cancel in self.cancel_readers.borrow_mut().drain(..) {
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

#[cfg(test)]
mod tests;
