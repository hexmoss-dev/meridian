//! What the default output plays and the default input hears, taken from
//! PipeWire on a thread of its own, mixed into 48 kHz stereo and encoded as
//! Opus a packet of 20 ms at a time.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};

use pipewire::{
    context::ContextRc,
    core::{CoreRc, Listener, PW_ID_CORE},
    keys,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};

use crate::record::monotonic;

const APP_NAME: &str = "Screen Recording";
const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
/// 20 ms, which Opus encodes best.
pub const PACKET_SAMPLES: usize = 960;
pub const PACKET_DURATION: Duration = Duration::from_millis(20);
const MAX_AHEAD: usize = RATE as usize / 10;
/// `PipeWire` callback jitter allowance (2 Opus packets = 40 ms) before treating
/// a paused stream as a suspension gap or flushing an active dual-source stream
/// whose peer is silent.
const SILENCE_GAP: Duration = Duration::from_millis(40);
const BITRATE: i32 = 160_000;
/// Bounded encoded packet backlog (~10 s of 20 ms Opus packets) so a stalled
/// video capture loop cannot grow audio memory without bound.
const MAX_QUEUED_PACKETS: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error("cannot reach PipeWire: {0}")]
    PipeWire(String),
    #[error("cannot encode Opus: {0}")]
    Opus(String),
}

/// An encoded packet, and when its first sample was heard on the
/// monotonic clock.
pub struct Packet {
    pub at: Duration,
    pub data: Vec<u8>,
}

pub struct Sound {
    packets: mpsc::Receiver<Packet>,
    stop: pipewire::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
    /// Samples the decoder drops at the start, as Opus looks ahead.
    pub pre_skip: u16,
}

impl Sound {
    /// Starts taking what the output plays when `output`, and what the
    /// input hears when `input`.
    ///
    /// # Errors
    /// When PipeWire or Opus cannot be started.
    pub fn start(output: bool, input: bool) -> Result<Self, SoundError> {
        let (packets, heard) = mpsc::sync_channel(MAX_QUEUED_PACKETS);
        let (started, starting) = mpsc::channel();
        let (stop, stopping) = pipewire::channel::channel();
        let thread = thread::Builder::new()
            .name("sound".to_owned())
            .spawn(move || {
                if let Err(error) = run(output, input, &packets, &started, stopping) {
                    let _ = started.send(Err(error));
                }
            })
            .map_err(|error| SoundError::PipeWire(error.to_string()))?;
        let pre_skip = match starting.recv() {
            Ok(Ok(pre_skip)) => pre_skip,
            Ok(Err(error)) => {
                let _ = thread.join();
                return Err(error);
            }
            Err(_) => {
                let _ = thread.join();
                return Err(SoundError::PipeWire("the sound thread ended".to_owned()));
            }
        };
        Ok(Self {
            packets: heard,
            stop,
            thread: Some(thread),
            pre_skip,
        })
    }

