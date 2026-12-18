//! Background decode, A/V clock synchronization, and frame delivery worker for
//! [`super::VideoPlayer`].

use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Read, Seek},
    os::unix::fs::MetadataExt,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    time::{Duration, Instant},
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    clock::{PlaybackClock, clamp_rate},
    container::MediaIndex,
    decode::{DecodeBuffers, DecodeError, Decoder, Fed, cpu::CpuDecoder, v4l2::V4l2},
    gpu::{Gpu, Planes},
    mp4::AudioTrack,
    video_decode::{Output, VideoDecoder},
};
use rustix::event::{PollFd, PollFlags, poll};

#[cfg(feature = "streaming")]
use super::fallback::{CompanionAudio, combine_buffering};
use super::{
    AudioTrackInfo, QualityInfo, VideoError,
    subtitles::{SubtitleBank, SubtitleTrackInfo},
};
use crate::{
    error::ArcError,
    image::{
        ColorEncoding, FramePusher, OwnedDmabuf, OwnedDmabufPlane, PixelBufferPool,
        return_pixel_buffer, take_pixel_buffer,
    },
};

pub(super) const AUDIO_LEAD_TARGET: Duration = Duration::from_millis(200);
pub(super) const AUDIO_RESYNC_THRESHOLD: Duration = Duration::from_millis(300);
const LATE_DROP_THRESHOLD: Duration = Duration::from_millis(80);
const SLEEP_SLICE: Duration = Duration::from_millis(12);
const NOTIFY_INTERVAL: Duration = Duration::from_millis(200);
const FEED_FULL_POLL_SLICE: Duration = Duration::from_millis(10);
// Bounds waiting for an async hardware decoder to emit its next trailing frame after flush.
const EOF_DRAIN_DEADLINE: Duration = Duration::from_millis(500);
const EOF_POLL_SLICE: Duration = Duration::from_millis(20);
// Ends EOF drain when a driver keeps the fd ready while returning EPIPE/Ok(None) at EOS.
const MAX_EMPTY_EOF_WAKEUPS: u32 = 8;

/// Seekable media byte source for container playback (local file or HTTP range reader).
pub(super) trait MediaStream: Read + Seek + Send + 'static {
    fn buffering_snapshot(&self, _duration: Duration) -> Option<(bool, Duration)> {
        None
    }
}

