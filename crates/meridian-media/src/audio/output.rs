use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use pipewire::{
    context::ContextRc,
    core::PW_ID_CORE,
    keys,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamRc, StreamState},
};

use crate::clock::clamp_rate;

use super::{AudioError, OUTPUT_MAX_CHANNELS};

const MAX_QUEUED_MILLIS: usize = 500;
const PLAYBACK_QUANTUM: usize = 1024;

/// Largest gap between PipeWire `.process()` ticks before the audio clock is
/// considered stalled (for example with zero active sinks or a suspended node)
/// and video falls back to the wall clock.
pub(super) const CLOCK_STALL_TIMEOUT: Duration = Duration::from_millis(300);

/// Grace window after unpausing an established PipeWire stream during which
/// the playback clock holds steady while the sound server resumes `.process()`
/// ticks (for example when switching output profiles after a call).
pub(super) const CLOCK_RESUME_GRACE: Duration = Duration::from_secs(1);

pub(super) struct AudioBuffer {
    pub(super) ring: VecDeque<f32>,
    pub(super) played_frames: u64,
    /// How far playback is between the ring's first frame and its second.
    pub(super) phase: f64,
    origin_nanos: u64,
}

pub(super) struct SharedAudio {
    pub(super) buffer: Mutex<AudioBuffer>,
    sample_rate: u32,
    channels: usize,
    epoch: Instant,
    pub(super) paused: AtomicBool,
    pub(super) muted: AtomicBool,
    pub(super) alive: AtomicBool,
    pub(super) streaming: AtomicBool,
    /// Monotonic nanoseconds since `epoch` of the latest unpaused `.process()`
    /// tick (`0` before any tick has occurred).
    last_tick_ns: AtomicU64,
    /// Monotonic nanoseconds since `epoch` when playback was last unpaused
    /// (`0` if never unpaused after a pause).
    unpaused_at_ns: AtomicU64,
    /// `f32` bits of the gain in `0.0..=1.0`.
    pub(super) volume: AtomicU32,
    /// `f32` bits of the playback rate in [`crate::clock::PLAYBACK_RATES`].
    pub(super) rate: AtomicU32,
}

impl SharedAudio {
    pub(super) fn new(sample_rate: u32, channels: usize, paused: bool) -> Self {
        Self {
            buffer: Mutex::new(AudioBuffer {
                ring: VecDeque::new(),
                played_frames: 0,
                phase: 0.0,
                origin_nanos: 0,
            }),
            sample_rate,
            channels,
            epoch: Instant::now(),
            paused: AtomicBool::new(paused),
            muted: AtomicBool::new(false),
            alive: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            last_tick_ns: AtomicU64::new(0),
            unpaused_at_ns: AtomicU64::new(0),
            volume: AtomicU32::new(1.0f32.to_bits()),
            rate: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    fn monotonic_ns(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.epoch).as_nanos())
            .unwrap_or(u64::MAX)
            .max(1)
    }

