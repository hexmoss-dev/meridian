use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
    time::Duration,
};

use pipewire::{
    keys,
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};

use super::{BYTES_PER_SAMPLE, Clip, NODE_NAME, decode::LONGEST_SECONDS};
use crate::mixer::Core;

/// How quickly a sound cut short fades away, in parts of a second: soon
/// enough not to be heard over the one taking its place, slow enough not
/// to click.
pub(super) const CUT_FADE_PER_SECOND: usize = 200;
// Extra grace window beyond clip duration before evicting a stalled PipeWire stream.
const PLAY_TIMEOUT_GRACE: Duration = Duration::from_secs(3);
// Caps polyphonic overlapping key pops mixed on the persistent low-latency stream.
const MAX_KEY_VOICES: usize = 8;
// Low-latency PipeWire quantum (~5.3 ms at 48 kHz) for responsive typing feedback.
const KEY_STREAM_LATENCY: &str = "256/48000";
// Disconnects the persistent key stream after this much silence so audio hardware sleeps.
pub(super) const KEY_STREAM_IDLE_SECS: usize = 5;
// Closes a stalled key stream (no sink streaming / Paused) even when .process never fires.
pub(super) const KEY_STREAM_WATCHDOG: Duration =
    Duration::from_secs(KEY_STREAM_IDLE_SECS as u64 + 1);

pub(super) struct Playing {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) cut: Rc<Cell<bool>>,
    _stream: StreamRc,
    _listener: StreamListener<Place>,
    _timeout: meridian_loop::Source,
}

pub(super) struct Place {
    pub(super) clip: Rc<Clip>,
    pub(super) gain: f32,
    pub(super) at: usize,
    pub(super) end: usize,
    pub(super) cut: Rc<Cell<bool>>,
    pub(super) fading_from: Option<usize>,
    pub(super) draining: bool,
}

fn clamped_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

impl Place {
    pub(super) fn fill(&mut self, bytes: &mut [u8], requested: usize) -> usize {
        let channels = self.clip.channels;
        if self.cut.get() && self.fading_from.is_none() {
            self.fading_from = Some(self.at);
            let fade = self.clip.rate as usize / CUT_FADE_PER_SECOND * channels;
            self.end = self.end.min(self.at + fade);
        }
        let left = &self.clip.samples[self.at..self.end];
        let mut frames = (bytes.len() / (BYTES_PER_SAMPLE * channels)).min(left.len() / channels);
        if requested > 0 {
            frames = frames.min(requested);
        }
        for (index, (to, sample)) in bytes
            .as_chunks_mut::<BYTES_PER_SAMPLE>()
            .0
            .iter_mut()
            .zip(&left[..frames * channels])
            .enumerate()
        {
            let faded = self.fading_from.map_or(1.0, |from| {
                1.0 - (self.at + index - from) as f32 / (self.end - from) as f32
            });
            to.copy_from_slice(&clamped_sample(sample * self.gain * faded).to_le_bytes());
        }
        self.at += frames * channels;
        frames
    }
}

struct Voice {
    clip: Rc<Clip>,
    gain: f32,
    at: usize,
}

pub(super) struct VoiceMixer {
    rate: u32,
    voices: VecDeque<Voice>,
    idle_frames: usize,
    closing: bool,
}