impl MediaStream for File {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedOutcome {
    Accepted,
    EndOfInput,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TakeOutcome {
    Frame(usize, u64),
    Pending,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PollOutcome {
    NoFd,
    Ready(PollFlags),
    Timeout,
    Failed,
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Play,
    Pause,
    Seek(Duration, u64),
    SetMuted(bool),
    SetVolume(f32),
    SetRate(f32),
    SelectAudioTrack(usize),
    #[cfg(feature = "streaming")]
    SelectQuality(usize),
    Stop,
}

#[derive(Default)]
pub(super) struct ScrubState {
    position_ms: Option<u64>,
    generation: u64,
}

pub(super) struct TrackCatalog {
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub active_audio_track: Option<usize>,
    pub qualities: Vec<QualityInfo>,
    pub active_quality: Option<usize>,
}

pub(super) struct SharedState {
    pub playing: AtomicBool,
    pub stopped: AtomicBool,
    pub ended: AtomicBool,
    pub buffering: AtomicBool,
    pub buffered_ms: AtomicU64,
    pub muted: AtomicBool,
    pub volume_bits: AtomicU32,
    pub rate_bits: AtomicU32,
    pub has_audio: AtomicBool,
    pub position_ms: AtomicU64,
    pub scrub: Mutex<ScrubState>,
    pub duration_ms: AtomicU64,
    pub coded_size: Mutex<(u32, u32)>,
    pub catalog: Mutex<TrackCatalog>,
    pub subtitles: Mutex<SubtitleBank>,
    pub error: Mutex<Option<String>>,
    pub active_worker_gen: AtomicU64,
    pub next_decoder_gen: AtomicU64,
    pub notify: Option<Box<dyn Fn() + Send + Sync>>,
    pub watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

impl SharedState {
    pub(super) fn new(
        coded_size: (u32, u32),
        duration: Duration,
        audio_tracks: Vec<AudioTrackInfo>,
        qualities: Vec<QualityInfo>,
        notify: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let has_audio = !audio_tracks.is_empty();
        let active_audio_track = has_audio.then_some(0);
        let active_quality = (!qualities.is_empty()).then_some(0);
        let duration_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        Self {
            playing: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            buffering: AtomicBool::new(false),
            buffered_ms: AtomicU64::new(0),
            muted: AtomicBool::new(false),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
            rate_bits: AtomicU32::new(1.0f32.to_bits()),
            has_audio: AtomicBool::new(has_audio),
            position_ms: AtomicU64::new(0),
            scrub: Mutex::new(ScrubState::default()),
            duration_ms: AtomicU64::new(duration_ms),
            coded_size: Mutex::new(coded_size),
            catalog: Mutex::new(TrackCatalog {
                audio_tracks,
                active_audio_track,
                qualities,
                active_quality,
            }),
            subtitles: Mutex::new(SubtitleBank::default()),
            error: Mutex::new(None),
            active_worker_gen: AtomicU64::new(1),
            next_decoder_gen: AtomicU64::new(1),
            notify,
            watchers: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn active_worker_gen(&self) -> u64 {
        self.active_worker_gen.load(Ordering::Acquire)
    }

    pub(super) fn is_active_worker(&self, worker_gen: u64) -> bool {
        self.active_worker_gen.load(Ordering::Acquire) == worker_gen
    }

    pub(super) fn advance_worker_gen(&self) -> u64 {
        let next = self
            .active_worker_gen
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if next == 0 {
            self.active_worker_gen.store(1, Ordering::Release);
            1
        } else {
            next
        }
    }

    pub(super) fn allocate_decoder_gen(&self) -> u64 {
        let next = self.next_decoder_gen.fetch_add(1, Ordering::AcqRel);
        if next == 0 {
            self.next_decoder_gen.fetch_add(1, Ordering::AcqRel)
        } else {
            next
        }
    }

    pub(super) fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Acquire))
    }

    pub(super) fn set_volume(&self, volume: f32) -> f32 {
        let clamped = clamp_volume(volume);
        self.volume_bits.store(clamped.to_bits(), Ordering::Release);
        clamped
    }

    pub(super) fn rate(&self) -> f32 {
        f32::from_bits(self.rate_bits.load(Ordering::Acquire))
    }

    pub(super) fn set_rate(&self, rate: f32) -> f32 {
        let clamped = clamp_rate(rate);
        self.rate_bits.store(clamped.to_bits(), Ordering::Release);
        clamped
    }

    pub(super) fn set_position(&self, at: Duration) {
        let ms = u64::try_from(at.as_millis()).unwrap_or(u64::MAX);
        self.position_ms.store(ms, Ordering::Release);
    }

    pub(super) fn set_buffering(&self, buffering: bool, buffered: Duration) {
        let prev_buf = self.buffering.swap(buffering, Ordering::AcqRel);
        let ms = u64::try_from(buffered.as_millis()).unwrap_or(u64::MAX);
        self.buffered_ms.store(ms, Ordering::Release);
        if prev_buf != buffering {
            self.signal();
        }
    }

    pub(super) fn set_scrub(&self, position: Duration) -> u64 {
        let duration_ms = self.duration_ms.load(Ordering::Acquire);
        let raw_ms = u64::try_from(position.as_millis()).unwrap_or(u64::MAX);
        let ms = if duration_ms == 0 {
            raw_ms
        } else {
            raw_ms.min(duration_ms)
        };
        let mut scrub = self.scrub.lock().unwrap_or_else(PoisonError::into_inner);
        scrub.generation = scrub.generation.wrapping_add(1);
        scrub.position_ms = Some(ms);
        scrub.generation
    }

    pub(super) fn scrub_position_ms(&self) -> Option<u64> {
        self.scrub
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .position_ms
    }

    pub(super) fn clear_scrub_if(&self, generation: u64) {
        let mut scrub = self.scrub.lock().unwrap_or_else(PoisonError::into_inner);
        if scrub.generation == generation {
            scrub.position_ms = None;
        }
    }

    pub(super) fn set_error(&self, message: String) {
        self.playing.store(false, Ordering::Release);
        self.buffering.store(false, Ordering::Release);
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
        self.signal();
    }

    pub(super) fn clear_error(&self) {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(super) fn has_error(&self) -> bool {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub(super) fn error_message(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn set_active_audio_track(&self, active: Option<usize>) {
        self.catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_audio_track = active;
    }

    pub(super) fn subtitle_snapshot(
        &self,
        position: Duration,
    ) -> (Vec<SubtitleTrackInfo>, Option<usize>, Vec<String>) {
        let bank = self
            .subtitles
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (bank.tracks(), bank.active(), bank.lines_at(position))
    }

    pub(super) fn signal(&self) {
        if let Some(notify) = &self.notify {
            notify();
        }
        let mut watchers = self.watchers.lock().unwrap_or_else(PoisonError::into_inner);
        watchers.retain(|tx| !tx.is_closed());
        for tx in watchers.iter() {
            let _ = tx.try_send(());
        }
    }
}

pub(super) fn clamp_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(super) fn format_audio_track_info(
    index: usize,
    title: Option<&str>,
    language: Option<&str>,
    codec: String,
    channels: u8,
) -> AudioTrackInfo {
    let base = match (title, language) {
        (Some(title), Some(lang)) if !title.is_empty() && !lang.is_empty() => {
            format!("{title} ({lang})")
        }
        (Some(title), _) if !title.is_empty() => title.to_owned(),
        (_, Some(lang)) if !lang.is_empty() => lang.to_owned(),
        _ => format!("Track {}", index + 1),
    };
    AudioTrackInfo {
        index,
        label: format!("{base} · {codec}"),
        language: language.map(str::to_owned),
        codec,
        channels,
    }
}

pub(super) fn describe_audio_tracks(tracks: &[AudioTrack]) -> Vec<AudioTrackInfo> {
    tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            format_audio_track_info(
                index,
                track.title.as_deref(),
                track.language.as_deref(),
                track.codec.name().to_owned(),
                track.channels,
            )
        })
        .collect()
}

pub(super) struct RunOptions {
    pub media_name: String,
    pub start_at: Duration,
    pub auto_play: bool,
    pub worker_gen: u64,
}

pub(super) enum ActiveDecoder {
    Hardware(Box<dyn Decoder>),
    Cpu(CpuDecoder),
}

impl ActiveDecoder {
    pub(super) fn as_decoder(&self) -> &dyn Decoder {
        match self {
            Self::Hardware(dec) => &**dec,
            Self::Cpu(dec) => dec,
        }
    }

    pub(super) fn as_decoder_mut(&mut self) -> &mut dyn Decoder {
        match self {
            Self::Hardware(dec) => &mut **dec,
            Self::Cpu(dec) => dec,
        }
    }

    pub(super) fn is_hardware(&self) -> bool {
        matches!(self, Self::Hardware(_))
    }

    pub(super) fn reset_cpu(&mut self) -> bool {
        if let Self::Cpu(cpu) = self {
            cpu.reset();
            true
        } else {
            false
        }
    }

    #[cfg(feature = "streaming")]
    pub(super) fn into_boxed(self) -> Box<dyn Decoder> {
        match self {
            Self::Hardware(dec) => dec,
            Self::Cpu(dec) => Box::new(dec),
        }
    }
}

pub(super) struct PlaybackCore {
    pub(super) media_name: String,
    pub(super) pusher: FramePusher,
    pub(super) shared: Arc<SharedState>,
    pub(super) worker_gen: u64,
    commands: Receiver<Command>,
    queued_commands: VecDeque<Command>,
    pub(super) decoder_gen: u64,
    release_tx: Sender<(u64, usize)>,
    release_rx: Receiver<(u64, usize)>,
    pub(super) audio_decoder: Option<AudioDecoder>,
    pub(super) audio_output: Option<AudioOutput>,
    pending_frame: Option<(usize, u64)>,
    pub(super) has_presented_frame: bool,
    pub(super) playing: bool,
    pub(super) stopped: bool,
    pub(super) eof_flushed: bool,
    pub(super) clock: PlaybackClock,
    last_notify: Instant,
    pub(super) pcm_buf: Vec<f32>,
    shm_pool: PixelBufferPool,
}

impl PlaybackCore {
    pub(super) fn new(
        media_name: String,
        pusher: FramePusher,
        shared: Arc<SharedState>,
        commands: Receiver<Command>,
        worker_gen: u64,
        start_at: Duration,
    ) -> Self {
        let (release_tx, release_rx) = mpsc::channel();
        let now = Instant::now();
        let mut clock = PlaybackClock::new(start_at);
        clock.set_rate(shared.rate(), now);
        let decoder_gen = shared.allocate_decoder_gen();
        Self {
            media_name,
            pusher,
            shared,
            worker_gen,
            commands,
            queued_commands: VecDeque::new(),
            decoder_gen,
            release_tx,
            release_rx,
            audio_decoder: None,
            audio_output: None,
            pending_frame: None,
            has_presented_frame: false,
            playing: false,
            stopped: false,
            eof_flushed: false,
            clock,
            last_notify: now,
            pcm_buf: Vec::new(),
            shm_pool: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.shared.is_active_worker(self.worker_gen)
    }

    pub(super) fn set_error(&self, message: String) {
        if self.is_active() {
            self.shared.set_error(message);
        }
    }

    pub(super) fn clear_error(&self) {
        if self.is_active() {
            self.shared.clear_error();
        }
    }

    pub(super) fn set_position(&self, at: Duration) {
        if self.is_active() {
            self.shared.set_position(at);
        }
    }

    pub(super) fn set_buffering(&self, buffering: bool, buffered: Duration) {
        if self.is_active() {
            self.shared.set_buffering(buffering, buffered);
        }
    }

    pub(super) fn signal(&self) {
        if self.is_active() {
            self.shared.signal();
        }
    }

    pub(super) fn finish_scrub(&self, scrub_gen: Option<u64>) {
        if let Some(generation) = scrub_gen
            && self.is_active()
        {
            self.shared.clear_scrub_if(generation);
        }
    }

    pub(super) fn bump_decoder_gen(&mut self) {
        self.decoder_gen = self.shared.allocate_decoder_gen();
        if self.is_active() {
            self.pusher.invalidate_slots();
        }
    }

    pub(super) fn wait_on_full_decoder(&mut self, decoder: &mut dyn Decoder) {
        if decoder.ready_on().is_some() {
            let _ = poll_decoder(decoder, FEED_FULL_POLL_SLICE);
        } else if let Ok((gen_id, slot)) = self.release_rx.recv_timeout(Duration::from_millis(5))
            && gen_id == self.decoder_gen
        {
            let _ = decoder.give_back(slot);
        }
    }

    pub(super) fn record_decode_error(&self, error: &DecodeError) {
        if matches!(error, DecodeError::SizeChanged) {
            tracing::warn!("video stream changed dimensions mid-file");
        } else {
            tracing::warn!("video decode error: {error}");
        }
        self.set_error(error.to_string());
    }

    pub(super) fn audio_needs_samples(&self) -> bool {
        self.audio_decoder.is_some()
            && self
                .audio_output
                .as_ref()
                .is_some_and(|out| out.queued_duration() < AUDIO_LEAD_TARGET)
    }

    pub(super) fn decode_and_push_audio(&mut self, packet: &[u8]) {
        let Some(decoder) = self.audio_decoder.as_mut() else {
            return;
        };
        self.pcm_buf.clear();
        if decoder.decode(packet, &mut self.pcm_buf).is_err() || self.pcm_buf.is_empty() {
            return;
        }
        let fallback_pos = self.clock.position(Instant::now());
        self.sync_audio_output_format(fallback_pos);
        if let Some(output) = &self.audio_output {
            output.push(&self.pcm_buf);
        }
    }

    fn sync_audio_output_format(&mut self, fallback_pos: Duration) {
        let (Some(decoder), Some(output)) = (&self.audio_decoder, &self.audio_output) else {
            return;
        };
        let rate = decoder.sample_rate();
        let channels = decoder.channels();
        if output.sample_rate() == rate && output.channels() == channels {
            return;
        }
        let pos = if output.is_clock_active() {
            output.position()
        } else {
            fallback_pos
        };
        let muted = output.is_muted();
        let volume = output.volume();
        let speed = output.rate();
        self.audio_output = None;
        match AudioOutput::start(&self.media_name, rate, channels, !self.playing) {
            Ok(reopened) => {
                reopened.set_muted(muted);
                reopened.set_volume(volume);
                reopened.set_rate(speed);
                reopened.reset(pos);
                self.audio_output = Some(reopened);
            }
            Err(error) => {
                tracing::warn!("PipeWire audio reopen ({rate} Hz, {channels} ch) failed: {error}");
                if self.is_active() {
                    self.shared.has_audio.store(false, Ordering::Release);
                    self.signal();
                }
            }
        }
    }

    pub(super) fn install_audio_track(
        &mut self,
        active: Option<usize>,
        decoder: Option<AudioDecoder>,
        output: Option<AudioOutput>,
        pos: Duration,
    ) {
        self.audio_decoder = decoder;
        self.audio_output = output;
        if let Some(audio_dec) = &mut self.audio_decoder {
            audio_dec.reset();
        }
        if let Some(audio_out) = &self.audio_output {
            audio_out.reset(pos);
            audio_out.set_paused(!self.playing);
        }
        if self.is_active() {
            self.shared
                .has_audio
                .store(self.audio_output.is_some(), Ordering::Release);
            self.shared.set_active_audio_track(active);
            self.signal();
        }
    }
}

pub(super) trait PlaybackBackend {
    fn duration(&self) -> Duration;
    fn decoder(&self) -> Option<&dyn Decoder>;
    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)>;
    fn has_more_video(&self) -> bool;
    fn audio_at_eof(&self) -> bool;
    fn resync_audio_to(&mut self, _wall: Duration) {}
    fn update_buffering(&mut self, _core: &PlaybackCore) {}
    fn pump_audio(&mut self, core: &mut PlaybackCore);
    fn feed_next_video(&mut self, core: &mut PlaybackCore) -> FeedOutcome;
    fn seek_backend(
        &mut self,
        core: &mut PlaybackCore,
        clamped: Duration,
        scrub_gen: Option<u64>,
    ) -> bool;
    fn select_audio_track(&mut self, core: &mut PlaybackCore, track_idx: usize, pos: Duration);
    /// Attempts a one-time fallback from hardware decode to CPU decode after a
    /// runtime hardware rejection (such as 10-bit profile, unsupported level, or
    /// resolution limit). Returns `true` if decoding should retry on the CPU.
    fn fallback_to_cpu(&mut self, _core: &mut PlaybackCore) -> bool {
        false
    }
    #[cfg(feature = "streaming")]
    fn select_quality(
        &mut self,
        _core: &mut PlaybackCore,
        _variant_idx: usize,
        _pos: Duration,
    ) -> bool {
        false
    }
    fn before_push_slot(&mut self, _core: &PlaybackCore, _slot: usize) {}
}

pub(super) struct PlaybackRunner<B: PlaybackBackend> {
    pub(super) core: PlaybackCore,
    pub(super) backend: B,
}

impl<B: PlaybackBackend> PlaybackRunner<B> {
    pub(super) fn new(core: PlaybackCore, backend: B) -> Self {
        Self { core, backend }
    }

    pub(super) fn run_session(&mut self, start_at: Duration, auto_play: bool) {
        if !self.core.is_active() {
            return;
        }
        if start_at > Duration::ZERO {
            self.seek_to(start_at, None);
        } else {
            self.present_initial_frame();
        }
        if auto_play && !self.core.stopped && self.core.is_active() && !self.core.shared.has_error()
        {
            let _ = self.handle_command(Command::Play);
        }
        self.event_loop();
    }

    fn present_initial_frame(&mut self) {
        if let Some((slot, pts_us)) = self.decode_next_frame() {
            self.push_slot(slot);
            self.core.set_position(Duration::from_micros(pts_us));
            self.core.signal();
        } else if !self.core.stopped
            && self.core.is_active()
            && !self.has_queued_seek()
            && self.core.shared.error_message().is_none()
        {
            self.core.set_error(VideoError::NoFrames.to_string());
        }
    }

    fn event_loop(&mut self) {
        while !self.core.stopped && self.core.is_active() && self.core.pusher.is_connected() {
            self.reclaim_released();
            self.backend.update_buffering(&self.core);
            if !self.core.playing {
                if !self.wait_while_paused() {
                    return;
                }
                continue;
            }
            if !self.drain_commands() {
                return;
            }
            if !self.core.playing {
                continue;
            }
            if !self.step_playing() {
                return;
            }
        }
    }

    fn wait_while_paused(&mut self) -> bool {
        if !self.core.is_active() {
            self.core.stopped = true;
            return false;
        }
        if !self.core.queued_commands.is_empty() {
            return self.drain_commands();
        }
        match self.core.commands.recv() {
            Ok(cmd) => {
                self.core.queued_commands.push_back(cmd);
                self.drain_commands()
            }
            Err(_) => false,
        }
    }

    fn step_playing(&mut self) -> bool {
        if !self.core.is_active() {
            self.core.stopped = true;
            return false;
        }
        self.backend.pump_audio(&mut self.core);
        if self.core.pending_frame.is_none() {
            self.core.pending_frame = self.decode_next_frame();
            if self.core.stopped || !self.core.is_active() {
                return false;
            }
        }
        let Some((slot, pts_us)) = self.core.pending_frame else {
            self.handle_missing_frame();
            return true;
        };
        let target_pts = Duration::from_micros(pts_us);
        let now_clock = self.master_clock();
        if target_pts > now_clock.saturating_add(Duration::from_millis(2)) {
            let media_wait = target_pts.saturating_sub(now_clock);
            let wall_wait = media_wait
                .div_f64(f64::from(self.core.clock.rate()))
                .min(SLEEP_SLICE);
            return self.wait_for_command(wall_wait);
        }
        self.core.pending_frame = None;
        let late = now_clock.saturating_sub(target_pts);
        if late > LATE_DROP_THRESHOLD && self.backend.has_more_video() {
            if let Some(dec) = self.backend.decoder_mut() {
                let _ = dec.give_back(slot);
            }
            return true;
        }
        self.push_slot(slot);
        self.core.set_position(target_pts);
        if self.core.last_notify.elapsed() >= NOTIFY_INTERVAL {
            self.core.last_notify = Instant::now();
            self.core.signal();
        }
        true
    }

    fn handle_missing_frame(&mut self) {
        if !self.core.is_active() {
            return;
        }
        if self.core.shared.has_error() {
            self.core.playing = false;
            self.core.clock.pause(Instant::now());
            if let Some(output) = &self.core.audio_output {
                output.set_paused(true);
            }
        } else if !self.has_queued_seek() {
            self.finish_playback();
        }
    }

    fn pull_commands(&mut self) -> bool {
        loop {
            match self.core.commands.try_recv() {
                Ok(cmd) => self.core.queued_commands.push_back(cmd),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    self.core.stopped = true;
                    return false;
                }
            }
        }
    }

    fn drain_commands(&mut self) -> bool {
        if !self.core.is_active() || !self.pull_commands() {
            self.core.stopped = true;
            return false;
        }
        for cmd in coalesce_commands(&mut self.core.queued_commands) {
            if !self.handle_command(cmd) {
                self.core.stopped = true;
                return false;
            }
        }
        true
    }

    fn wait_for_command(&mut self, timeout: Duration) -> bool {
        if !self.core.is_active() {
            self.core.stopped = true;
            return false;
        }
        if !self.core.queued_commands.is_empty() {
            return self.drain_commands();
        }
        match self.core.commands.recv_timeout(timeout) {
            Ok(cmd) => {
                self.core.queued_commands.push_back(cmd);
                self.drain_commands()
            }
            Err(RecvTimeoutError::Timeout) => self.core.is_active(),
            Err(RecvTimeoutError::Disconnected) => {
                self.core.stopped = true;
                false
            }
        }
    }

    pub(super) fn handle_command(&mut self, command: Command) -> bool {
        if !self.core.is_active() {
            return false;
        }
        match command {
            Command::Play => self.cmd_play(),
            Command::Pause => {
                self.cmd_pause();
                true
            }
            Command::Seek(target, generation) => {
                self.seek_to(target, Some(generation));
                true
            }
            Command::SetMuted(muted) => {
                apply_mute_command(&self.core.shared, self.core.audio_output.as_ref(), muted);
                true
            }
            Command::SetVolume(volume) => {
                apply_volume_command(&self.core.shared, self.core.audio_output.as_ref(), volume);
                true
            }
            Command::SetRate(rate) => {
                apply_rate_command(
                    &self.core.shared,
                    &mut self.core.clock,
                    self.core.audio_output.as_ref(),
                    rate,
                );
                true
            }
            Command::SelectAudioTrack(track_idx) => {
                let pos = self.master_clock();
                self.backend
                    .select_audio_track(&mut self.core, track_idx, pos);
                true
            }
            #[cfg(feature = "streaming")]
            Command::SelectQuality(variant_idx) => {
                let pos = self.master_clock();
                if self
                    .backend
                    .select_quality(&mut self.core, variant_idx, pos)
                {
                    self.seek_to(pos, None);
                }
                true
            }
            Command::Stop => false,
        }
    }

    fn cmd_pause(&mut self) {
        let now = Instant::now();
        let pos = self.master_clock();
        self.core.clock.seek(pos, now);
        self.core.clock.pause(now);
        self.core.playing = false;
        if self.core.is_active() {
            self.core.shared.playing.store(false, Ordering::Release);
        }
        if let Some(output) = &self.core.audio_output {
            output.set_paused(true);
        }
        self.core.signal();
    }

    fn cmd_play(&mut self) -> bool {
        if self.core.eof_flushed && self.core.pending_frame.is_none() {
            self.seek_to(Duration::ZERO, None);
            if self.core.stopped || !self.core.is_active() || self.core.shared.has_error() {
                return !self.core.stopped && self.core.is_active();
            }
        } else {
            self.core.clear_error();
        }
        if !self.core.is_active() {
            return false;
        }
        self.core.playing = true;
        self.core.clock.play(Instant::now());
        self.core.shared.ended.store(false, Ordering::Release);
        self.core.shared.stopped.store(false, Ordering::Release);
        self.core.shared.playing.store(true, Ordering::Release);
        if let Some(output) = &self.core.audio_output {
            output.set_paused(false);
        }
        self.core.signal();
        true
    }

    fn finish_playback(&mut self) {
        let now = Instant::now();
        let duration = self.backend.duration();
        self.core.playing = false;
        self.core.clock.seek(duration, now);
        self.core.clock.pause(now);
        if let Some(output) = &self.core.audio_output {
            output.set_paused(true);
        }
        if !self.core.is_active() {
            return;
        }
        self.core.shared.ended.store(true, Ordering::Release);
        self.core.shared.playing.store(false, Ordering::Release);
        self.core.shared.set_position(duration);
        self.core.signal();
    }

    pub(super) fn seek_to(&mut self, target: Duration, scrub_gen: Option<u64>) {
        if !self.core.is_active() {
            return;
        }
        let duration = self.backend.duration();
        let clamped = if duration.is_zero() {
            target
        } else {
            target.min(duration)
        };
        self.core.shared.ended.store(false, Ordering::Release);
        self.core.clear_error();
        if let Some((slot, _)) = self.core.pending_frame.take()
            && let Some(dec) = self.backend.decoder_mut()
        {
            let _ = dec.give_back(slot);
        }
        self.reclaim_released();
        if !self
            .backend
            .seek_backend(&mut self.core, clamped, scrub_gen)
        {
            return;
        }
        self.present_seek_frame(clamped, scrub_gen);
    }

    fn present_seek_frame(&mut self, clamped: Duration, scrub_gen: Option<u64>) {
        let mut shown = None;
        while let Some((slot, pts_us)) = self.decode_next_frame() {
            let pts = Duration::from_micros(pts_us);
            if let Some((prev_slot, _)) = shown.replace((slot, pts))
                && let Some(dec) = self.backend.decoder_mut()
            {
                let _ = dec.give_back(prev_slot);
            }
            if pts >= clamped {
                break;
            }
        }
        if !self.core.is_active() {
            if let Some((slot, _)) = shown
                && let Some(dec) = self.backend.decoder_mut()
            {
                let _ = dec.give_back(slot);
            }
            return;
        }
        if self.core.shared.has_error() {
            self.core.playing = false;
            self.core.clock.pause(Instant::now());
            if let Some(output) = &self.core.audio_output {
                output.set_paused(true);
            }
        }
        if let Some((slot, pts)) = shown {
            self.push_slot(slot);
            self.core.set_position(pts);
        } else {
            self.core.set_position(clamped);
        }
        self.core.finish_scrub(scrub_gen);
        self.core.signal();
    }

    fn master_clock(&mut self) -> Duration {
        let now = Instant::now();
        let audio_eof = self.backend.audio_at_eof();
        if let Some(output) = &self.core.audio_output
            && output.is_clock_active()
            && !(audio_eof && output.queued_duration().is_zero())
        {
            let pos = output.position();
            let wall = self.core.clock.position(now);
            if wall.abs_diff(pos) > AUDIO_RESYNC_THRESHOLD {
                self.backend.resync_audio_to(wall);
                if let Some(decoder) = &mut self.core.audio_decoder {
                    decoder.reset();
                }
                output.reset(wall);
                return wall;
            }
            self.core.clock.seek(pos, now);
            return pos;
        }
        self.core.clock.position(now)
    }

    pub(super) fn has_queued_seek(&self) -> bool {
        self.core
            .queued_commands
            .iter()
            .any(|cmd| matches!(cmd, Command::Seek(_, _)))
    }

    fn should_abort_decode(&mut self) -> bool {
        if !self.core.is_active() || !self.pull_commands() || !self.core.pusher.is_connected() {
            self.core.stopped = true;
            return true;
        }
        if self
            .core
            .queued_commands
            .iter()
            .any(|cmd| matches!(cmd, Command::Stop))
        {
            self.core.stopped = true;
            return true;
        }
        self.has_queued_seek()
    }

    fn take_decoded_frame(&mut self) -> TakeOutcome {
        let Some(dec) = self.backend.decoder_mut() else {
            return TakeOutcome::Pending;
        };
        match dec.take() {
            Ok(Some((slot, pts_us))) => TakeOutcome::Frame(slot, pts_us),
            Ok(None) => TakeOutcome::Pending,
            Err(error) => {
                self.core.record_decode_error(&error);
                TakeOutcome::Failed
            }
        }
    }

    fn drain_eof_frame(&mut self) -> Option<(usize, u64)> {
        self.backend.decoder()?.ready_on()?;
        let deadline = Instant::now() + EOF_DRAIN_DEADLINE;
        let mut empty_wakeups = 0u32;
        loop {
            if self.should_abort_decode() {
                return None;
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let dec = self.backend.decoder()?;
            let revents = match poll_decoder(dec, remaining.min(EOF_POLL_SLICE)) {
                PollOutcome::NoFd | PollOutcome::Failed => return None,
                PollOutcome::Timeout => {
                    empty_wakeups = 0;
                    None
                }
                PollOutcome::Ready(flags) => Some(flags),
            };
            self.reclaim_released();
            match self.take_decoded_frame() {
                TakeOutcome::Frame(slot, pts_us) => return Some((slot, pts_us)),
                TakeOutcome::Failed => return None,
                TakeOutcome::Pending => {}
            }
            if let Some(flags) = revents {
                if flags.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
                    return None;
                }
                empty_wakeups += 1;
                if empty_wakeups >= MAX_EMPTY_EOF_WAKEUPS {
                    return None;
                }
            }
        }
    }

    fn flush_decoder_eof(&mut self) -> bool {
        self.core.eof_flushed = true;
        if let Some(dec) = self.backend.decoder_mut()
            && let Err(error) = dec.flush()
        {
            self.core.record_decode_error(&error);
            return self.backend.fallback_to_cpu(&mut self.core);
        }
        true
    }

    pub(super) fn decode_next_frame(&mut self) -> Option<(usize, u64)> {
        loop {
            if self.should_abort_decode() {
                return None;
            }
            self.reclaim_released();
            match self.take_decoded_frame() {
                TakeOutcome::Frame(slot, pts_us) => return Some((slot, pts_us)),
                TakeOutcome::Failed if self.backend.fallback_to_cpu(&mut self.core) => continue,
                TakeOutcome::Failed => return None,
                TakeOutcome::Pending => {}
            }
            if !self.core.eof_flushed {
                match self.backend.feed_next_video(&mut self.core) {
                    FeedOutcome::Accepted => continue,
                    FeedOutcome::Failed if self.backend.fallback_to_cpu(&mut self.core) => continue,
                    FeedOutcome::EndOfInput if self.flush_decoder_eof() => continue,
                    FeedOutcome::Failed | FeedOutcome::EndOfInput => return None,
                }
            }
            if let Some(frame) = self.drain_eof_frame() {
                return Some(frame);
            }
            if !self.core.has_presented_frame
                && !self.core.stopped
                && self.core.is_active()
                && !self.has_queued_seek()
                && self.backend.fallback_to_cpu(&mut self.core)
            {
                continue;
            }
            return None;
        }
    }

    fn reclaim_released(&mut self) {
        while let Ok((gen_id, slot)) = self.core.release_rx.try_recv() {
            if gen_id == self.core.decoder_gen
                && let Some(dec) = self.backend.decoder_mut()
            {
                let _ = dec.give_back(slot);
            }
        }
    }

    pub(super) fn push_slot(&mut self, slot: usize) {
        if !self.core.is_active() {
            if let Some(dec) = self.backend.decoder_mut() {
                let _ = dec.give_back(slot);
            }
            return;
        }
        self.core.has_presented_frame = true;
        self.backend.before_push_slot(&self.core, slot);
        let Some(dec) = self.backend.decoder_mut() else {
            return;
        };
        push_decoded_slot(
            dec,
            slot,
            self.core.decoder_gen,
            &self.core.pusher,
            &self.core.release_tx,
            &self.core.shm_pool,
        );
    }
}

pub(super) fn poll_decoder(decoder: &dyn Decoder, timeout: Duration) -> PollOutcome {
    let Some(fd) = decoder.ready_on() else {
        return PollOutcome::NoFd;
    };
    let mut pfd = [PollFd::new(&fd, decoder.ready_for() | PollFlags::ERR)];
    let spec = rustix::time::Timespec {
        tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(0),
        tv_nsec: i64::from(timeout.subsec_nanos()),
    };
    match poll(&mut pfd, Some(&spec)) {
        Ok(ready) if ready > 0 => PollOutcome::Ready(pfd[0].revents()),
        Ok(_) | Err(rustix::io::Errno::INTR) => PollOutcome::Timeout,
        Err(err) => {
            tracing::debug!(%err, "polling video decoder failed");
            PollOutcome::Failed
        }
    }
}

struct ContainerBackend<R: MediaStream> {
    index: MediaIndex,
    stream: R,
    decoder: ActiveDecoder,
    hw_disabled: bool,
    audio_track: Option<usize>,
    video_cursor: usize,
    last_keyframe_cursor: usize,
    audio_cursor: usize,
    #[cfg(feature = "streaming")]
    companion_audio: Option<CompanionAudio<R>>,
    packet_buf: Vec<u8>,
    audio_buf: Vec<u8>,
}

impl<R: MediaStream> ContainerBackend<R> {
    fn open_cpu_decoder(&self) -> Result<CpuDecoder, VideoError> {
        let size = (self.index.video.width, self.index.video.height);
        Ok(CpuDecoder::open(self.index.video.codec, size)
            .map_err(|err| VideoError::Decode(ArcError::new(err)))?
            .with_auto_resize(true))
    }

    fn reopen_decoder_at(
        &mut self,
        core: &mut PlaybackCore,
        key_idx: usize,
        scrub_gen: Option<u64>,
    ) -> bool {
        if self.decoder.reset_cpu() {
            core.bump_decoder_gen();
            return true;
        }
        let opened = if self.hw_disabled {
            self.open_cpu_decoder().map(ActiveDecoder::Cpu)
        } else {
            if let Err(error) =
                self.index
                    .read_video_packet(&mut self.stream, key_idx, true, &mut self.packet_buf)
            {
                tracing::warn!("seek read failed: {error}");
                core.playing = false;
                core.finish_scrub(scrub_gen);
                core.set_error(error.to_string());
                return false;
            }
            open_hardware_first(&self.index, &self.packet_buf)
        };
        match opened {
            Ok(decoder) => {
                self.hw_disabled |= !decoder.is_hardware();
                self.decoder = decoder;
                core.bump_decoder_gen();
                true
            }
            Err(error) => {
                tracing::warn!("cannot reopen video decoder for seek: {error}");
                core.playing = false;
                core.stopped = true;
                core.finish_scrub(scrub_gen);
                core.set_error(error.to_string());
                false
            }
        }
    }

    fn reset_cursors_for_seek(
        &mut self,
        core: &mut PlaybackCore,
        key_idx: usize,
        clamped: Duration,
    ) {
        self.video_cursor = key_idx;
        self.last_keyframe_cursor = key_idx;
        core.eof_flushed = false;
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.seek(clamped);
        } else if let Some(audio) = self.audio_track.and_then(|idx| self.index.audio.get(idx)) {
            self.audio_cursor = audio.sample_index_at(clamped);
        }
        #[cfg(not(feature = "streaming"))]
        if let Some(audio) = self.audio_track.and_then(|idx| self.index.audio.get(idx)) {
            self.audio_cursor = audio.sample_index_at(clamped);
        }
        if let Some(audio_dec) = &mut core.audio_decoder {
            audio_dec.reset();
        }
        if let Some(audio_out) = &core.audio_output {
            audio_out.reset(clamped);
        }
        core.clock.seek(clamped, Instant::now());
    }
}

impl<R: MediaStream> PlaybackBackend for ContainerBackend<R> {
    fn duration(&self) -> Duration {
        self.index.duration()
    }