    pub(super) fn is_clock_active_at(&self, now: Instant) -> bool {
        if !self.alive.load(Ordering::Acquire)
            || !self.streaming.load(Ordering::Acquire)
            || self.paused.load(Ordering::Acquire)
        {
            return false;
        }
        let last = self.last_tick_ns.load(Ordering::Acquire);
        if last == 0 {
            return false;
        }
        let current = self.monotonic_ns(now);
        let stall_ns = u64::try_from(CLOCK_STALL_TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        current.saturating_sub(last) <= stall_ns
    }

    pub(super) fn is_clock_holding_at(&self, now: Instant) -> bool {
        if !self.alive.load(Ordering::Acquire) || self.paused.load(Ordering::Acquire) {
            return false;
        }
        let last = self.last_tick_ns.load(Ordering::Acquire);
        if last == 0 || self.is_clock_active_at(now) {
            return false;
        }
        let current = self.monotonic_ns(now);
        let unpaused_at = self.unpaused_at_ns.load(Ordering::Acquire);
        let resume_ns = u64::try_from(CLOCK_RESUME_GRACE.as_nanos()).unwrap_or(u64::MAX);
        if unpaused_at != 0 && current.saturating_sub(unpaused_at) <= resume_ns {
            return true;
        }
        let stall_ns = u64::try_from(CLOCK_STALL_TIMEOUT.as_nanos()).unwrap_or(u64::MAX);
        !self.streaming.load(Ordering::Acquire) && current.saturating_sub(last) <= stall_ns
    }

    pub(super) fn set_paused_at(&self, paused: bool, now: Instant) {
        let was_paused = self.paused.swap(paused, Ordering::AcqRel);
        if was_paused && !paused {
            self.unpaused_at_ns
                .store(self.monotonic_ns(now), Ordering::Release);
        }
    }

    pub(super) fn max_samples(&self) -> usize {
        let max_frames = ((self.sample_rate as usize).saturating_mul(MAX_QUEUED_MILLIS) / 1000)
            .max(PLAYBACK_QUANTUM);
        max_frames.saturating_mul(self.channels)
    }

    pub(super) fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Acquire))
    }

    fn rate(&self) -> f32 {
        f32::from_bits(self.rate.load(Ordering::Acquire))
    }

    /// Fills `out` with whole frames, stepping through the queue `rate`
    /// frames per frame written and interpolating between neighbors.
    pub(super) fn pull(&self, out: &mut [f32]) {
        if self.paused.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        self.last_tick_ns
            .store(self.monotonic_ns(Instant::now()), Ordering::Release);
        let gain = if self.muted.load(Ordering::Acquire) {
            0.0
        } else {
            self.volume()
        };
        let step = f64::from(self.rate());
        // Never block the PipeWire RT callback on the decode thread's mutex.
        let Ok(mut state) = self.buffer.try_lock() else {
            out.fill(0.0);
            return;
        };
        let channels = self.channels.max(1);
        for frame in out.chunks_mut(channels) {
            while state.phase >= 1.0 && state.ring.len() >= channels {
                state.ring.drain(..channels);
                state.phase -= 1.0;
                state.played_frames = state.played_frames.saturating_add(1);
            }
            if state.ring.len() < channels {
                state.phase = 0.0;
                frame.fill(0.0);
                continue;
            }
            let weight = state.phase as f32;
            for (channel, slot) in frame.iter_mut().enumerate() {
                let current = state.ring[channel];
                let next = state
                    .ring
                    .get(channels + channel)
                    .copied()
                    .unwrap_or(current);
                *slot = (current + (next - current) * weight) * gain;
            }
            state.phase += step;
            while state.phase >= 1.0 && state.ring.len() >= channels {
                state.ring.drain(..channels);
                state.phase -= 1.0;
                state.played_frames = state.played_frames.saturating_add(1);
            }
        }
    }
}

enum Control {
    SetActive(bool),
    Stop,
}

/// PipeWire F32LE audio playback sink with sample-counted clock for A/V sync.
pub struct AudioOutput {
    shared: Arc<SharedAudio>,
    control: pipewire::channel::Sender<Control>,
    thread: Option<thread::JoinHandle<()>>,
}

impl AudioOutput {
    /// Starts a PipeWire audio playback stream for `sample_rate` Hz and `channels`.
    ///
    /// # Errors
    /// When the playback thread cannot be spawned or PipeWire cannot connect.
    pub fn start(
        media_name: &str,
        sample_rate: u32,
        channels: usize,
        start_paused: bool,
    ) -> Result<Self, AudioError> {
        let channels = channels.clamp(1, OUTPUT_MAX_CHANNELS);
        let shared = Arc::new(SharedAudio::new(
            sample_rate.max(8_000),
            channels,
            start_paused,
        ));
        let (control, receiver) = pipewire::channel::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread_shared = Arc::clone(&shared);
        let name = media_name.to_owned();
        let thread = thread::Builder::new()
            .name("video-audio".to_owned())
            .spawn(move || {
                run_pipewire(&thread_shared, receiver, &name, start_paused, &ready_tx);
                thread_shared.alive.store(false, Ordering::Release);
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shared,
                control,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(AudioError::PipeWire(pipewire::Error::CreationFailed))
            }
        }
    }

