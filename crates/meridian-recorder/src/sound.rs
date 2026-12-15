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
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};

use crate::record::monotonic;

const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
/// 20 ms, which Opus encodes best.
pub const PACKET_SAMPLES: usize = 960;
const MAX_AHEAD: usize = RATE as usize / 10;
const BITRATE: i32 = 160_000;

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
        let (packets, heard) = mpsc::channel();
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
    encoder: opus::Encoder,
    packets: mpsc::Sender<Packet>,
    next_at: Option<Duration>,
}

impl Mixer {
    fn heard(&mut self, source: usize, samples: impl Iterator<Item = f32>) {
        if self.next_at.is_none() {
            self.next_at = Some(monotonic());
        }
        self.queues[source].extend(samples);
        let packet = PACKET_SAMPLES * CHANNELS;
        loop {
            let longest = self.queues.iter().map(VecDeque::len).max().unwrap_or(0);
            if longest < packet {
                return;
            }
            if self.queues.iter().any(|queue| queue.len() < packet)
                && longest < MAX_AHEAD * CHANNELS
            {
                return;
            }
            self.mix_one_packet();
        }
    }

    fn finish(&mut self) {
        while self.queues.iter().any(|queue| !queue.is_empty()) {
            self.mix_one_packet();
        }
    }

    fn mix_one_packet(&mut self) {
        let packet = PACKET_SAMPLES * CHANNELS;
        let mut mixed = vec![0.0f32; packet];
        for queue in &mut self.queues {
            let taken = queue.len().min(packet);
            for (sum, sample) in mixed.iter_mut().zip(queue.drain(..taken)) {
                *sum += sample;
            }
        }
        self.encode(&mixed);
    }

    fn encode(&mut self, mixed: &[f32]) {
        let mut data = vec![0u8; 4000];
        match self.encoder.encode_float(mixed, &mut data) {
            Ok(length) => {
                data.truncate(length);
                let at = self.next_at.unwrap_or_else(monotonic);
                self.next_at = Some(at + Duration::from_millis(20));
                let _ = self.packets.send(Packet { at, data });
            }
            Err(error) => tracing::warn!("cannot encode sound: {error}"),
        }
    }
}

fn run(
    output: bool,
    input: bool,
    packets: &mpsc::Sender<Packet>,
    started: &mpsc::Sender<Result<u16, SoundError>>,
    stopping: pipewire::channel::Receiver<()>,
) -> Result<(), SoundError> {
    let failed = |error: pipewire::Error| SoundError::PipeWire(error.to_string());
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(failed)?;
    let context = ContextRc::new(&main_loop, None).map_err(failed)?;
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

fn stream(
    core: &CoreRc,
    main_loop: &MainLoopRc,
    active_streams: &Rc<Cell<usize>>,
    output: bool,
    index: usize,
    mixer: &Rc<RefCell<Mixer>>,
) -> Result<(StreamRc, StreamListener<()>), pipewire::Error> {
    let media_name = if output {
        "Screen recording sound"
    } else {
        "Screen recording microphone"
    };
    let mut properties =
        meridian_pipewire::capture_properties("meridian-recorder", media_name, "960/48000", output);
    properties.insert(*keys::MEDIA_ROLE, "Screen");
    let stream = StreamRc::new(core.clone(), "meridian-recorder", properties)?;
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
mod tests {
    use super::*;

    #[test]
    fn finish_drains_all_queued_tail_packets_without_truncating() {
        let packet_samples = PACKET_SAMPLES * CHANNELS;
        let (tx, rx) = mpsc::channel();
        let encoder = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)
            .expect("opus encoder");
        let mut mixer = Mixer {
            queues: vec![VecDeque::new(); 2],
            encoder,
            packets: tx,
            next_at: Some(Duration::from_secs(1)),
        };

        // 70 ms on source 0 (< MAX_AHEAD = 100 ms) and 10 ms on source 1:
        // heard() holds until both sources have a full packet or MAX_AHEAD is reached.
        let tail_samples = packet_samples * 3 + PACKET_SAMPLES;
        let tone = (0..tail_samples).map(|i| {
            let frame = (i / CHANNELS) as f32;
            (frame * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * 0.4
        });
        mixer.heard(0, tone);
        mixer.heard(1, std::iter::repeat_n(0.1f32, PACKET_SAMPLES));
        assert_eq!(rx.try_iter().count(), 0);

        mixer.finish();
        let packets: Vec<Packet> = rx.try_iter().collect();
        assert_eq!(
            packets.len(),
            4,
            "70 ms of queued audio must drain into 4 x 20 ms packets"
        );
        for (index, packet) in packets.iter().enumerate() {
            assert_eq!(
                packet.at,
                Duration::from_secs(1) + Duration::from_millis(20 * index as u64)
            );
            assert_ne!(packet.data, b"");
        }
        assert!(mixer.queues.iter().all(VecDeque::is_empty));

        let mut decoder = opus::Decoder::new(RATE, opus::Channels::Stereo).expect("opus decoder");
        let mut pcm = vec![0.0f32; packet_samples];
        for (index, packet) in packets.iter().enumerate() {
            let frames = decoder
                .decode_float(&packet.data, &mut pcm, false)
                .expect("decode packet");
            assert_eq!(frames, PACKET_SAMPLES);
            let peak = pcm.iter().map(|sample| sample.abs()).fold(0.0f32, f32::max);
            assert!(
                peak > 0.05,
                "trailing packet {index} must carry audible signal, peak was {peak}"
            );
        }

        mixer.finish();
        assert_eq!(rx.try_iter().count(), 0);
    }

    #[test]
    fn dropping_sound_without_stop_signals_and_joins_thread() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let (_tx, rx) = mpsc::channel();
        let (stop, stopping) = pipewire::channel::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let exited = Arc::new(AtomicBool::new(false));
        let exited_worker = Arc::clone(&exited);

        let thread = thread::spawn(move || {
            pipewire::init();
            let main_loop = MainLoopRc::new(None).expect("main loop");
            let quitting = main_loop.clone();
            let _stopping = stopping.attach(main_loop.loop_(), move |()| quitting.quit());
            ready_tx.send(()).expect("notify sound loop started");
            main_loop.run();
            exited_worker.store(true, Ordering::Release);
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("sound loop started");

        let sound = Sound {
            packets: rx,
            stop,
            thread: Some(thread),
            pre_skip: 0,
        };
        drop(sound);

        assert!(
            exited.load(Ordering::Acquire),
            "dropping Sound must quit the PipeWire loop and join its thread"
        );
    }

    #[test]
    fn stream_error_exhausted_quits_only_when_last_stream_fails() {
        let active = Cell::new(2);
        let mut first = false;
        let mut second = false;

        assert!(!stream_error_exhausted(&mut first, &active));
        assert_eq!(active.get(), 1);
        assert!(!stream_error_exhausted(&mut first, &active));
        assert_eq!(active.get(), 1);
        assert!(stream_error_exhausted(&mut second, &active));
        assert_eq!(active.get(), 0);
    }
}