    fn decoder(&self) -> Option<&dyn Decoder> {
        Some(self.decoder.as_decoder())
    }

    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)> {
        Some(self.decoder.as_decoder_mut())
    }

    fn has_more_video(&self) -> bool {
        self.video_cursor < self.index.video.samples.len()
    }

    fn audio_at_eof(&self) -> bool {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &self.companion_audio {
            return companion.audio_at_eof();
        }
        self.audio_track
            .and_then(|idx| self.index.audio.get(idx))
            .is_none_or(|track| self.audio_cursor >= track.samples.len())
    }

    fn resync_audio_to(&mut self, wall: Duration) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.resync_to(wall);
            return;
        }
        if let Some(audio) = self.audio_track.and_then(|idx| self.index.audio.get(idx)) {
            self.audio_cursor = audio.sample_index_at(wall);
        }
    }

    fn update_buffering(&mut self, core: &PlaybackCore) {
        let dur = self.index.duration();
        let primary = self.stream.buffering_snapshot(dur);
        #[cfg(feature = "streaming")]
        let snapshot = combine_buffering(
            primary,
            self.companion_audio
                .as_ref()
                .and_then(|audio| audio.buffering_snapshot(dur)),
        );
        #[cfg(not(feature = "streaming"))]
        let snapshot = primary;
        if let Some((buffering, buffered)) = snapshot {
            core.set_buffering(buffering, buffered);
        }
    }

    fn pump_audio(&mut self, core: &mut PlaybackCore) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.pump(core);
            return;
        }
        let Some(track_idx) = self.audio_track else {
            return;
        };
        let Some(sample_count) = self.index.audio.get(track_idx).map(|t| t.samples.len()) else {
            return;
        };
        while core.audio_needs_samples() && self.audio_cursor < sample_count {
            if self
                .index
                .read_audio_packet(
                    &mut self.stream,
                    track_idx,
                    self.audio_cursor,
                    &mut self.audio_buf,
                )
                .is_err()
            {
                break;
            }
            self.audio_cursor += 1;
            core.decode_and_push_audio(&self.audio_buf);
        }
    }

    fn feed_next_video(&mut self, core: &mut PlaybackCore) -> FeedOutcome {
        if self.video_cursor >= self.index.video.samples.len() {
            return FeedOutcome::EndOfInput;
        }
        let sample = self.index.video.samples[self.video_cursor];
        if sample.keyframe {
            self.last_keyframe_cursor = self.video_cursor;
        }
        let include_sets = self.video_cursor == 0 || sample.keyframe;
        if let Err(error) = self.index.read_video_packet(
            &mut self.stream,
            self.video_cursor,
            include_sets,
            &mut self.packet_buf,
        ) {
            tracing::warn!("video packet read failed: {error}");
            core.set_error(error.to_string());
            return FeedOutcome::Failed;
        }
        let pts_us = u64::try_from(sample.pts.as_micros()).unwrap_or(u64::MAX);
        match self.decoder.as_decoder_mut().feed(pts_us, &self.packet_buf) {
            Ok(Fed::Accepted | Fed::Skipped) => {
                self.video_cursor += 1;
                FeedOutcome::Accepted
            }
            Ok(Fed::Full) => {
                core.wait_on_full_decoder(self.decoder.as_decoder_mut());
                FeedOutcome::Accepted
            }
            Err(error) => {
                core.record_decode_error(&error);
                FeedOutcome::Failed
            }
        }
    }

    fn seek_backend(
        &mut self,
        core: &mut PlaybackCore,
        clamped: Duration,
        scrub_gen: Option<u64>,
    ) -> bool {
        let Some(key_idx) = self.index.video.keyframe_index_at(clamped) else {
            core.finish_scrub(scrub_gen);
            return false;
        };
        if !self.reopen_decoder_at(core, key_idx, scrub_gen) {
            return false;
        }
        self.reset_cursors_for_seek(core, key_idx, clamped);
        true
    }

    fn select_audio_track(&mut self, core: &mut PlaybackCore, track_idx: usize, pos: Duration) {
        #[cfg(feature = "streaming")]
        if let Some(companion) = &mut self.companion_audio {
            companion.select_track(core, track_idx, pos);
            return;
        }
        if track_idx >= self.index.audio.len() || self.audio_track == Some(track_idx) {
            return;
        }
        core.audio_decoder = None;
        core.audio_output = None;
        let (active, decoder, output, _) = open_audio_track(
            &self.index,
            &mut self.stream,
            track_idx,
            &core.media_name,
            &core.shared,
        );
        self.audio_track = active;
        self.audio_cursor = active
            .and_then(|idx| self.index.audio.get(idx))
            .map_or(0, |track| track.sample_index_at(pos));
        core.install_audio_track(active, decoder, output, pos);
    }

    fn fallback_to_cpu(&mut self, core: &mut PlaybackCore) -> bool {
        if self.hw_disabled || !self.decoder.is_hardware() {
            return false;
        }
        self.hw_disabled = true;
        let cpu = match self.open_cpu_decoder() {
            Ok(cpu) => cpu,
            Err(error) => {
                tracing::debug!(%error, "software video fallback unavailable");
                return false;
            }
        };
        tracing::info!("switching container video playback from hardware decode to CPU");
        self.decoder = ActiveDecoder::Cpu(cpu);
        self.video_cursor = self.last_keyframe_cursor;
        core.eof_flushed = false;
        core.clear_error();
        core.bump_decoder_gen();
        true
    }
}

