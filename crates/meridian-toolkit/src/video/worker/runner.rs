//! Generic playback loop, command dispatch, seeking, and A/V clock runner.

use std::{
    sync::{
        atomic::Ordering,
        mpsc::{RecvTimeoutError, TryRecvError},
    },
    time::{Duration, Instant},
};

use meridian_media::decode::{DecodeError, Decoder};
use rustix::event::PollFlags;

use super::{
    AUDIO_RESYNC_THRESHOLD, Command, FeedOutcome, PlaybackCore, PollOutcome, apply_mute_command,
    apply_rate_command, apply_volume_command, coalesce_commands, dmabuf_slot_supported,
    poll_decoder, push_decoded_slot,
};
use crate::video::VideoError;

const LATE_DROP_THRESHOLD: Duration = Duration::from_millis(80);
const SLEEP_SLICE: Duration = Duration::from_millis(12);
const NOTIFY_INTERVAL: Duration = Duration::from_millis(200);
// Bounds waiting for an async hardware decoder to emit its next trailing frame after flush.
const EOF_DRAIN_DEADLINE: Duration = Duration::from_millis(500);
const EOF_POLL_SLICE: Duration = Duration::from_millis(20);
// Ends EOF drain when a driver keeps the fd ready while returning EPIPE/Ok(None) at EOS.
const MAX_EMPTY_EOF_WAKEUPS: u32 = 8;

enum TakeOutcome {
    Frame(usize, u64),
    Pending,
    Failed(DecodeError),
}