impl VoiceMixer {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            voices: VecDeque::with_capacity(MAX_KEY_VOICES),
            idle_frames: 0,
            closing: false,
        }
    }

    pub(super) fn push(&mut self, clip: Rc<Clip>, gain: f32) {
        if self.voices.len() >= MAX_KEY_VOICES {
            self.voices.pop_front();
        }
        self.voices.push_back(Voice { clip, gain, at: 0 });
        self.idle_frames = 0;
        self.closing = false;
    }

    pub(super) fn fill(&mut self, bytes: &mut [u8], requested: usize) -> (usize, bool) {
        const CHANNELS: usize = 2;
        let max_frames = bytes.len() / (BYTES_PER_SAMPLE * CHANNELS);
        let frames = if requested > 0 {
            max_frames.min(requested)
        } else {
            max_frames
        };
        let chunks = &mut bytes.as_chunks_mut::<BYTES_PER_SAMPLE>().0[..frames * CHANNELS];
        for frame in 0..frames {
            let mut left = 0.0_f32;
            let mut right = 0.0_f32;
            for voice in &mut self.voices {
                if voice.at + 1 < voice.clip.samples.len() {
                    left += voice.clip.samples[voice.at] * voice.gain;
                    right += voice.clip.samples[voice.at + 1] * voice.gain;
                    voice.at += CHANNELS;
                }
            }
            let base = frame * CHANNELS;
            chunks[base].copy_from_slice(&clamped_sample(left).to_le_bytes());
            chunks[base + 1].copy_from_slice(&clamped_sample(right).to_le_bytes());
        }
        self.voices
            .retain(|voice| voice.at + 1 < voice.clip.samples.len());
        if self.voices.is_empty() {
            self.idle_frames = self.idle_frames.saturating_add(frames);
        } else {
            self.idle_frames = 0;
        }
        let idle_limit = (self.rate as usize).saturating_mul(KEY_STREAM_IDLE_SECS);
        let should_close = !self.closing && idle_limit > 0 && self.idle_frames >= idle_limit;
        if should_close {
            self.closing = true;
        }
        (frames, should_close)
    }
}

pub(super) struct KeyStream {
    pub(super) id: u64,
    pub(super) rate: u32,
    pub(super) mixer: Rc<RefCell<VoiceMixer>>,
    pub(super) watchdog: Option<meridian_loop::Source>,
    _stream: StreamRc,
    _listener: StreamListener<Rc<RefCell<VoiceMixer>>>,
}

pub(super) fn stream(
    core: &Core,
    name: &str,
    place: Place,
    position: Option<u32>,
    id: u64,
    playing: Weak<RefCell<Vec<Playing>>>,
) -> Result<Playing, pipewire::Error> {
    let cut = Rc::clone(&place.cut);
    let mut properties = properties! {
        *keys::MEDIA_TYPE => "Audio",
        *keys::MEDIA_CATEGORY => "Playback",
        *keys::MEDIA_ROLE => "Notification",
        *keys::MEDIA_NAME => name,
        *keys::APP_NAME => "Meridian",
        *keys::NODE_NAME => NODE_NAME,
    };
    if position.is_some() {
        // Or a front speaker's sound is spread to the center and the back.
        properties.insert("channelmix.upmix", "false");
    }
    let stream = core.stream(NODE_NAME, properties)?;
    let finish = {
        let playing = playing.clone();
        move || {
            let playing = playing.clone();
            // Not from within the stream's own callbacks, which dropping it
            // would pull out from under.
            meridian_loop::idle(move || {
                if let Some(playing) = playing.upgrade() {
                    playing.borrow_mut().retain(|playing| playing.id != id);
                }
            });
        }
    };
    let clip_secs = (place.clip.samples.len() / place.clip.channels.max(1)) as f64
        / f64::from(place.clip.rate.max(1));
    let timeout_after = Duration::try_from_secs_f64(clip_secs)
        .unwrap_or(Duration::from_secs(LONGEST_SECONDS as u64))
        .min(Duration::from_secs(LONGEST_SECONDS as u64))
        + PLAY_TIMEOUT_GRACE;
    let timeout_playing = playing;
    let timeout = meridian_loop::after(timeout_after, move || {
        if let Some(playing) = timeout_playing.upgrade() {
            playing.borrow_mut().retain(|playing| playing.id != id);
        }
    });
    let drained = finish.clone();
    let format = format(&place.clip, position);
    let listener = stream
        .add_local_listener_with_user_data(place)
        .process(|stream, place| {
            if let Some(mut buffer) = stream.dequeue_buffer() {
                let requested = usize::try_from(buffer.requested()).unwrap_or_default();
                let stride = BYTES_PER_SAMPLE * place.clip.channels;
                if let Some(data) = buffer.datas_mut().first_mut() {
                    let frames = data.data().map_or(0, |bytes| place.fill(bytes, requested));
                    let chunk = data.chunk_mut();
                    *chunk.offset_mut() = 0;
                    *chunk.stride_mut() = i32::try_from(stride).unwrap_or_default();
                    *chunk.size_mut() = (frames * stride) as u32;
                }
            }
            if place.at >= place.end && !place.draining {
                place.draining = true;
                if let Err(error) = stream.flush(true) {
                    tracing::warn!("a sound did not end: {error}");
                }
            }
        })
        .drained(move |_, _| drained())
        .state_changed(move |_, _, _, state| {
            if matches!(state, StreamState::Error(_) | StreamState::Unconnected) {
                finish();
            }
        })
        .register()?;
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [format],
    )?;
    Ok(Playing {
        id,
        name: name.to_owned(),
        cut,
        _stream: stream,
        _listener: listener,
        _timeout: timeout,
    })
}