pub(super) fn apply_mute_command(
    shared: &SharedState,
    audio_output: Option<&AudioOutput>,
    muted: bool,
) {
    shared.muted.store(muted, Ordering::Release);
    if let Some(output) = audio_output {
        output.set_muted(muted);
    }
    shared.signal();
}

pub(super) fn apply_volume_command(
    shared: &SharedState,
    audio_output: Option<&AudioOutput>,
    volume: f32,
) {
    let clamped = shared.set_volume(volume);
    if let Some(output) = audio_output {
        output.set_volume(clamped);
    }
    shared.signal();
}

pub(super) fn apply_rate_command(
    shared: &SharedState,
    clock: &mut PlaybackClock,
    audio_output: Option<&AudioOutput>,
    rate: f32,
) {
    let clamped = shared.set_rate(rate);
    clock.set_rate(clamped, Instant::now());
    if let Some(output) = audio_output {
        output.set_rate(clamped);
    }
    shared.signal();
}

pub(super) fn run<R: MediaStream>(
    index: MediaIndex,
    mut stream: R,
    #[cfg(feature = "streaming")] companion_audio: Option<CompanionAudio<R>>,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: RunOptions,
) {
    if !shared.is_active_worker(options.worker_gen) {
        return;
    }
    let mut first_packet = Vec::new();
    if let Err(error) = index.read_video_packet(&mut stream, 0, true, &mut first_packet) {
        if shared.is_active_worker(options.worker_gen) {
            tracing::warn!("failed reading initial video frame: {error}");
            shared.set_error(error.to_string());
        }
        return;
    }
    let decoder = match open_hardware_first(&index, &first_packet) {
        Ok(decoder) => decoder,
        Err(error) => {
            if shared.is_active_worker(options.worker_gen) {
                tracing::warn!("no video decoder available: {error}");
                shared.set_error(error.to_string());
            }
            return;
        }
    };
    if !shared.is_active_worker(options.worker_gen) {
        return;
    }
    let start_at = options.start_at;
    let auto_play = options.auto_play;
    let mut runner = init_worker(
        index,
        stream,
        #[cfg(feature = "streaming")]
        companion_audio,
        decoder,
        pusher,
        shared,
        commands,
        options,
    );
    runner.run_session(start_at, auto_play);
}