enum DrainOutcome {
    Frame(usize, u64),
    Failed(DecodeError),
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotDecision {
    Ready(usize, u64),
    Retry,
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AudioClockSample {
    Active(Duration),
    Holding(Duration),
    Inactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ClockStep {
    pub(super) position: Duration,
    pub(super) resync_audio_to: Option<Duration>,
}

pub(super) fn reconcile_audio_clock(
    audio_clock_synced: &mut bool,
    clock: &mut meridian_media::clock::PlaybackClock,
    sample: AudioClockSample,
    now: Instant,
) -> ClockStep {
    match sample {
        AudioClockSample::Active(pos) => {
            if !*audio_clock_synced {
                let wall = clock.position(now);
                *audio_clock_synced = true;
                if wall.abs_diff(pos) > AUDIO_RESYNC_THRESHOLD {
                    return ClockStep {
                        position: wall,
                        resync_audio_to: Some(wall),
                    };
                }
            }
            clock.seek(pos, now);
            ClockStep {
                position: pos,
                resync_audio_to: None,
            }
        }
        AudioClockSample::Holding(pos) if *audio_clock_synced => {
            clock.seek(pos, now);
            ClockStep {
                position: pos,
                resync_audio_to: None,
            }
        }
        AudioClockSample::Holding(_) | AudioClockSample::Inactive => {
            *audio_clock_synced = false;
            ClockStep {
                position: clock.position(now),
                resync_audio_to: None,
            }
        }
    }
}

pub(in crate::video) trait PlaybackBackend {
    fn duration(&self) -> Duration;
    fn decoder(&self) -> Option<&dyn Decoder>;
    fn decoder_mut(&mut self) -> Option<&mut (dyn Decoder + '_)>;
    fn has_more_video(&self) -> bool;
    fn audio_at_eof(&self) -> bool;
    fn is_buffered_stream(&self) -> bool {
        false
    }
    fn resync_audio_to(&mut self, _wall: Duration) {}
    fn update_buffering(&mut self, _core: &mut PlaybackCore) {}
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

pub(in crate::video) struct PlaybackRunner<B: PlaybackBackend> {
    pub(in crate::video) core: PlaybackCore,
    pub(in crate::video) backend: B,
}

impl<B: PlaybackBackend> PlaybackRunner<B> {
    pub(in crate::video) fn new(core: PlaybackCore, backend: B) -> Self {
        Self { core, backend }
    }

    pub(in crate::video) fn run_session(&mut self, start_at: Duration, auto_play: bool) {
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
            self.backend.update_buffering(&mut self.core);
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

    pub(in crate::video) fn step_playing(&mut self) -> bool {
        if !self.core.is_active() {
            self.core.stopped = true;
            return false;
        }
        let before_io = Instant::now();
        let clock_before_io = self.current_clock_position(before_io);
        self.backend.pump_audio(&mut self.core);
        if self.core.pending_frame.is_none() {
            self.core.pending_frame = self.decode_next_frame();
            if self.core.stopped || !self.core.is_active() {
                return false;
            }
        }
        self.reanchor_after_io_stall(before_io, clock_before_io);
        let Some((slot, pts_us)) = self.core.pending_frame else {
            if !self.core.queued_commands.is_empty() {
                return true;
            }
            self.handle_missing_frame();
            return true;
        };
        self.backend.update_buffering(&mut self.core);
        if self.core.buffering_frozen {
            return self.wait_for_command(SLEEP_SLICE);
        }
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

    fn reanchor_after_io_stall(&mut self, before_io: Instant, clock_before_io: Duration) {
        if !self.core.playing || !self.backend.is_buffered_stream() {
            return;
        }
        if self.core.audio_clock_synced
            && matches!(
                self.sample_audio_clock(),
                AudioClockSample::Active(_) | AudioClockSample::Holding(_)
            )
        {
            return;
        }
        if before_io.elapsed() > LATE_DROP_THRESHOLD {
            self.core.clock.seek(clock_before_io, Instant::now());
        }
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

    pub(in crate::video) fn handle_command(&mut self, command: Command) -> bool {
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
        if !self.core.playing {
            if self.core.is_active() {
                self.core.shared.playing.store(false, Ordering::Release);
            }
            if let Some(output) = &self.core.audio_output {
                output.set_paused(true);
            }
            return;
        }
        let now = Instant::now();
        let pos = self.current_clock_position(now);
        self.core.clock.seek(pos, now);
        self.core.clock.pause(now);
        self.core.playing = false;
        self.core.buffering_frozen = false;
        if self.core.is_active() {
            self.core.shared.playing.store(false, Ordering::Release);
            self.core.set_position(pos);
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
        if self.core.shared.buffering.load(Ordering::Acquire) {
            self.core.buffering_frozen = true;
        } else {
            self.core.buffering_frozen = false;
            self.core.clock.play(Instant::now());
        }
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

    pub(in crate::video) fn seek_to(&mut self, target: Duration, scrub_gen: Option<u64>) {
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
        self.core.pusher.cancel_pending_frame();
        self.reclaim_released();
        if !self
            .backend
            .seek_backend(&mut self.core, clamped, scrub_gen)
        {
            return;
        }
        self.present_seek_frame(clamped, scrub_gen);
    }

    fn decode_seek_target(
        &mut self,
        clamped: Duration,
    ) -> (Option<(usize, Duration)>, Option<Duration>) {
        let mut shown = None;
        let mut last_skipped_pts = None;
        while let Some((slot, pts_us)) = self.decode_next_frame() {
            let pts = Duration::from_micros(pts_us);
            let keep = pts >= clamped
                || !self.backend.decoder().is_some_and(|dec| {
                    matches!(dec.buffers(), meridian_media::decode::DecodeBuffers::Shm(_))
                });
            if keep {
                if let Some((prev_slot, _)) = shown.replace((slot, pts))
                    && let Some(dec) = self.backend.decoder_mut()
                {
                    let _ = dec.give_back(prev_slot);
                }
                if pts >= clamped {
                    break;
                }
            } else {
                last_skipped_pts = Some(pts);
                if let Some(dec) = self.backend.decoder_mut() {
                    let _ = dec.give_back(slot);
                }
            }
        }
        (shown, last_skipped_pts)
    }

    fn present_seek_frame(&mut self, clamped: Duration, scrub_gen: Option<u64>) {
        let (shown, last_skipped_pts) = self.decode_seek_target(clamped);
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
        let landed = if let Some((slot, pts)) = shown {
            self.push_slot(slot);
            pts
        } else {
            last_skipped_pts.unwrap_or(clamped)
        };
        self.core.clock.seek(landed, Instant::now());
        if let Some(output) = &self.core.audio_output {
            output.reset(landed);
        }
        self.core.set_position(landed);
        self.core.finish_scrub(scrub_gen);
        self.core.signal();
    }

    fn sample_audio_clock(&self) -> AudioClockSample {
        let audio_eof = self.backend.audio_at_eof();
        let Some(output) = &self.core.audio_output else {
            return AudioClockSample::Inactive;
        };
        if audio_eof && output.queued_duration().is_zero() {
            return AudioClockSample::Inactive;
        }
        if output.is_clock_active() {
            AudioClockSample::Active(output.position())
        } else if output.is_clock_holding() {
            AudioClockSample::Holding(output.position())
        } else {
            AudioClockSample::Inactive
        }
    }

    fn current_clock_position(&self, now: Instant) -> Duration {
        match self.sample_audio_clock() {
            AudioClockSample::Active(pos) | AudioClockSample::Holding(pos)
                if self.core.audio_clock_synced =>
            {
                pos
            }
            _ => self.core.clock.position(now),
        }
    }

    fn master_clock(&mut self) -> Duration {
        let now = Instant::now();
        let sample = self.sample_audio_clock();
        let step = reconcile_audio_clock(
            &mut self.core.audio_clock_synced,
            &mut self.core.clock,
            sample,
            now,
        );
        if let Some(wall) = step.resync_audio_to {
            self.backend.resync_audio_to(wall);
            if let Some(decoder) = &mut self.core.audio_decoder {
                decoder.reset();
            }
            if let Some(output) = &self.core.audio_output {
                output.reset(wall);
            }
        }
        step.position
    }

    pub(in crate::video) fn has_queued_seek(&self) -> bool {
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
            Err(error) => TakeOutcome::Failed(error),
        }
    }

    fn drain_eof_frame(&mut self) -> DrainOutcome {
        if self.backend.decoder().and_then(Decoder::ready_on).is_none() {
            return DrainOutcome::Done;
        }
        let deadline = Instant::now() + EOF_DRAIN_DEADLINE;
        let mut empty_wakeups = 0u32;
        loop {
            if self.should_abort_decode() {
                return DrainOutcome::Done;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return DrainOutcome::Done;
            };
            let Some(dec) = self.backend.decoder() else {
                return DrainOutcome::Done;
            };
            let revents = match poll_decoder(dec, remaining.min(EOF_POLL_SLICE)) {
                PollOutcome::NoFd | PollOutcome::Failed => return DrainOutcome::Done,
                PollOutcome::Timeout => {
                    empty_wakeups = 0;
                    None
                }
                PollOutcome::Ready(flags) => Some(flags),
            };
            self.reclaim_released();
            match self.take_decoded_frame() {
                TakeOutcome::Frame(slot, pts_us) => return DrainOutcome::Frame(slot, pts_us),
                TakeOutcome::Failed(error) => return DrainOutcome::Failed(error),
                TakeOutcome::Pending => {}
            }
            if let Some(flags) = revents {
                if flags.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
                    return DrainOutcome::Done;
                }
                empty_wakeups += 1;
                if empty_wakeups >= MAX_EMPTY_EOF_WAKEUPS {
                    return DrainOutcome::Done;
                }
            }
        }
    }

    fn recover_or_record_decode_error(&mut self, error: &DecodeError) -> bool {
        if self.backend.fallback_to_cpu(&mut self.core) {
            return true;
        }
        self.core.record_decode_error(error);
        false
    }

    fn flush_decoder_eof(&mut self) -> bool {
        self.core.eof_flushed = true;
        if let Some(dec) = self.backend.decoder_mut()
            && let Err(error) = dec.flush()
        {
            return self.recover_or_record_decode_error(&error);
        }
        true
    }

    fn decoded_slot_supported(&self, slot: usize) -> bool {
        self.backend
            .decoder()
            .is_none_or(|dec| dmabuf_slot_supported(dec, slot, &self.core.pusher))
    }

    fn accept_or_fallback_slot(&mut self, slot: usize, pts_us: u64) -> SlotDecision {
        if self.decoded_slot_supported(slot) {
            return SlotDecision::Ready(slot, pts_us);
        }
        if let Some(dec) = self.backend.decoder_mut() {
            let _ = dec.give_back(slot);
        }
        if self.backend.fallback_to_cpu(&mut self.core) {
            return SlotDecision::Retry;
        }
        self.core
            .set_error(VideoError::UnsupportedPixelFormat.to_string());
        SlotDecision::Stop
    }

    pub(in crate::video) fn decode_next_frame(&mut self) -> Option<(usize, u64)> {
        loop {
            if self.should_abort_decode() {
                return None;
            }
            self.reclaim_released();
            match self.take_decoded_frame() {
                TakeOutcome::Frame(slot, pts_us) => {
                    match self.accept_or_fallback_slot(slot, pts_us) {
                        SlotDecision::Ready(slot, pts) => return Some((slot, pts)),
                        SlotDecision::Retry => continue,
                        SlotDecision::Stop => return None,
                    }
                }
                TakeOutcome::Failed(error) if self.recover_or_record_decode_error(&error) => {
                    continue;
                }
                TakeOutcome::Failed(_) => return None,
                TakeOutcome::Pending => {}
            }
            if !self.core.eof_flushed {
                match self.backend.feed_next_video(&mut self.core) {
                    FeedOutcome::Accepted => continue,
                    FeedOutcome::Full => {
                        if let Some(dec) = self.backend.decoder_mut() {
                            self.core.wait_on_full_decoder(dec);
                        }
                        if self.core.playing
                            && self.pull_commands()
                            && !self.core.queued_commands.is_empty()
                        {
                            return None;
                        }
                        continue;
                    }
                    FeedOutcome::DecodeFailed(error)
                        if self.recover_or_record_decode_error(&error) =>
                    {
                        continue;
                    }
                    FeedOutcome::HardwareError(message) => {
                        if self.backend.fallback_to_cpu(&mut self.core) {
                            continue;
                        }
                        self.core.set_error(message);
                        return None;
                    }
                    FeedOutcome::EndOfInput if self.flush_decoder_eof() => continue,
                    FeedOutcome::DecodeFailed(_)
                    | FeedOutcome::Failed
                    | FeedOutcome::EndOfInput => {
                        return None;
                    }
                }
            }
            match self.drain_eof_frame() {
                DrainOutcome::Frame(slot, pts_us) => {
                    match self.accept_or_fallback_slot(slot, pts_us) {
                        SlotDecision::Ready(slot, pts) => return Some((slot, pts)),
                        SlotDecision::Retry => continue,
                        SlotDecision::Stop => return None,
                    }
                }
                DrainOutcome::Failed(error) if self.recover_or_record_decode_error(&error) => {
                    continue;
                }
                DrainOutcome::Failed(_) => return None,
                DrainOutcome::Done => {}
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

    pub(in crate::video) fn push_slot(&mut self, slot: usize) {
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
            &mut self.core.shm_slots,
            &mut self.core.dmabuf_slots,
        );
    }
}
