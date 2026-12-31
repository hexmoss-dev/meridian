//! Background decode, A/V clock synchronization, and frame delivery worker for
//! [`super::VideoPlayer`].

mod decode;
mod runner;
mod state;

pub(super) use decode::{
    DmabufSlotCache, HardwareDecoderKind, ShmSlotCache, bgrx_to_rgba_in_place,
    dmabuf_slot_supported, open_cpu_decoder, open_hardware_first, open_v4l2_decoder,
    open_vaapi_decoder, open_vulkan_decoder, poll_decoder, push_decoded_slot,
    select_hardware_first, start_audio_output,
};
#[cfg(feature = "streaming")]
pub(super) use decode::{open_decoder_for, open_indexed_audio_track_with};
pub(super) use runner::{PlaybackBackend, PlaybackRunner};
pub(super) use state::{
    ActiveDecoder, Command, RunOptions, SharedState, apply_mute_command, apply_rate_command,
    apply_volume_command, coalesce_commands, describe_audio_tracks, format_audio_track_info,
};

use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek},
    sync::{
        Arc, PoisonError,
        atomic::Ordering,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use meridian_media::{
    audio::{AudioDecoder, AudioOutput},
    clock::PlaybackClock,
    container::MediaIndex,
    decode::{DecodeBuffers, DecodeError, Decoder, Fed, cpu::CpuDecoder},
};

use rustix::event::PollFlags;

use self::decode::open_audio_track;
use super::VideoError;
#[cfg(feature = "streaming")]
use super::fallback::{CompanionAudio, combine_buffering};
use crate::{error::ArcError, image::FramePusher};

pub(super) const AUDIO_LEAD_TARGET: Duration = Duration::from_millis(200);
pub(super) const AUDIO_RESYNC_THRESHOLD: Duration = Duration::from_millis(300);
const FEED_FULL_POLL_SLICE: Duration = Duration::from_millis(10);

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
    Full,
    EndOfInput,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PollOutcome {
    NoFd,
    Ready(PollFlags),
    Timeout,
    Failed,
}

pub(super) struct PlaybackCore {
    pub(super) media_name: String,
    pub(super) pusher: FramePusher,
    pub(super) shared: Arc<SharedState>,
    pub(super) worker_gen: u64,
    pub(super) commands: Receiver<Command>,
    pub(super) queued_commands: VecDeque<Command>,
    pub(super) decoder_gen: u64,
    pub(super) release_tx: Sender<(u64, usize)>,
    pub(super) release_rx: Receiver<(u64, usize)>,
    pub(super) audio_decoder: Option<AudioDecoder>,
    pub(super) audio_output: Option<AudioOutput>,
    pub(super) pending_frame: Option<(usize, u64)>,
    pub(super) has_presented_frame: bool,
    pub(super) playing: bool,
    pub(super) stopped: bool,
    pub(super) eof_flushed: bool,
    pub(super) audio_clock_synced: bool,
    pub(super) buffering_frozen: bool,
    pub(super) clock: PlaybackClock,
    pub(super) last_notify: Instant,
    pub(super) pcm_buf: Vec<f32>,
    pub(super) shm_slots: ShmSlotCache,
    pub(super) dmabuf_slots: DmabufSlotCache,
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
        let decoder_gen = SharedState::allocate_decoder_gen();
        if shared.is_active_worker(worker_gen) {
            pusher.invalidate_slots();
        }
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
            audio_clock_synced: false,
            buffering_frozen: false,
            clock,
            last_notify: now,
            pcm_buf: Vec::new(),
            shm_slots: ShmSlotCache::default(),
            dmabuf_slots: DmabufSlotCache::default(),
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

    pub(super) fn set_buffering(&mut self, buffering: bool, buffered: Duration) {
        if !self.is_active() {
            return;
        }
        self.shared.set_buffering(buffering, buffered);
        let now = Instant::now();
        if buffering {
            if self.playing && !self.buffering_frozen {
                let pos = self.clock.position(now);
                self.clock.seek(pos, now);
                self.clock.pause(now);
                self.buffering_frozen = true;
            }
        } else if self.buffering_frozen {
            self.buffering_frozen = false;
            if self.playing {
                self.clock.play(now);
            }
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
        self.shm_slots.clear();
        self.dmabuf_slots.clear();
        self.decoder_gen = SharedState::allocate_decoder_gen();
        if self.is_active() {
            self.pusher.invalidate_slots();
        }
    }

    pub(super) fn update_coded_size_for_slot(&self, decoder: &dyn Decoder, slot: usize) {
        let size = match decoder.buffers() {
            DecodeBuffers::Shm(buffers) => buffers.get(slot).map(|shm| (shm.width, shm.height)),
            DecodeBuffers::Dmabuf(planes) => planes
                .get(slot)
                .filter(|p| p.width > 0 && p.height > 0)
                .map(|p| (p.width, p.height)),
        };
        if let Some(size) = size {
            *self
                .shared
                .coded_size
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = size;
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
        self.audio_clock_synced = false;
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
        self.audio_clock_synced = false;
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

impl Drop for PlaybackCore {
    fn drop(&mut self) {
        self.shm_slots.clear();
        self.dmabuf_slots.clear();
        if self.is_active() {
            self.pusher.invalidate_slots();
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
            open_hardware_first(&self.index, &self.packet_buf, core.pusher.dmabuf_device())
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

    fn is_buffered_stream(&self) -> bool {
        #[cfg(feature = "streaming")]
        if self.companion_audio.is_some() {
            return true;
        }
        self.stream.buffering_snapshot(Duration::ZERO).is_some()
    }

    fn update_buffering(&mut self, core: &mut PlaybackCore) {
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
            Ok(Fed::Full) => FeedOutcome::Full,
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
    let decoder = match open_hardware_first(&index, &first_packet, pusher.dmabuf_device()) {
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

#[cfg(test)]
mod tests;
