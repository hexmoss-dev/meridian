//! Shared playback state, worker command queue, track metadata, and decoder wrapper.

use std::{
    collections::VecDeque,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use meridian_media::{
    audio::AudioOutput,
    clock::{PlaybackClock, clamp_rate},
    decode::{Decoder, cpu::CpuDecoder},
    mp4::AudioTrack,
};

use crate::video::{
    AudioTrackInfo, QualityInfo,
    subtitles::{SubtitleBank, SubtitleTrackInfo},
};

#[derive(Clone, Copy)]
pub(in crate::video) enum Command {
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
pub(in crate::video) struct ScrubState {
    position_ms: Option<u64>,
    generation: u64,
}

pub(in crate::video) struct TrackCatalog {
    pub audio_tracks: Vec<AudioTrackInfo>,
    pub active_audio_track: Option<usize>,
    pub qualities: Vec<QualityInfo>,
    pub active_quality: Option<usize>,
}

pub(in crate::video) struct SharedState {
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
    pub(in crate::video) fn new(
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

    pub(in crate::video) fn active_worker_gen(&self) -> u64 {
        self.active_worker_gen.load(Ordering::Acquire)
    }

    pub(in crate::video) fn is_active_worker(&self, worker_gen: u64) -> bool {
        self.active_worker_gen.load(Ordering::Acquire) == worker_gen
    }

    pub(in crate::video) fn advance_worker_gen(&self) -> u64 {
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

    pub(in crate::video) fn allocate_decoder_gen(&self) -> u64 {
        let next = self.next_decoder_gen.fetch_add(1, Ordering::AcqRel);
        if next == 0 {
            self.next_decoder_gen.fetch_add(1, Ordering::AcqRel)
        } else {
            next
        }
    }

    pub(in crate::video) fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Acquire))
    }

    pub(in crate::video) fn set_volume(&self, volume: f32) -> f32 {
        let clamped = clamp_volume(volume);
        self.volume_bits.store(clamped.to_bits(), Ordering::Release);
        clamped
    }

    pub(in crate::video) fn rate(&self) -> f32 {
        f32::from_bits(self.rate_bits.load(Ordering::Acquire))
    }

    pub(in crate::video) fn set_rate(&self, rate: f32) -> f32 {
        let clamped = clamp_rate(rate);
        self.rate_bits.store(clamped.to_bits(), Ordering::Release);
        clamped
    }

    pub(in crate::video) fn set_position(&self, at: Duration) {
        let ms = u64::try_from(at.as_millis()).unwrap_or(u64::MAX);
        self.position_ms.store(ms, Ordering::Release);
    }

    pub(in crate::video) fn set_buffering(&self, buffering: bool, buffered: Duration) {
        let prev_buf = self.buffering.swap(buffering, Ordering::AcqRel);
        let ms = u64::try_from(buffered.as_millis()).unwrap_or(u64::MAX);
        self.buffered_ms.store(ms, Ordering::Release);
        if prev_buf != buffering {
            self.signal();
        }
    }

    pub(in crate::video) fn set_scrub(&self, position: Duration) -> u64 {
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

    pub(in crate::video) fn scrub_position_ms(&self) -> Option<u64> {
        self.scrub
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .position_ms
    }

    pub(in crate::video) fn clear_scrub_if(&self, generation: u64) {
        let mut scrub = self.scrub.lock().unwrap_or_else(PoisonError::into_inner);
        if scrub.generation == generation {
            scrub.position_ms = None;
        }
    }

    pub(in crate::video) fn set_error(&self, message: String) {
        self.playing.store(false, Ordering::Release);
        self.buffering.store(false, Ordering::Release);
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
        self.signal();
    }

    pub(in crate::video) fn clear_error(&self) {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(in crate::video) fn has_error(&self) -> bool {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub(in crate::video) fn error_message(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(in crate::video) fn set_active_audio_track(&self, active: Option<usize>) {
        self.catalog
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_audio_track = active;
    }

    pub(in crate::video) fn subtitle_snapshot(
        &self,
        position: Duration,
    ) -> (Vec<SubtitleTrackInfo>, Option<usize>, Vec<String>) {
        let bank = self
            .subtitles
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (bank.tracks(), bank.active(), bank.lines_at(position))
    }

    pub(in crate::video) fn signal(&self) {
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

pub(in crate::video) fn clamp_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(in crate::video) fn format_audio_track_info(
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

pub(in crate::video) fn describe_audio_tracks(tracks: &[AudioTrack]) -> Vec<AudioTrackInfo> {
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

pub(in crate::video) struct RunOptions {
    pub media_name: String,
    pub start_at: Duration,
    pub auto_play: bool,
    pub worker_gen: u64,
}

pub(in crate::video) enum ActiveDecoder {
    Hardware(Box<dyn Decoder>),
    Cpu(CpuDecoder),
}

impl ActiveDecoder {
    pub(in crate::video) fn as_decoder(&self) -> &dyn Decoder {
        match self {
            Self::Hardware(dec) => &**dec,
            Self::Cpu(dec) => dec,
        }
    }

    pub(in crate::video) fn as_decoder_mut(&mut self) -> &mut dyn Decoder {
        match self {
            Self::Hardware(dec) => &mut **dec,
            Self::Cpu(dec) => dec,
        }
    }

    pub(in crate::video) fn is_hardware(&self) -> bool {
        matches!(self, Self::Hardware(_))
    }

    pub(in crate::video) fn reset_cpu(&mut self) -> bool {
        if let Self::Cpu(cpu) = self {
            cpu.reset();
            true
        } else {
            false
        }
    }

    #[cfg(feature = "streaming")]
    pub(in crate::video) fn into_boxed(self) -> Box<dyn Decoder> {
        match self {
            Self::Hardware(dec) => dec,
            Self::Cpu(dec) => Box::new(dec),
        }
    }
}

pub(in crate::video) fn apply_mute_command(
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

pub(in crate::video) fn apply_volume_command(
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

pub(in crate::video) fn apply_rate_command(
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

pub(in crate::video) fn coalesce_commands(queue: &mut VecDeque<Command>) -> Vec<Command> {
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