    /// The packets encoded since this was asked last.
    pub fn take(&self) -> impl Iterator<Item = Packet> + '_ {
        self.packets.try_iter()
    }

    /// Stops, and returns what was left to encode.
    pub fn stop(mut self) -> Vec<Packet> {
        self.shutdown();
        self.packets.try_iter().collect()
    }

    fn shutdown(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Mixer {
    queues: Vec<VecDeque<f32>>,
    last_heard: Vec<Option<Duration>>,
    started_at: Option<Duration>,
    encoder: opus::Encoder,
    packets: mpsc::SyncSender<Packet>,
    next_at: Option<Duration>,
}

impl Mixer {
    fn heard(&mut self, source: usize, samples: impl Iterator<Item = f32>) {
        self.heard_at(source, monotonic(), samples);
    }

    fn heard_at(&mut self, source: usize, now: Duration, mut samples: impl Iterator<Item = f32>) {
        if let Some(expected_end) = self.expected_timeline_end()
            && now.saturating_sub(expected_end) > SILENCE_GAP
        {
            self.finish();
            self.next_at = Some(self.next_at.map_or(now, |next_at| next_at.max(now)));
        }
        self.started_at.get_or_insert(now);
        self.next_at.get_or_insert(now);
        self.last_heard[source] = Some(now);
        // Push only complete stereo pairs so an odd chunk cannot invert L/R.
        while let (Some(left), Some(right)) = (samples.next(), samples.next()) {
            self.queues[source].push_back(left);
            self.queues[source].push_back(right);
        }
        let packet = PACKET_SAMPLES * CHANNELS;
        loop {
            let longest = self.queues.iter().map(VecDeque::len).max().unwrap_or(0);
            if longest < packet {
                return;
            }
            if self.waiting_for_active_peer(now, packet) && longest < MAX_AHEAD * CHANNELS {
                return;
            }
            self.mix_one_packet();
        }
    }

    fn expected_timeline_end(&self) -> Option<Duration> {
        let next_at = self.next_at?;
        let queued_frames = self.queues.iter().map(VecDeque::len).max().unwrap_or(0) / CHANNELS;
        Some(next_at + frames_duration(queued_frames))
    }

    fn waiting_for_active_peer(&self, now: Duration, packet: usize) -> bool {
        let origin = self.started_at.unwrap_or(now);
        self.queues.iter().enumerate().any(|(index, queue)| {
            if queue.len() >= packet {
                return false;
            }
            let reference = self.last_heard[index].unwrap_or(origin);
            now.saturating_sub(reference) <= SILENCE_GAP
        })
    }

    fn finish(&mut self) {
        while self.queues.iter().any(|queue| !queue.is_empty()) {
            self.mix_one_packet();
        }
    }

    fn mix_one_packet(&mut self) {
        let mixed = self.mix_packet_samples();
        self.encode(&mixed);
    }

    fn mix_packet_samples(&mut self) -> Vec<f32> {
        let packet = PACKET_SAMPLES * CHANNELS;
        let mut mixed = vec![0.0f32; packet];
        for queue in &mut self.queues {
            let taken = queue.len().min(packet);
            for (sum, sample) in mixed.iter_mut().zip(queue.drain(..taken)) {
                if sample.is_finite() {
                    *sum += sample;
                }
            }
        }
        for sample in &mut mixed {
            *sample = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        mixed
    }

    fn encode(&mut self, mixed: &[f32]) {
        let at = self.next_at.unwrap_or_else(monotonic);
        self.next_at = Some(at + PACKET_DURATION);
        let mut data = vec![0u8; 4000];
        match self.encoder.encode_float(mixed, &mut data) {
            Ok(length) => {
                data.truncate(length);
                if let Err(mpsc::TrySendError::Full(_)) = self.packets.try_send(Packet { at, data })
                {
                    tracing::warn!("sound packet queue full; dropping audio packet");
                }
            }
            Err(error) => tracing::warn!("cannot encode sound: {error}"),
        }
    }
}

fn frames_duration(frames: usize) -> Duration {
    let nanos = (frames as u128).saturating_mul(1_000_000_000) / u128::from(RATE);
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

fn run(
    output: bool,
    input: bool,
    packets: &mpsc::SyncSender<Packet>,
    started: &mpsc::Sender<Result<u16, SoundError>>,
    stopping: pipewire::channel::Receiver<()>,
) -> Result<(), SoundError> {
    let failed = |error: pipewire::Error| SoundError::PipeWire(error.to_string());
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(failed)?;
    let context = ContextRc::new(
        &main_loop,
        Some(properties! { *keys::APP_NAME => APP_NAME }),
    )
    .map_err(failed)?;
    let core = context.connect_rc(None).map_err(failed)?;
    let _core_listener = attach_core_error_listener(&core, &main_loop);
    let mut encoder = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)
        .map_err(|error| SoundError::Opus(error.to_string()))?;
    encoder
        .set_bitrate(opus::Bitrate::Bits(BITRATE))
        .map_err(|error| SoundError::Opus(error.to_string()))?;
    let pre_skip = encoder
        .get_lookahead()
        .map_err(|error| SoundError::Opus(error.to_string()))?;
    let sources: Vec<bool> = [output.then_some(true), input.then_some(false)]
        .into_iter()
        .flatten()
        .collect();
    let active_streams = Rc::new(Cell::new(sources.len()));
    let mixer = Rc::new(RefCell::new(Mixer {
        queues: vec![VecDeque::new(); sources.len()],
        last_heard: vec![None; sources.len()],
        started_at: None,
        encoder,
        packets: packets.clone(),
        next_at: None,
    }));
    let streams = sources
        .iter()
        .enumerate()
        .map(|(index, &output)| stream(&core, &main_loop, &active_streams, output, index, &mixer))
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)?;
    let _ = started.send(Ok(u16::try_from(pre_skip).unwrap_or(0)));
    let quitting = main_loop.clone();
    let _stopping = stopping.attach(main_loop.loop_(), move |()| quitting.quit());
    main_loop.run();
    drop(streams);
    mixer.borrow_mut().finish();
    Ok(())
}

fn attach_core_error_listener(core: &CoreRc, main_loop: &MainLoopRc) -> Listener {
    let quitting = main_loop.clone();
    core.add_listener_local()
        .error(move |id, _seq, res, message| {
            if id == PW_ID_CORE {
                tracing::warn!("PipeWire core error ({res}): {message}");
                quitting.quit();
            }
        })
        .register()
}

fn stream_error_exhausted(errored: &mut bool, active_streams: &Cell<usize>) -> bool {
    if *errored {
        return false;
    }
    *errored = true;
    let remaining = active_streams.get().saturating_sub(1);
    active_streams.set(remaining);
    remaining == 0
}

fn stream_properties(output: bool) -> pipewire::properties::PropertiesBox {
    let media_name = if output {
        "Screen recording sound"
    } else {
        "Screen recording microphone"
    };
    let mut properties =
        meridian_pipewire::capture_properties("meridian-recorder", media_name, "960/48000", output);
    properties.insert(*keys::APP_NAME, APP_NAME);
    properties.insert(*keys::MEDIA_ROLE, "Screen");
    properties
}

fn stream(
    core: &CoreRc,
    main_loop: &MainLoopRc,
    active_streams: &Rc<Cell<usize>>,
    output: bool,
    index: usize,
    mixer: &Rc<RefCell<Mixer>>,
) -> Result<(StreamRc, StreamListener<()>), pipewire::Error> {
    let properties = stream_properties(output);
    let stream = StreamRc::new(core.clone(), APP_NAME, properties)?;
    let mixer = Rc::clone(mixer);
    let quitting = main_loop.clone();
    let active = Rc::clone(active_streams);
    let mut errored = false;
    let listener = stream
        .add_local_listener()
        .state_changed(move |_stream, (), _old, new| {
            if let StreamState::Error(message) = new {
                tracing::warn!("PipeWire sound stream error: {message}");
                if stream_error_exhausted(&mut errored, &active) {
                    quitting.quit();
                }
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let offset = data.chunk().offset();
            let size = data.chunk().size();
            let Some(bytes) = data.data() else {
                return;
            };
            mixer
                .borrow_mut()
                .heard(index, meridian_pipewire::f32_samples(bytes, offset, size));
        })
        .register()?;
    let format = meridian_pipewire::f32_format(
        RATE,
        &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR],
    );
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Input,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [format],
    )?;
    Ok((stream, listener))
}

#[cfg(test)]
mod tests;