    /// Output sample rate configured on this PipeWire stream.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.shared.sample_rate
    }

    /// Output channel count configured on this PipeWire stream.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.shared.channels
    }

    /// Whether output is currently muted.
    #[must_use]
    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Acquire)
    }

    /// Whether the PipeWire playback stream is still running.
    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    /// Whether the PipeWire stream is actively streaming and advancing its
    /// sample clock (false when paused, disconnected, unlinked with zero sinks,
    /// or stalled).
    pub fn is_clock_active(&self) -> bool {
        self.shared.is_clock_active_at(Instant::now())
    }

    /// Whether an established PipeWire stream is briefly holding its clock
    /// while resuming from unpause or transiently suspended by the sound server.
    pub fn is_clock_holding(&self) -> bool {
        self.shared.is_clock_holding_at(Instant::now())
    }

    /// Pushes interleaved `f32` samples into the playback buffer, keeping whole
    /// multi-channel frames intact.
    pub fn push(&self, samples: &[f32]) {
        let channels = self.shared.channels.max(1);
        let cap = self.shared.max_samples();
        let mut state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let room = cap.saturating_sub(state.ring.len());
        let aligned = samples.len().min(room);
        let aligned = aligned - (aligned % channels);
        state.ring.extend(samples[..aligned].iter().copied());
    }

    /// Media duration of decoded audio currently buffered waiting to play;
    /// it plays out in this time divided by the playback rate.
    pub fn queued_duration(&self) -> Duration {
        let samples = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ring
            .len();
        frames_to_duration(
            (samples / self.shared.channels.max(1)) as u64,
            self.shared.sample_rate,
        )
    }

    /// Resets queued audio and sets the master clock origin after a seek.
    pub fn reset(&self, position: Duration) {
        let mut state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.ring.clear();
        state.played_frames = 0;
        state.phase = 0.0;
        state.origin_nanos = u64::try_from(position.as_nanos()).unwrap_or(u64::MAX);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.set_paused_at(paused, Instant::now());
        let _ = self.control.send(Control::SetActive(!paused));
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Release);
    }

    /// Sets the gain, `0.0` silent to `1.0` full, clamped to that range with
    /// NaN read as silence; muting stays separate and keeps the volume.
    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_nan() {
            0.0
        } else {
            volume.clamp(0.0, 1.0)
        };
        self.shared
            .volume
            .store(volume.to_bits(), Ordering::Release);
    }

    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }

    /// Sets the playback rate, clamped to [`crate::clock::PLAYBACK_RATES`]:
    /// queued samples are resampled so the media clock in
    /// [`Self::position`] advances `rate` times as fast as the wall clock.
    pub fn set_rate(&self, rate: f32) {
        self.shared
            .rate
            .store(clamp_rate(rate).to_bits(), Ordering::Release);
    }

    pub fn rate(&self) -> f32 {
        self.shared.rate()
    }

    /// Current media position measured by samples consumed by PipeWire.
    pub fn position(&self) -> Duration {
        let state = self
            .shared
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let origin = Duration::from_nanos(state.origin_nanos);
        let played = frames_to_duration(state.played_frames, self.shared.sample_rate);
        let between = Duration::from_secs_f64(state.phase / f64::from(self.shared.sample_rate));
        origin.saturating_add(played).saturating_add(between)
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub(super) fn frames_to_duration(frames: u64, sample_rate: u32) -> Duration {
    let nanos = (u128::from(frames) * 1_000_000_000) / u128::from(sample_rate.max(1));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

fn channel_positions(channels: usize) -> &'static [u32] {
    if channels == 1 {
        &[spa_sys::SPA_AUDIO_CHANNEL_MONO]
    } else {
        &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR]
    }
}