#[cfg_attr(
    feature = "streaming",
    expect(
        clippy::too_many_arguments,
        reason = "worker init bundles container, optional companion audio, and runner handles"
    )
)]
fn init_worker<R: MediaStream>(
    index: MediaIndex,
    mut stream: R,
    #[cfg(feature = "streaming")] mut companion_audio: Option<CompanionAudio<R>>,
    decoder: ActiveDecoder,
    pusher: FramePusher,
    shared: Arc<SharedState>,
    commands: Receiver<Command>,
    options: RunOptions,
) -> PlaybackRunner<ContainerBackend<R>> {
    #[cfg(feature = "streaming")]
    let (audio_track, audio_decoder, audio_output, audio_cursor) =
        if let Some(companion) = &mut companion_audio {
            let (track, dec, out) = companion.open_track(0, &options.media_name, &shared);
            (track, dec, out, 0)
        } else {
            open_audio_track(&index, &mut stream, 0, &options.media_name, &shared)
        };
    #[cfg(not(feature = "streaming"))]
    let (audio_track, audio_decoder, audio_output, audio_cursor) =
        open_audio_track(&index, &mut stream, 0, &options.media_name, &shared);
    if shared.is_active_worker(options.worker_gen) {
        shared
            .has_audio
            .store(audio_output.is_some(), Ordering::Release);
        shared.set_active_audio_track(audio_track);
    }
    let mut core = PlaybackCore::new(
        options.media_name,
        pusher,
        shared,
        commands,
        options.worker_gen,
        Duration::ZERO,
    );
    core.audio_decoder = audio_decoder;
    core.audio_output = audio_output;
    let hw_disabled = !decoder.is_hardware();
    let backend = ContainerBackend {
        index,
        stream,
        decoder,
        hw_disabled,
        audio_track,
        video_cursor: 0,
        last_keyframe_cursor: 0,
        audio_cursor,
        #[cfg(feature = "streaming")]
        companion_audio,
        packet_buf: Vec::new(),
        audio_buf: Vec::new(),
    };
    PlaybackRunner::new(core, backend)
}

pub(super) fn open_hardware_first(
    index: &MediaIndex,
    first_keyframe: &[u8],
) -> Result<ActiveDecoder, VideoError> {
    let video = &index.video;
    let size = (video.width, video.height);
    let largest = video.largest_packet_bytes();
    open_decoder_for(video.codec, size, largest, first_keyframe)
}