pub(super) fn arm_watchdog<T: 'static>(
    slot: Weak<RefCell<Option<T>>>,
    delay: Duration,
    should_drop: impl Fn(&T) -> bool + 'static,
) -> meridian_loop::Source {
    meridian_loop::after(delay, move || {
        let Some(slot) = slot.upgrade() else {
            return;
        };
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(&should_drop) {
            *guard = None;
        }
    })
}

fn close_key_stream_later(slot: &Weak<RefCell<Option<KeyStream>>>, id: u64, only_if_empty: bool) {
    let slot = slot.clone();
    meridian_loop::idle(move || {
        let Some(slot) = slot.upgrade() else {
            return;
        };
        let mut guard = slot.borrow_mut();
        let drop_it = guard.as_ref().is_some_and(|stream| {
            stream.id == id && (!only_if_empty || stream.mixer.borrow().voices.is_empty())
        });
        if drop_it {
            *guard = None;
        }
    });
}

fn fill_key_buffer(stream: &pipewire::stream::Stream, mixer: &RefCell<VoiceMixer>) -> bool {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return false;
    };
    let requested = usize::try_from(buffer.requested()).unwrap_or_default();
    let stride = BYTES_PER_SAMPLE * 2;
    let Some(data) = buffer.datas_mut().first_mut() else {
        return false;
    };
    let (frames, should_close) = data.data().map_or((0, false), |bytes| {
        mixer.borrow_mut().fill(bytes, requested)
    });
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = i32::try_from(stride).unwrap_or_default();
    *chunk.size_mut() = (frames * stride) as u32;
    should_close
}

pub(super) fn open_key_stream(
    core: &Core,
    rate: u32,
    id: u64,
    slot: Weak<RefCell<Option<KeyStream>>>,
) -> Result<KeyStream, pipewire::Error> {
    let properties = properties! {
        *keys::MEDIA_TYPE => "Audio",
        *keys::MEDIA_CATEGORY => "Playback",
        *keys::MEDIA_ROLE => "Notification",
        *keys::MEDIA_NAME => "keyboard-key-press",
        *keys::APP_NAME => "Meridian",
        *keys::NODE_NAME => NODE_NAME,
        *keys::NODE_LATENCY => KEY_STREAM_LATENCY,
    };
    let stream = core.stream(NODE_NAME, properties)?;
    let mixer = Rc::new(RefCell::new(VoiceMixer::new(rate)));
    let idle_slot = slot.clone();
    let watchdog_slot = slot.clone();
    let format = meridian_pipewire::f32_format(
        rate,
        &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR],
    );
    let listener = stream
        .add_local_listener_with_user_data(Rc::clone(&mixer))
        .process(move |stream, mixer| {
            if fill_key_buffer(stream, mixer) {
                close_key_stream_later(&idle_slot, id, true);
            }
        })
        .state_changed(move |_, _, _, state| {
            if matches!(state, StreamState::Error(_) | StreamState::Unconnected) {
                close_key_stream_later(&slot, id, false);
            }
        })
        .register()?;
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [format],
    )?;
    let watchdog = Some(arm_watchdog(
        watchdog_slot,
        KEY_STREAM_WATCHDOG,
        move |current| current.id == id,
    ));
    Ok(KeyStream {
        id,
        rate,
        mixer,
        watchdog,
        _stream: stream,
        _listener: listener,
    })
}

fn format(clip: &Clip, speaker: Option<u32>) -> Vec<u8> {
    if clip.channels == 1 {
        meridian_pipewire::f32_format(
            clip.rate,
            &[speaker.unwrap_or(spa_sys::SPA_AUDIO_CHANNEL_MONO)],
        )
    } else {
        meridian_pipewire::f32_format(
            clip.rate,
            &[spa_sys::SPA_AUDIO_CHANNEL_FL, spa_sys::SPA_AUDIO_CHANNEL_FR],
        )
    }
}