fn run_pipewire(
    shared: &Arc<SharedAudio>,
    receiver: pipewire::channel::Receiver<Control>,
    media_name: &str,
    start_paused: bool,
    ready: &mpsc::SyncSender<Result<(), AudioError>>,
) {
    let connected = setup_pipewire(shared, media_name, start_paused);
    let (main_loop, stream, _core_listener, _stream_listener) = match connected {
        Ok(parts) => {
            shared.alive.store(true, Ordering::Release);
            let _ = ready.send(Ok(()));
            parts
        }
        Err(error) => {
            tracing::warn!("audio playback unavailable: {error}");
            let _ = ready.send(Err(error));
            return;
        }
    };
    let loop_ref = main_loop.clone();
    let stream_ref = stream.clone();
    let _receiver = receiver.attach(main_loop.loop_(), move |message| match message {
        Control::SetActive(active) => {
            let _ = stream_ref.set_active(active);
        }
        Control::Stop => loop_ref.quit(),
    });
    main_loop.run();
    shared.streaming.store(false, Ordering::Release);
}

type PipewireSetup = (
    MainLoopRc,
    StreamRc,
    pipewire::core::Listener,
    pipewire::stream::StreamListener<()>,
);

fn setup_pipewire(
    shared: &Arc<SharedAudio>,
    media_name: &str,
    start_paused: bool,
) -> Result<PipewireSetup, AudioError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let core_loop = main_loop.clone();
    let core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            if id == PW_ID_CORE {
                tracing::warn!("PipeWire core error {res}: {message}");
                core_loop.quit();
            }
        })
        .register();
    let latency = format!("{PLAYBACK_QUANTUM}/{}", shared.sample_rate);
    let stream = StreamRc::new(
        core,
        "meridian-media",
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Playback",
            *keys::MEDIA_ROLE => "Movie",
            *keys::MEDIA_NAME => media_name,
            *keys::NODE_LATENCY => latency.as_str(),
        },
    )?;
    let channels = shared.channels;
    let stride = i32::try_from(channels * size_of::<f32>()).unwrap_or(8);
    let mut scratch = vec![0.0f32; PLAYBACK_QUANTUM * 4 * channels];
    let pulled = Arc::clone(shared);
    let state_shared = Arc::clone(shared);
    let state_loop = main_loop.clone();
    let listener = stream
        .add_local_listener()
        .state_changed(move |_stream, (), _old, new| {
            state_shared
                .streaming
                .store(matches!(new, StreamState::Streaming), Ordering::Release);
            if let StreamState::Error(reason) = new {
                tracing::warn!("PipeWire audio stream error: {reason}");
                state_loop.quit();
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let stride_usize = stride.cast_unsigned() as usize;
            let requested = match buffer.requested() {
                0 => PLAYBACK_QUANTUM,
                count => usize::try_from(count).unwrap_or(PLAYBACK_QUANTUM),
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let Some(bytes) = data.data() else {
                return;
            };
            let frames = (bytes.len() / stride_usize)
                .min(requested)
                .min(PLAYBACK_QUANTUM * 4);
            let samples = &mut scratch[..frames * channels];
            pulled.pull(samples);
            for (dst, sample) in bytes
                .as_chunks_mut::<{ size_of::<f32>() }>()
                .0
                .iter_mut()
                .zip(samples.iter())
            {
                dst.copy_from_slice(&sample.to_le_bytes());
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride;
            *chunk.size_mut() = (frames * stride_usize) as u32;
        })
        .register()?;
    let format = meridian_pipewire::f32_format(shared.sample_rate, channel_positions(channels));
    let pod = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    let mut flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS;
    if start_paused {
        flags |= StreamFlags::INACTIVE;
    }
    stream.connect(Direction::Output, None, flags, &mut [pod])?;
    Ok((main_loop, stream, core_listener, listener))
}