pub(super) fn open_decoder_for(
    codec: meridian_media::container::VideoCodec,
    size: (u32, u32),
    largest: usize,
    first_keyframe: &[u8],
) -> Result<ActiveDecoder, VideoError> {
    if let Some(nal_codec) = codec.as_nal_codec() {
        let v4l2_compatible =
            meridian_media::nal::annex_b_is_8bit_420(nal_codec, first_keyframe) != Some(false);
        if v4l2_compatible {
            match V4l2::open(nal_codec, size, largest) {
                Ok(v4l2) => return Ok(ActiveDecoder::Hardware(Box::new(v4l2))),
                Err(err) => tracing::debug!(%err, "v4l2 video decode unavailable"),
            }
        }
        if let Some(vulkan) = open_vulkan_decoder(nal_codec, first_keyframe, largest, Output::Yuv) {
            return Ok(ActiveDecoder::Hardware(Box::new(vulkan)));
        }
    }
    let cpu = CpuDecoder::open(codec, size)
        .map_err(|err| VideoError::Decode(ArcError::new(err)))?
        .with_auto_resize(true);
    Ok(ActiveDecoder::Cpu(cpu))
}

pub(super) fn open_vulkan_decoder(
    codec: meridian_media::nal::Codec,
    first_keyframe: &[u8],
    largest: usize,
    output: Output,
) -> Option<VideoDecoder> {
    let entries = fs::read_dir("/dev/dri").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("renderD") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(gpu) = Gpu::open(meta.rdev()) else {
            continue;
        };
        let Some(decoding) = gpu.decoding.as_ref() else {
            continue;
        };
        let supported = match codec {
            meridian_media::nal::Codec::H265 => decoding.h265,
            meridian_media::nal::Codec::H264 => decoding.h264,
        };
        if !supported {
            continue;
        }
        if let Ok(decoder) = VideoDecoder::new_for(codec, &gpu, first_keyframe, largest, output) {
            return Some(decoder);
        }
    }
    None
}

pub(super) fn start_audio_output(
    media_name: &str,
    decoder: &AudioDecoder,
    shared: &SharedState,
    initial_pcm: &[f32],
) -> Option<AudioOutput> {
    match AudioOutput::start(media_name, decoder.sample_rate(), decoder.channels(), true) {
        Ok(output) => {
            output.set_muted(shared.muted.load(Ordering::Acquire));
            output.set_volume(shared.volume());
            output.set_rate(shared.rate());
            if !initial_pcm.is_empty() {
                output.push(initial_pcm);
            }
            Some(output)
        }
        Err(error) => {
            tracing::warn!("PipeWire audio sink unavailable, playing silently: {error}");
            None
        }
    }
}

pub(super) fn open_indexed_audio_track_with(
    tracks: &[AudioTrack],
    track_idx: usize,
    media_name: &str,
    shared: &SharedState,
    read_first: impl FnOnce(&mut Vec<u8>) -> bool,
) -> (
    Option<usize>,
    Option<AudioDecoder>,
    Option<AudioOutput>,
    usize,
) {
    let Some(track) = tracks.get(track_idx) else {
        return (None, None, None, 0);
    };
    let mut decoder = match AudioDecoder::open(track) {
        Ok(decoder) => decoder,
        Err(error) => {
            tracing::warn!("playing video without sound: {error}");
            return (None, None, None, 0);
        }
    };
    let mut initial_pcm = Vec::new();
    let mut cursor = 0usize;
    if !track.samples.is_empty() {
        let mut pkt = Vec::new();
        if read_first(&mut pkt) {
            cursor = 1;
            let _ = decoder.decode(&pkt, &mut initial_pcm);
        }
    }
    match start_audio_output(media_name, &decoder, shared, &initial_pcm) {
        Some(output) => (Some(track_idx), Some(decoder), Some(output), cursor),
        None => (None, None, None, 0),
    }
}

fn open_audio_track<R: MediaStream>(
    index: &MediaIndex,
    stream: &mut R,
    track_idx: usize,
    media_name: &str,
    shared: &SharedState,
) -> (
    Option<usize>,
    Option<AudioDecoder>,
    Option<AudioOutput>,
    usize,
) {
    open_indexed_audio_track_with(&index.audio, track_idx, media_name, shared, |pkt| {
        index.read_audio_packet(stream, track_idx, 0, pkt).is_ok()
    })
}

pub(super) fn push_decoded_slot(
    decoder: &mut dyn Decoder,
    slot: usize,
    decoder_gen: u64,
    pusher: &FramePusher,
    release_tx: &Sender<(u64, usize)>,
    shm_pool: &PixelBufferPool,
) {
    match decoder.buffers() {
        DecodeBuffers::Dmabuf(planes_list) => {
            let Some(planes) = planes_list.get(slot) else {
                let _ = decoder.give_back(slot);
                return;
            };
            match clone_owned_dmabuf(planes) {
                Ok(dmabuf) => {
                    let tx = release_tx.clone();
                    let slot_key = (decoder_gen << 16) | (slot as u64 & 0xffff);
                    let delivered = pusher.push_dmabuf_slot(slot_key, dmabuf, None, move || {
                        let _ = tx.send((decoder_gen, slot));
                    });
                    if !delivered {
                        let _ = decoder.give_back(slot);
                    }
                }
                Err(error) => {
                    tracing::warn!("failed duplicating dmabuf planes: {error}");
                    let _ = decoder.give_back(slot);
                }
            }
        }
        DecodeBuffers::Shm(buffers) => {
            if let Some(shm) = buffers.get(slot) {
                let total = (shm.stride as usize).saturating_mul(shm.height as usize);
                let mut buf = take_pixel_buffer(shm_pool, total);
                if shm.read_into(&mut buf).is_ok() {
                    pusher.push_pixels_pooled(
                        shm.width,
                        shm.height,
                        shm.stride,
                        buf,
                        Arc::clone(shm_pool),
                    );
                } else {
                    return_pixel_buffer(shm_pool, buf);
                }
            }
            let _ = decoder.give_back(slot);
        }
    }
}

pub(super) fn coalesce_commands(queue: &mut VecDeque<Command>) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::with_capacity(queue.len());
    while let Some(cmd) = queue.pop_front() {
        match cmd {
            Command::Stop => {
                queue.clear();
                return vec![Command::Stop];
            }
            Command::Seek(_, _) => {
                out.retain(|existing| !matches!(existing, Command::Seek(_, _)));
                out.push(cmd);
            }
            Command::SetVolume(_) => {
                out.retain(|existing| !matches!(existing, Command::SetVolume(_)));
                out.push(cmd);
            }
            other => out.push(other),
        }
    }
    out
}

fn clone_owned_dmabuf(planes: &Planes) -> std::io::Result<OwnedDmabuf> {
    let mut owned = Vec::with_capacity(planes.planes.len());
    for (fd, offset, stride) in &planes.planes {
        owned.push(OwnedDmabufPlane {
            fd: fd.try_clone()?,
            offset: *offset,
            stride: *stride,
        });
    }
    Ok(OwnedDmabuf {
        width: planes.width,
        height: planes.height,
        fourcc: planes.fourcc,
        modifier: planes.modifier,
        planes: owned,
        encoding: ColorEncoding::LIMITED_BT709,
    })
}

pub(super) fn bgrx_to_rgba_in_place(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 0xff;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_commands_drops_superseded_seeks_volumes_and_short_circuits_stop() {
        let mut queue = VecDeque::from([
            Command::Seek(Duration::from_secs(1), 1),
            Command::SetVolume(0.2),
            Command::SetMuted(true),
            Command::SetVolume(0.8),
            Command::Seek(Duration::from_secs(5), 2),
            Command::Seek(Duration::from_secs(9), 3),
        ]);
        let drained = coalesce_commands(&mut queue);
        assert_eq!(drained.len(), 3);
        assert!(matches!(drained[0], Command::SetMuted(true)));
        assert!(matches!(drained[1], Command::SetVolume(v) if (v - 0.8).abs() < 1e-6));
        assert!(matches!(drained[2], Command::Seek(d, 3) if d == Duration::from_secs(9)));

        let mut stopping = VecDeque::from([
            Command::Seek(Duration::from_secs(3), 4),
            Command::Stop,
            Command::Play,
        ]);
        let drained = coalesce_commands(&mut stopping);
        assert_eq!(drained.len(), 1);
        assert!(matches!(drained[0], Command::Stop));
    }

    #[test]
    fn bgrx_to_rgba_preserves_channel_order_and_sets_opaque_alpha() {
        let mut bgrx = [0x10u8, 0x20, 0x30, 0x00, 0xaa, 0xbb, 0xcc, 0x05];
        bgrx_to_rgba_in_place(&mut bgrx);
        assert_eq!(bgrx, [0x30, 0x20, 0x10, 0xff, 0xcc, 0xbb, 0xaa, 0xff]);
    }

    #[test]
    fn push_decoded_slot_recycles_shm_buffers_and_preserves_opaque_alpha() {
        use std::io::Write;

        struct ShmStubDecoder {
            buffers: Vec<meridian_media::decode::ShmBuffer>,
            returned: Vec<usize>,
        }

        impl Decoder for ShmStubDecoder {
            fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
                None
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::empty()
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Shm(&self.buffers)
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(None)
            }
            fn give_back(&mut self, slot: usize) -> Result<(), DecodeError> {
                self.returned.push(slot);
                Ok(())
            }
        }

        let pixels = [
            0x10u8, 0x20, 0x30, 0xff, 0x40, 0x50, 0x60, 0xff, 0x70, 0x80, 0x90, 0xff, 0xa0, 0xb0,
            0xc0, 0xff,
        ];
        let fd =
            rustix::fs::memfd_create("shm-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
        let mut file = File::from(fd);
        file.write_all(&pixels).expect("write shm pixels");
        let shm = meridian_media::decode::ShmBuffer {
            fd: file.into(),
            width: 2,
            height: 2,
            stride: 8,
        };
        let mut decoder = ShmStubDecoder {
            buffers: vec![shm],
            returned: Vec::new(),
        };
        let mut driver = crate::testing::AppDriver::new(|sender| {
            struct SinkApp(crate::image::FrameSink);
            impl crate::App for SinkApp {
                type Message = ();
                fn update(&mut self, (): ()) {}
                fn body(&self, _: &crate::Context) -> crate::Body<()> {
                    crate::Body::page(crate::Page::new(crate::frame_sink(&self.0)))
                }
            }
            SinkApp(sender.frame_sink())
        });
        let pusher = driver.with(|app| app.0.pusher());
        let (release_tx, _release_rx) = mpsc::channel();
        let pool: PixelBufferPool = Arc::new(Mutex::new(Vec::new()));

        // Pushing two frames back-to-back supersedes the first and recycles its buffer immediately.
        push_decoded_slot(&mut decoder, 0, 1, &pusher, &release_tx, &pool);
        assert_eq!(pool.lock().expect("pool").len(), 0);
        push_decoded_slot(&mut decoder, 0, 1, &pusher, &release_tx, &pool);
        let recycled_ptr = {
            let guard = pool.lock().expect("pool");
            assert_eq!(guard.len(), 1);
            assert_eq!(guard[0].as_slice(), &pixels);
            assert!(guard[0].as_chunks::<4>().0.iter().all(|px| px[3] == 0xff));
            guard[0].as_ptr()
        };

        // The next push reuses the pooled buffer allocation and supersedes the previous frame back into the pool.
        push_decoded_slot(&mut decoder, 0, 1, &pusher, &release_tx, &pool);
        driver.run_until("shm frame delivered", |d| {
            d.with(|app| app.0.size()) == Some((2, 2))
        });

        let guard = pool.lock().expect("pool");
        assert_eq!(guard.len(), 2);
        assert!(
            guard.iter().any(|buf| buf.as_ptr() == recycled_ptr),
            "delivered frame must return the reused buffer allocation to the pool"
        );
        assert!(guard.iter().all(|buf| buf.as_slice() == pixels));
        assert_eq!(decoder.returned, vec![0, 0, 0]);
        drop(guard);

        // Pool stays bounded at 3 even if more buffers are returned.
        for _ in 0..5 {
            return_pixel_buffer(&pool, vec![0u8; 16]);
        }
        assert_eq!(pool.lock().expect("pool").len(), 3);
    }

    #[test]
    fn shared_state_tracks_volume_rate_error_and_scrub() {
        let notified = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&notified);
        let shared = SharedState::new(
            (640, 360),
            Duration::from_secs(5),
            Vec::new(),
            Vec::new(),
            Some(Box::new(move || flag.store(true, Ordering::Release))),
        );
        shared.playing.store(true, Ordering::Release);
        assert!((shared.set_volume(1.8) - 1.0).abs() < f32::EPSILON);
        assert!((shared.set_volume(f32::NAN) - 0.0).abs() < f32::EPSILON);
        assert!((shared.set_volume(0.4) - 0.4).abs() < f32::EPSILON);
        assert!((shared.set_rate(4.0) - 2.0).abs() < f32::EPSILON);
        assert!((shared.set_rate(0.1) - 0.5).abs() < f32::EPSILON);

        shared.set_error("decoder failed".to_owned());
        assert!(!shared.playing.load(Ordering::Acquire));
        assert!(shared.has_error());
        assert_eq!(shared.error_message().as_deref(), Some("decoder failed"));
        assert!(notified.load(Ordering::Acquire));
        shared.clear_error();
        assert!(!shared.has_error());

        let first_gen = shared.set_scrub(Duration::from_millis(1200));
        let second_gen = shared.set_scrub(Duration::from_secs(9));
        assert_eq!(shared.scrub_position_ms(), Some(5000));
        shared.clear_scrub_if(first_gen);
        assert_eq!(shared.scrub_position_ms(), Some(5000));
        shared.clear_scrub_if(second_gen);
        assert_eq!(shared.scrub_position_ms(), None);
    }

    struct TestHarness {
        _loop: meridian_loop::Loop,
        sink: crate::image::FrameSink,
        cmd_tx: Sender<Command>,
        worker: PlaybackRunner<ContainerBackend<File>>,
    }

    fn make_test_worker(
        samples: Vec<meridian_media::mp4::VideoSample>,
        decoder: Box<dyn Decoder>,
    ) -> TestHarness {
        use std::io::Write;

        let event_loop = meridian_loop::Loop::new().expect("event loop");
        let sink = crate::image::FrameSink::headless();
        let pusher = sink.pusher();
        let mut file = tempfile::tempfile().expect("temp video file");
        file.write_all(&[0u8; 16]).expect("write sample bytes");
        let index = MediaIndex::from_tracks(
            meridian_media::container::MediaVideoTrack {
                codec: meridian_media::container::VideoCodec::H264,
                width: 16,
                height: 16,
                orientation: meridian_media::mp4::Orientation::Normal,
                nal_length_size: 0,
                parameter_sets: meridian_media::nal::ParameterSets::default(),
                parameter_sets_annex_b: Vec::new(),
                duration: Duration::from_secs(1),
                samples,
            },
            Vec::new(),
        );
        let shared = Arc::new(SharedState::new(
            (16, 16),
            Duration::from_secs(1),
            Vec::new(),
            Vec::new(),
            None,
        ));
        shared.playing.store(true, Ordering::Release);
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let mut core = PlaybackCore::new(
            "test".to_owned(),
            pusher,
            Arc::clone(&shared),
            cmd_rx,
            shared.active_worker_gen(),
            Duration::ZERO,
        );
        core.playing = true;
        core.clock.play(Instant::now());
        let backend = ContainerBackend {
            index,
            stream: file,
            decoder: ActiveDecoder::Hardware(decoder),
            hw_disabled: true,
            audio_track: None,
            video_cursor: 0,
            last_keyframe_cursor: 0,
            audio_cursor: 0,
            #[cfg(feature = "streaming")]
            companion_audio: None,
            packet_buf: Vec::new(),
            audio_buf: Vec::new(),
        };
        TestHarness {
            _loop: event_loop,
            sink,
            cmd_tx,
            worker: PlaybackRunner::new(core, backend),
        }
    }

    #[test]
    fn decode_next_frame_surfaces_take_error_instead_of_spinning() {
        use std::{
            io::Write,
            os::{
                fd::{AsFd, BorrowedFd},
                unix::net::UnixStream,
            },
        };

        struct ErroringTakeDecoder {
            reader: UnixStream,
            _writer: UnixStream,
            take_calls: usize,
        }

        impl Decoder for ErroringTakeDecoder {
            fn ready_on(&self) -> Option<BorrowedFd<'_>> {
                Some(self.reader.as_fd())
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::IN | PollFlags::PRI
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Full)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                self.take_calls += 1;
                assert!(self.take_calls <= 3);
                Err(DecodeError::SizeChanged)
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
        }

        let (reader, mut writer) = UnixStream::pair().expect("socket pair");
        writer.write_all(&[1]).expect("assert ready event");
        let sample = meridian_media::mp4::VideoSample {
            offset: 0,
            size: 4,
            dts: Duration::ZERO,
            pts: Duration::ZERO,
            duration: Duration::from_millis(33),
            keyframe: true,
        };
        let mut harness = make_test_worker(
            vec![sample],
            Box::new(ErroringTakeDecoder {
                reader,
                _writer: writer,
                take_calls: 0,
            }),
        );
        assert_eq!(harness.worker.decode_next_frame(), None);
        assert!(harness.worker.core.shared.has_error());
    }

    #[test]
    fn decode_next_frame_drains_eof_past_single_poll_slice_and_non_frame_wakeup() {
        use std::{
            io::{Read, Write},
            os::{
                fd::{AsFd, BorrowedFd},
                unix::net::UnixStream,
            },
            thread,
        };

        struct AsyncDrainDecoder {
            reader: UnixStream,
            writer: Option<UnixStream>,
            signaler: Option<thread::JoinHandle<()>>,
        }

        impl Drop for AsyncDrainDecoder {
            fn drop(&mut self) {
                if let Some(handle) = self.signaler.take() {
                    let _ = handle.join();
                }
            }
        }

        impl Decoder for AsyncDrainDecoder {
            fn ready_on(&self) -> Option<BorrowedFd<'_>> {
                Some(self.reader.as_fd())
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::IN | PollFlags::PRI
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                let mut byte = [0u8; 1];
                match self.reader.read(&mut byte) {
                    Ok(1) => match byte[0] {
                        b'f' => Ok(Some((0, 42_000))),
                        b'x' => Err(DecodeError::Device {
                            what: "taking a decoded picture",
                            device: "test".to_owned(),
                            error: std::io::Error::other("decoder fault"),
                        }),
                        _ => Ok(None),
                    },
                    Ok(_) => Ok(None),
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                    Err(err) => Err(DecodeError::Device {
                        what: "reading test decoder",
                        device: "test".to_owned(),
                        error: err,
                    }),
                }
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
            fn flush(&mut self) -> Result<(), DecodeError> {
                if let Some(mut writer) = self.writer.take() {
                    self.signaler = Some(thread::spawn(move || {
                        let _ = writer.write_all(b"e");
                        thread::sleep(Duration::from_millis(55));
                        let _ = writer.write_all(b"f");
                        thread::sleep(Duration::from_millis(55));
                        let _ = writer.write_all(b"x");
                    }));
                }
                Ok(())
            }
        }

        let (reader, writer) = UnixStream::pair().expect("socket pair");
        reader.set_nonblocking(true).expect("nonblocking reader");
        let mut harness = make_test_worker(
            Vec::new(),
            Box::new(AsyncDrainDecoder {
                reader,
                writer: Some(writer),
                signaler: None,
            }),
        );
        assert_eq!(harness.worker.decode_next_frame(), Some((0, 42_000)));
        assert!(!harness.worker.core.shared.has_error());
        assert_eq!(harness.worker.decode_next_frame(), None);
        assert!(harness.worker.core.shared.has_error());
    }

    #[test]
    fn decode_next_frame_eof_drain_exits_on_seek_and_clean_eos() {
        use std::{
            os::{
                fd::{AsFd, BorrowedFd},
                unix::net::UnixStream,
            },
            thread,
        };

        struct IdleAsyncDecoder {
            reader: UnixStream,
            _writer: Option<UnixStream>,
        }

        impl Decoder for IdleAsyncDecoder {
            fn ready_on(&self) -> Option<BorrowedFd<'_>> {
                Some(self.reader.as_fd())
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::IN | PollFlags::PRI
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(None)
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
        }

        let (reader, writer) = UnixStream::pair().expect("socket pair");
        let mut seek_harness = make_test_worker(
            Vec::new(),
            Box::new(IdleAsyncDecoder {
                reader,
                _writer: Some(writer),
            }),
        );
        let tx = seek_harness.cmd_tx.clone();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            let _ = tx.send(Command::Seek(Duration::ZERO, 1));
        });
        let started = Instant::now();
        assert_eq!(seek_harness.worker.decode_next_frame(), None);
        sender.join().expect("seek sender");
        assert!(started.elapsed() < Duration::from_millis(250));
        assert!(!seek_harness.worker.core.stopped);
        assert!(seek_harness.worker.has_queued_seek());

        let (eos_reader, eos_writer) = UnixStream::pair().expect("eos socket pair");
        drop(eos_writer);
        let mut eos_harness = make_test_worker(
            Vec::new(),
            Box::new(IdleAsyncDecoder {
                reader: eos_reader,
                _writer: None,
            }),
        );
        let eos_started = Instant::now();
        assert_eq!(eos_harness.worker.decode_next_frame(), None);
        assert!(eos_started.elapsed() < Duration::from_millis(200));
        assert!(!eos_harness.worker.core.shared.has_error());
    }

    fn populate_two_keyframes(worker: &mut PlaybackRunner<ContainerBackend<File>>) {
        use std::io::Write;
        let Some(&codec) = meridian_media::live::supported_live_encoders().first() else {
            return;
        };
        let mut encoder =
            meridian_media::live::LiveVideoEncoder::open(meridian_media::live::LiveEncoderConfig {
                codec,
                width: 64,
                height: 48,
                fps: 30,
                bitrate_bps: 250_000,
            })
            .expect("encoder opens");
        let rgba = vec![96u8; 64 * 48 * 4];
        let frame0 = encoder
            .encode_rgba(&rgba, 64 * 4, Duration::ZERO)
            .expect("frame 0");
        encoder.request_keyframe();
        let frame1 = encoder
            .encode_rgba(&rgba, 64 * 4, Duration::from_millis(200))
            .expect("frame 1");
        let mut file = tempfile::tempfile().expect("temp media file");
        file.write_all(&frame0.data).expect("write 0");
        let offset1 = frame0.data.len() as u64;
        file.write_all(&frame1.data).expect("write 1");
        worker.backend.stream = file;
        worker.backend.index.video.codec = codec;
        worker.backend.index.video.width = 64;
        worker.backend.index.video.height = 48;
        worker.backend.index.video.samples = vec![
            meridian_media::mp4::VideoSample {
                offset: 0,
                size: frame0.data.len() as u32,
                dts: Duration::ZERO,
                pts: Duration::ZERO,
                duration: Duration::from_millis(200),
                keyframe: true,
            },
            meridian_media::mp4::VideoSample {
                offset: offset1,
                size: frame1.data.len() as u32,
                dts: Duration::from_millis(200),
                pts: Duration::from_millis(200),
                duration: Duration::from_millis(800),
                keyframe: true,
            },
        ];
    }

    #[test]
    fn seek_to_preserves_newer_scrub_position() {
        struct StubDecoder;
        impl Decoder for StubDecoder {
            fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
                None
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::empty()
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(None)
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
        }

        let mut harness = make_test_worker(Vec::new(), Box::new(StubDecoder));
        populate_two_keyframes(&mut harness.worker);

        let gen_first = harness
            .worker
            .core
            .shared
            .set_scrub(Duration::from_millis(200));
        let _gen_drag = harness
            .worker
            .core
            .shared
            .set_scrub(Duration::from_millis(800));
        harness
            .worker
            .seek_to(Duration::from_millis(200), Some(gen_first));
        assert_eq!(harness.worker.core.shared.scrub_position_ms(), Some(800));

        let gen_aba_old = harness
            .worker
            .core
            .shared
            .set_scrub(Duration::from_millis(200));
        let gen_aba_new = harness
            .worker
            .core
            .shared
            .set_scrub(Duration::from_millis(200));
        harness
            .worker
            .seek_to(Duration::from_millis(200), Some(gen_aba_old));
        assert_eq!(harness.worker.core.shared.scrub_position_ms(), Some(200));

        harness
            .worker
            .seek_to(Duration::from_millis(200), Some(gen_aba_new));
        assert_eq!(harness.worker.core.shared.scrub_position_ms(), None);
    }

    #[test]
    fn worker_command_updates_volume_and_rate_and_clamps() {
        struct StubDecoder;
        impl Decoder for StubDecoder {
            fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
                None
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::empty()
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(None)
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
        }

        let mut harness = make_test_worker(Vec::new(), Box::new(StubDecoder));
        assert!(harness.worker.handle_command(Command::SetVolume(0.35)));
        assert!((harness.worker.core.shared.volume() - 0.35).abs() < 1e-6);
        assert!(harness.worker.handle_command(Command::SetMuted(true)));
        assert!(harness.worker.core.shared.muted.load(Ordering::Acquire));
        assert!(
            (harness.worker.core.shared.volume() - 0.35).abs() < 1e-6,
            "muting must preserve volume"
        );
        assert!(harness.worker.handle_command(Command::SetRate(1.5)));
        assert!((harness.worker.core.shared.rate() - 1.5).abs() < 1e-6);
        assert!((harness.worker.core.clock.rate() - 1.5).abs() < 1e-6);
    }

    #[test]
    fn superseded_worker_cannot_mutate_shared_state_or_collide_decoder_gen() {
        struct CountingDecoder {
            returned: Arc<Mutex<Vec<usize>>>,
        }
        impl Decoder for CountingDecoder {
            fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
                None
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::empty()
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Ok(Fed::Accepted)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(Some((0, 500_000)))
            }
            fn give_back(&mut self, slot: usize) -> Result<(), DecodeError> {
                self.returned.lock().expect("returned").push(slot);
                Ok(())
            }
        }

        let returned = Arc::new(Mutex::new(Vec::new()));
        let mut harness = make_test_worker(
            Vec::new(),
            Box::new(CountingDecoder {
                returned: Arc::clone(&returned),
            }),
        );
        let shared = Arc::clone(&harness.worker.core.shared);
        let first_dec_gen = harness.worker.core.decoder_gen;
        let second_worker_gen = shared.advance_worker_gen();
        assert_ne!(second_worker_gen, harness.worker.core.worker_gen);

        let (_tx2, rx2) = mpsc::channel();
        let second_core = PlaybackCore::new(
            "test-2".to_owned(),
            harness.sink.pusher(),
            Arc::clone(&shared),
            rx2,
            second_worker_gen,
            Duration::ZERO,
        );
        assert_ne!(first_dec_gen, second_core.decoder_gen);

        shared.set_position(Duration::from_secs(7));
        shared.ended.store(false, Ordering::Release);
        assert_eq!(harness.worker.decode_next_frame(), None);
        assert!(harness.worker.core.stopped);
        assert!(!harness.worker.handle_command(Command::Play));
        harness.worker.core.set_error("stale error".to_owned());
        harness.worker.core.set_position(Duration::from_secs(99));
        harness.worker.push_slot(3);
        assert!(!shared.has_error());
        assert_eq!(shared.position_ms.load(Ordering::Acquire), 7_000);
        assert_eq!(*returned.lock().expect("returned"), vec![3]);
    }

    #[test]
    fn container_backend_falls_back_to_cpu_when_hardware_decoder_fails() {
        struct RejectingHwDecoder;
        impl Decoder for RejectingHwDecoder {
            fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
                None
            }
            fn ready_for(&self) -> PollFlags {
                PollFlags::empty()
            }
            fn feed(&mut self, _: u64, _: &[u8]) -> Result<Fed, DecodeError> {
                Err(DecodeError::SizeChanged)
            }
            fn buffers(&self) -> DecodeBuffers<'_> {
                DecodeBuffers::Dmabuf(&[])
            }
            fn take(&mut self) -> Result<Option<(usize, u64)>, DecodeError> {
                Ok(None)
            }
            fn give_back(&mut self, _: usize) -> Result<(), DecodeError> {
                Ok(())
            }
        }

        if meridian_media::live::supported_live_encoders().is_empty() {
            return;
        }
        let mut harness = make_test_worker(Vec::new(), Box::new(RejectingHwDecoder));
        populate_two_keyframes(&mut harness.worker);
        harness.worker.backend.hw_disabled = false;
        assert!(harness.worker.backend.decoder.is_hardware());

        let frame = harness.worker.decode_next_frame();
        assert!(frame.is_some(), "CPU fallback must deliver the first frame");
        assert!(!harness.worker.backend.decoder.is_hardware());
        assert!(!harness.worker.core.shared.has_error());
    }
}
