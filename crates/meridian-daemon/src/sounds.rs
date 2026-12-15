//! The desktop's sounds, named as the freedesktop sound naming
//! specification names them: found in the sound theme the sound settings
//! pick, the themes it inherits and the freedesktop one last, decoded once and played on PipeWire streams of
//! their own, in the notification role, as loud as the sound settings'
//! alert volume says. Event sounds turned off silence them all.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    fs::{File, OpenOptions},
    io::{Cursor, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::{Duration, SystemTime},
};

use meridian_config::{Group, Store, groups};
use pipewire::{
    keys,
    properties::properties,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};

use crate::mixer::Core;

const FALLBACK_THEME: &str = "freedesktop";
const INDEX: &str = "index.theme";
const EXTENSIONS: [&str; 3] = ["oga", "ogg", "wav"];
/// The name the streams' nodes go by, which the mixer does not count as
/// something playing.
pub const NODE_NAME: &str = "meridian-sound";
/// How much of a file is played at most: a notification may name any
/// file, and decoding it holds the daemon up.
const LONGEST_SECONDS: usize = 10;
/// The most samples kept of a file, as many as ten seconds of 192 kHz
/// stereo: its rate and channels are the header's own words, which may
/// say anything.
const MAX_SAMPLES: usize = 192_000 * 2 * LONGEST_SECONDS;
const BYTES_PER_SAMPLE: usize = size_of::<f32>();
/// How quickly a sound cut short fades away, in parts of a second: soon
/// enough not to be heard over the one taking its place, slow enough not
/// to click.
const CUT_FADE_PER_SECOND: usize = 200;
// Matches POSIX NAME_MAX so theme and sound names stay single path entries.
const MAX_NAME_BYTES: usize = 255;
// Bounds theme inheritance chains against loops or wide fan-out.
const MAX_THEMES: usize = 64;
// Bounds index.theme reads so an oversized file cannot exhaust memory.
const MAX_INDEX_BYTES: usize = 64 * 1024;
// Caps sound files read into memory for decoding (covers 10s of uncompressed 192 kHz stereo).
const MAX_DECODE_FILE_BYTES: u64 = 16 * 1024 * 1024;
// Extra grace window beyond clip duration before evicting a stalled PipeWire stream.
const PLAY_TIMEOUT_GRACE: Duration = Duration::from_secs(3);
// Caps cached clips so distinct theme sounds cannot grow daemon memory without bound.
const MAX_CACHED_CLIPS: usize = 32;
// Caps cached PCM at about two full-length 192 kHz stereo clips.
const MAX_CACHED_BYTES: usize = 32 * 1024 * 1024;
// Caps simultaneous PipeWire streams to prevent node and fd exhaustion.
const MAX_PLAYING: usize = 8;
// Caps concurrent off-thread decodes so burst calls cannot exhaust memory.
const MAX_PENDING_DECODES: usize = 8;
// Caps polyphonic overlapping key pops mixed on the persistent low-latency stream.
const MAX_KEY_VOICES: usize = 8;
// Caps cached key-press clips by (theme, name) to bound resident daemon memory.
const MAX_KEY_CLIPS: usize = 8;
// Low-latency PipeWire quantum (~5.3 ms at 48 kHz) for responsive typing feedback.
const KEY_STREAM_LATENCY: &str = "256/48000";
// Disconnects the persistent key stream after this much silence so audio hardware sleeps.
const KEY_STREAM_IDLE_SECS: usize = 5;
// Closes a stalled key stream (no sink streaming / Paused) even when .process never fires.
const KEY_STREAM_WATCHDOG: Duration = Duration::from_secs(KEY_STREAM_IDLE_SECS as u64 + 1);

/// A sound decoded: interleaved samples, one or two channels.
#[derive(Debug, PartialEq)]
pub struct Clip {
    rate: u32,
    channels: usize,
    samples: Vec<f32>,
}

impl Clip {
    fn mono(&self) -> Self {
        Self {
            rate: self.rate,
            channels: 1,
            samples: self
                .samples
                .chunks_exact(self.channels)
                .map(|frame| frame.iter().sum::<f32>() / self.channels as f32)
                .collect(),
        }
    }

    fn stereo(&self) -> Self {
        if self.channels == 2 {
            return Self {
                rate: self.rate,
                channels: 2,
                samples: self.samples.clone(),
            };
        }
        Self {
            rate: self.rate,
            channels: 2,
            samples: self
                .samples
                .iter()
                .flat_map(|&sample| [sample, sample])
                .collect(),
        }
    }
}

const CHANNEL_SOUNDS: [(u32, &[&str]); 9] = [
    (spa_sys::SPA_AUDIO_CHANNEL_FL, &["audio-channel-front-left"]),
    (
        spa_sys::SPA_AUDIO_CHANNEL_FR,
        &["audio-channel-front-right"],
    ),
    (
        spa_sys::SPA_AUDIO_CHANNEL_FC,
        &["audio-channel-front-center"],
    ),
    (
        spa_sys::SPA_AUDIO_CHANNEL_LFE,
        &["audio-channel-lfe", "audio-channel-front-center"],
    ),
    (spa_sys::SPA_AUDIO_CHANNEL_RL, &["audio-channel-rear-left"]),
    (spa_sys::SPA_AUDIO_CHANNEL_RR, &["audio-channel-rear-right"]),
    (
        spa_sys::SPA_AUDIO_CHANNEL_RC,
        &["audio-channel-rear-center"],
    ),
    (spa_sys::SPA_AUDIO_CHANNEL_SL, &["audio-channel-side-left"]),
    (spa_sys::SPA_AUDIO_CHANNEL_SR, &["audio-channel-side-right"]),
];

struct Decoded {
    changed: Option<SystemTime>,
    bytes: usize,
    last_used: u64,
    clip: Rc<Clip>,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Decoded>,
    bytes: usize,
    tick: u64,
}

impl Cache {
    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn get(&mut self, file: &Path, changed: Option<SystemTime>) -> Option<Rc<Clip>> {
        let tick = self.next_tick();
        let entry = self.entries.get_mut(file)?;
        if entry.changed != changed {
            return None;
        }
        entry.last_used = tick;
        Some(Rc::clone(&entry.clip))
    }

    fn insert(&mut self, file: PathBuf, changed: Option<SystemTime>, clip: Rc<Clip>) {
        let clip_bytes = clip.samples.len().saturating_mul(BYTES_PER_SAMPLE);
        if clip_bytes > MAX_CACHED_BYTES {
            return;
        }
        if let Some(previous) = self.entries.remove(&file) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        while self.entries.len() >= MAX_CACHED_CLIPS
            || self.bytes.saturating_add(clip_bytes) > MAX_CACHED_BYTES
        {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(path, _)| path.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.bytes);
            }
        }
        let last_used = self.next_tick();
        self.bytes = self.bytes.saturating_add(clip_bytes);
        self.entries.insert(
            file,
            Decoded {
                changed,
                bytes: clip_bytes,
                last_used,
                clip,
            },
        );
    }

    fn snapshot(&self) -> HashMap<PathBuf, Option<SystemTime>> {
        self.entries
            .iter()
            .map(|(path, entry)| (path.clone(), entry.changed))
            .collect()
    }
}

pub enum Resolved {
    Cached(PathBuf, Option<SystemTime>),
    Decoded(PathBuf, Option<SystemTime>, Clip),
}

pub struct DecodeSlot(Rc<Cell<usize>>);

impl Drop for DecodeSlot {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

pub struct KeyDecodeGuard {
    pending: Rc<RefCell<HashSet<(String, String)>>>,
    key: (String, String),
}

impl Drop for KeyDecodeGuard {
    fn drop(&mut self) {
        self.pending.borrow_mut().remove(&self.key);
    }
}

struct SoundSettings {
    store: Store,
    cached: Rc<RefCell<Option<groups::Sound>>>,
    watch: Option<meridian_loop::Source>,
}

impl SoundSettings {
    fn new(store: Store, watch: bool) -> Self {
        let cached: Rc<RefCell<Option<groups::Sound>>> = Rc::default();
        let watch = watch.then(|| {
            let invalid = Rc::clone(&cached);
            meridian_loop::follow(&store, &[groups::Sound::NAME], move |_| {
                invalid.replace(None);
            })
        });
        Self {
            store,
            cached,
            watch: watch.flatten(),
        }
    }

    fn get(&self) -> groups::Sound {
        if self.watch.is_none() {
            return self.store.get();
        }
        self.cached
            .borrow_mut()
            .get_or_insert_with(|| self.store.get())
            .clone()
    }
}

struct Playing {
    id: u64,
    name: String,
    cut: Rc<Cell<bool>>,
    _stream: StreamRc,
    _listener: StreamListener<Place>,
    _timeout: meridian_loop::Source,
}

struct Place {
    clip: Rc<Clip>,
    gain: f32,
    at: usize,
    end: usize,
    cut: Rc<Cell<bool>>,
    fading_from: Option<usize>,
    draining: bool,
}

struct Voice {
    clip: Rc<Clip>,
    gain: f32,
    at: usize,
}

struct VoiceMixer {
    rate: u32,
    voices: VecDeque<Voice>,
    idle_frames: usize,
    closing: bool,
}

impl VoiceMixer {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            voices: VecDeque::with_capacity(MAX_KEY_VOICES),
            idle_frames: 0,
            closing: false,
        }
    }

    fn push(&mut self, clip: Rc<Clip>, gain: f32) {
        if self.voices.len() >= MAX_KEY_VOICES {
            self.voices.pop_front();
        }
        self.voices.push_back(Voice { clip, gain, at: 0 });
        self.idle_frames = 0;
        self.closing = false;
    }

    fn fill(&mut self, bytes: &mut [u8], requested: usize) -> (usize, bool) {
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
            chunks[base].copy_from_slice(&left.clamp(-1.0, 1.0).to_le_bytes());
            chunks[base + 1].copy_from_slice(&right.clamp(-1.0, 1.0).to_le_bytes());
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

struct KeyStream {
    id: u64,
    rate: u32,
    mixer: Rc<RefCell<VoiceMixer>>,
    watchdog: Option<meridian_loop::Source>,
    _stream: StreamRc,
    _listener: StreamListener<Rc<RefCell<VoiceMixer>>>,
}

pub fn key_gain(volume: f64) -> f32 {
    let level = volume.clamp(0.0, 1.0);
    (level * level) as f32
}

pub struct Sounds {
    settings: SoundSettings,
    decoded: RefCell<Cache>,
    playing: Rc<RefCell<Vec<Playing>>>,
    key_clips: RefCell<HashMap<(String, String), Rc<Clip>>>,
    decoding_keys: Rc<RefCell<HashSet<(String, String)>>>,
    key_stream: Rc<RefCell<Option<KeyStream>>>,
    pending_decodes: Rc<Cell<usize>>,
    next_id: Cell<u64>,
}

impl Sounds {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_store(Store::desktop(), false)
    }

    pub fn watching() -> Self {
        Self::with_store(Store::desktop(), true)
    }

    fn with_store(store: Store, watch: bool) -> Self {
        Self {
            settings: SoundSettings::new(store, watch),
            decoded: RefCell::default(),
            playing: Rc::default(),
            key_clips: RefCell::default(),
            decoding_keys: Rc::default(),
            key_stream: Rc::default(),
            pending_decodes: Rc::default(),
            next_id: Cell::new(0),
        }
    }

    pub fn begin_key_decode(&self, theme: &str, name: &str) -> Option<KeyDecodeGuard> {
        let key = (theme.to_owned(), name.to_owned());
        if !self.decoding_keys.borrow_mut().insert(key.clone()) {
            return None;
        }
        Some(KeyDecodeGuard {
            pending: Rc::clone(&self.decoding_keys),
            key,
        })
    }

    pub fn cached_key_clip(&self, theme: &str, name: &str) -> Option<Rc<Clip>> {
        self.key_clips
            .borrow()
            .get(&(theme.to_owned(), name.to_owned()))
            .cloned()
    }

    pub fn cache_key_clip(&self, theme: String, name: String, clip: &Clip) -> Rc<Clip> {
        let stereo = Rc::new(clip.stereo());
        let mut clips = self.key_clips.borrow_mut();
        if clips.len() >= MAX_KEY_CLIPS {
            clips.clear();
        }
        clips.insert((theme, name), Rc::clone(&stereo));
        stereo
    }

    pub fn play_key_clip(&self, core: &Core, clip: Rc<Clip>, volume: f64) {
        let gain = key_gain(volume);
        if gain <= 0.0 || clip.samples.is_empty() {
            return;
        }
        let needs_open = self
            .key_stream
            .borrow()
            .as_ref()
            .is_none_or(|stream| stream.rate != clip.rate);
        if needs_open {
            let id = self.next_id.get();
            self.next_id.set(id + 1);
            match open_key_stream(core, clip.rate, id, Rc::downgrade(&self.key_stream)) {
                Ok(stream) => {
                    self.key_stream.replace(Some(stream));
                }
                Err(error) => {
                    tracing::warn!("could not open key sound stream: {error}");
                    return;
                }
            }
        }
        if let Some(stream) = self.key_stream.borrow_mut().as_mut() {
            stream.mixer.borrow_mut().push(clip, gain);
            let id = stream.id;
            stream.watchdog = Some(arm_watchdog(
                Rc::downgrade(&self.key_stream),
                KEY_STREAM_WATCHDOG,
                move |current| current.id == id,
            ));
        }
    }

    pub fn stop_key_stream(&self) {
        self.key_stream.borrow_mut().take();
    }

    /// Whether a sound of its own other than `name` is still playing.
    pub fn busy_but(&self, name: &str) -> bool {
        self.playing
            .borrow()
            .iter()
            .any(|playing| playing.name != name)
    }

    pub fn cut(&self, name: &str) {
        for playing in self.playing.borrow().iter() {
            if playing.name == name {
                playing.cut.set(true);
            }
        }
    }

    pub fn clear_playing(&self) {
        self.playing.borrow_mut().clear();
    }

    pub fn begin_decode(&self) -> Option<DecodeSlot> {
        let pending = self.pending_decodes.get();
        if pending >= MAX_PENDING_DECODES {
            return None;
        }
        self.pending_decodes.set(pending + 1);
        Some(DecodeSlot(Rc::clone(&self.pending_decodes)))
    }

    pub fn cached_mtimes(&self) -> HashMap<PathBuf, Option<SystemTime>> {
        self.decoded.borrow().snapshot()
    }

    pub fn take_resolved(&self, resolved: Resolved) -> Option<Rc<Clip>> {
        match resolved {
            Resolved::Cached(file, changed) => self.decoded.borrow_mut().get(&file, changed),
            Resolved::Decoded(file, changed, clip) => {
                let clip = Rc::new(clip);
                self.decoded
                    .borrow_mut()
                    .insert(file, changed, Rc::clone(&clip));
                Some(clip)
            }
        }
    }

    pub fn play_clip(&self, core: &Core, name: &str, clip: Rc<Clip>) {
        self.start(core, name, clip);
    }

    pub fn play_channel_clip(&self, core: &Core, name: &str, clip: &Clip, position: u32) {
        self.start_with(core, name, Rc::new(clip.mono()), 1.0, Some(position));
    }

    pub fn theme(&self) -> String {
        self.settings.get().theme
    }

    /// Plays `clip`, decoded from `file`, as a notification may ask.
    pub fn play_file(&self, core: &Core, file: &Path, clip: Clip) {
        if !self.enabled() {
            return;
        }
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        self.start(core, &name, Rc::new(clip));
    }

    pub fn enabled(&self) -> bool {
        self.settings.get().event_sounds
    }

    fn gain(&self) -> f32 {
        let level = self.settings.get().alert_volume;
        level.powi(3) as f32
    }

    fn start(&self, core: &Core, name: &str, clip: Rc<Clip>) {
        self.start_with(core, name, clip, self.gain(), None);
    }

    fn start_with(
        &self,
        core: &Core,
        name: &str,
        clip: Rc<Clip>,
        gain: f32,
        position: Option<u32>,
    ) {
        if self.playing.borrow().len() >= MAX_PLAYING {
            tracing::debug!("sound playback limit reached; dropping {name}");
            return;
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let cut = Rc::new(Cell::new(false));
        let place = Place {
            end: clip.samples.len(),
            clip,
            gain,
            at: 0,
            cut,
            fading_from: None,
            draining: false,
        };
        match stream(
            core,
            name,
            place,
            position,
            id,
            Rc::downgrade(&self.playing),
        ) {
            Ok(playing) => self.playing.borrow_mut().push(playing),
            Err(error) => tracing::warn!("could not play {name}: {error}"),
        }
    }
}

impl Place {
    fn fill(&mut self, bytes: &mut [u8], requested: usize) -> usize {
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
            to.copy_from_slice(&(sample * self.gain * faded).to_le_bytes());
        }
        self.at += frames * channels;
        frames
    }
}

fn stream(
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

fn arm_watchdog<T: 'static>(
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

fn open_key_stream(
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

pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
}

pub fn channel_names(position: u32) -> Option<&'static [&'static str]> {
    CHANNEL_SOUNDS
        .iter()
        .find(|(known, _)| *known == position)
        .map(|&(_, names)| names)
}

pub fn bases() -> Vec<PathBuf> {
    meridian_dirs::data_folders()
        .into_iter()
        .map(|folder| folder.join("sounds"))
        .collect()
}

pub fn resolve(
    bases: &[PathBuf],
    theme: &str,
    names: &[String],
    cached: &HashMap<PathBuf, Option<SystemTime>>,
) -> Option<Resolved> {
    let file = names.iter().find_map(|name| find(bases, theme, name));
    let Some(file) = file else {
        tracing::debug!("no sound {names:?} in the theme {theme}");
        return None;
    };
    let changed = std::fs::metadata(&file)
        .and_then(|metadata| metadata.modified())
        .ok();
    if cached.get(&file) == Some(&changed) {
        return Some(Resolved::Cached(file, changed));
    }
    let clip = decode(&file)?;
    Some(Resolved::Decoded(file, changed, clip))
}

fn read_index(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let limit = MAX_INDEX_BYTES as u64;
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() <= MAX_INDEX_BYTES).then_some(text)
}

fn inherits(index: &str) -> Vec<String> {
    let mut in_theme = false;
    for line in index.lines().map(str::trim) {
        if line.starts_with('[') {
            in_theme = line == "[Sound Theme]";
        } else if in_theme
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "Inherits"
        {
            return value
                .split(',')
                .map(|parent| parent.trim().to_owned())
                .collect();
        }
    }
    Vec::new()
}

fn themes(bases: &[PathBuf], theme: &str) -> Vec<String> {
    let mut themes = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = vec![theme.to_owned()];
    while let Some(theme) = waiting.pop() {
        if !is_valid_name(&theme) || !seen.insert(theme.clone()) {
            continue;
        }
        if themes.len() >= MAX_THEMES {
            break;
        }
        let index = bases
            .iter()
            .map(|base| base.join(&theme).join(INDEX))
            .find(|index| index.is_file());
        if let Some(index) = index.and_then(|index| read_index(&index)) {
            // Looked in in the order listed.
            waiting.extend(inherits(&index).into_iter().rev());
        }
        themes.push(theme);
    }
    if !themes.iter().any(|theme| theme == FALLBACK_THEME) {
        themes.push(FALLBACK_THEME.to_owned());
    }
    themes
}

fn find(bases: &[PathBuf], theme: &str, name: &str) -> Option<PathBuf> {
    if !is_valid_name(name) {
        return None;
    }
    let themes = themes(bases, theme);
    let mut name = name;
    loop {
        if !is_valid_name(name) {
            return None;
        }
        let found = themes.iter().find_map(|theme| {
            bases.iter().find_map(|base| {
                EXTENSIONS
                    .iter()
                    .map(|extension| {
                        base.join(theme)
                            .join("stereo")
                            .join(format!("{name}.{extension}"))
                    })
                    .find(|file| file.is_file())
            })
        });
        if found.is_some() {
            return found;
        }
        name = &name[..name.rfind('-')?];
    }
}

/// The sound in `file`, Ogg Vorbis or WAV, its first two channels at most.
/// Anything but a file is refused, a pipe or a device never ending.
pub fn decode(file: &Path) -> Option<Clip> {
    let opened = match OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
        .open(file)
    {
        Ok(opened) => opened,
        Err(error) => {
            tracing::warn!("cannot play {}: {error}", file.display());
            return None;
        }
    };
    let metadata = match opened.metadata() {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            tracing::warn!("cannot play {}: not a file", file.display());
            return None;
        }
    };
    if metadata.len() > MAX_DECODE_FILE_BYTES {
        tracing::warn!(
            "cannot play {}: exceeds {} byte limit",
            file.display(),
            MAX_DECODE_FILE_BYTES
        );
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    if let Err(error) = opened
        .take(MAX_DECODE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
    {
        tracing::warn!("cannot play {}: {error}", file.display());
        return None;
    }
    if bytes.len() as u64 > MAX_DECODE_FILE_BYTES {
        tracing::warn!(
            "cannot play {}: exceeds {} byte limit",
            file.display(),
            MAX_DECODE_FILE_BYTES
        );
        return None;
    }
    let decoded = if file.extension().is_some_and(|extension| extension == "wav") {
        decode_wav(bytes)
    } else {
        decode_vorbis(bytes)
    };
    match decoded {
        Ok(clip) if clip.rate > 0 && clip.channels > 0 => Some(clip),
        Ok(_) => {
            tracing::warn!("{} holds no sound", file.display());
            None
        }
        Err(error) => {
            tracing::warn!("cannot play {}: {error}", file.display());
            None
        }
    }
}

fn decode_vorbis(bytes: Vec<u8>) -> Result<Clip, Box<dyn std::error::Error>> {
    let mut reader = lewton::inside_ogg::OggStreamReader::new(Cursor::new(bytes))?;
    let rate = reader.ident_hdr.audio_sample_rate;
    let channels = usize::from(reader.ident_hdr.audio_channels);
    let most = most_samples(rate, channels);
    let mut samples = Vec::new();
    while samples.len() < most
        && let Some(packet) =
            reader.read_dec_packet_generic::<lewton::samples::InterleavedSamples<f32>>()?
    {
        samples.extend(packet.samples);
    }
    samples.truncate(most);
    Ok(two_channels(rate, channels, samples))
}

fn decode_wav(bytes: Vec<u8>) -> Result<Clip, Box<dyn std::error::Error>> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    let most = most_samples(spec.sample_rate, channels);
    let samples = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .take(most)
            .collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            // The header's own word, which may say anything.
            let bits = spec.bits_per_sample;
            if !(1..=32).contains(&bits) {
                return Err(format!("{bits} bits a sample").into());
            }
            let full = (1_i64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .take(most)
                .map(|sample| sample.map(|sample| sample as f32 / full))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    Ok(two_channels(spec.sample_rate, channels, samples))
}

fn most_samples(rate: u32, channels: usize) -> usize {
    (rate as usize)
        .saturating_mul(channels)
        .saturating_mul(LONGEST_SECONDS)
        .min(MAX_SAMPLES)
}

fn two_channels(rate: u32, channels: usize, mut samples: Vec<f32>) -> Clip {
    if channels <= 2 {
        samples.truncate(samples.len() / channels.max(1) * channels);
        return Clip {
            rate,
            channels,
            samples,
        };
    }
    Clip {
        rate,
        channels: 2,
        samples: samples
            .chunks_exact(channels)
            .flat_map(|frame| [frame[0], frame[1]])
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folders(tempfile::TempDir);

    impl Folders {
        fn new() -> Self {
            Self(tempfile::tempdir().expect("a folder"))
        }

        fn base(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn sound(&self, base: &str, theme: &str, file: &str) -> PathBuf {
            let folder = self.base(base).join(theme).join("stereo");
            std::fs::create_dir_all(&folder).expect("a theme");
            let file = folder.join(file);
            std::fs::write(&file, "").expect("a sound");
            file
        }

        fn index(&self, base: &str, theme: &str, inherits: &str) {
            let folder = self.base(base).join(theme);
            std::fs::create_dir_all(&folder).expect("a theme");
            std::fs::write(
                folder.join(INDEX),
                format!("[Sound Theme]\nName={theme}\nInherits={inherits}\n"),
            )
            .expect("an index");
        }
    }

    #[test]
    fn a_sound_cut_short_fades_away_within_a_moment_and_asks_go_no_further() {
        let mut place = Place {
            clip: Rc::new(Clip {
                rate: 48000,
                channels: 1,
                samples: vec![1.0; 48000],
            }),
            gain: 1.0,
            at: 0,
            end: 48000,
            cut: Rc::default(),
            fading_from: None,
            draining: false,
        };
        let mut bytes = vec![0; 4096 * BYTES_PER_SAMPLE];
        assert_eq!(place.fill(&mut bytes, 100), 100);
        assert_eq!(
            place.fill(&mut bytes, 0),
            4096,
            "the whole buffer when not told"
        );
        place.cut.set(true);
        let frames = place.fill(&mut bytes, 1024);
        assert_eq!(frames, 48000 / CUT_FADE_PER_SECOND);
        let written: Vec<f32> = bytes[..frames * BYTES_PER_SAMPLE]
            .as_chunks::<BYTES_PER_SAMPLE>()
            .0
            .iter()
            .map(|&sample| f32::from_le_bytes(sample))
            .collect();
        assert!((written[0] - 1.0).abs() < 1e-6);
        assert!(written.windows(2).all(|pair| pair[1] < pair[0]));
        assert!(written[frames - 1] < 0.01);
        assert_eq!(place.at, place.end);
    }

    #[test]
    fn a_sound_is_found_in_the_theme_then_what_it_inherits_then_freedesktop() {
        let folders = Folders::new();
        let bases = [folders.base("user"), folders.base("system")];
        folders.index("system", "Warm", "Base");
        let own = folders.sound("system", "Warm", "bell.oga");
        let inherited = folders.sound("user", "Base", "complete.wav");
        let fallback = folders.sound("system", FALLBACK_THEME, "dialog-error.oga");
        folders.sound("system", "Other", "dialog-error.oga");
        assert_eq!(find(&bases, "Warm", "bell"), Some(own));
        assert_eq!(find(&bases, "Warm", "complete"), Some(inherited));
        assert_eq!(find(&bases, "Warm", "dialog-error"), Some(fallback));
        assert_eq!(find(&bases, "Warm", "phone-incoming-call"), None);
    }

    #[test]
    fn the_user_s_own_copy_of_a_theme_comes_first() {
        let folders = Folders::new();
        let bases = [folders.base("user"), folders.base("system")];
        let mine = folders.sound("user", "Warm", "bell.oga");
        folders.sound("system", "Warm", "bell.oga");
        assert_eq!(find(&bases, "Warm", "bell"), Some(mine));
    }

    #[test]
    fn a_name_not_found_falls_back_on_its_shorter_names_in_every_theme_first() {
        let folders = Folders::new();
        let bases = [folders.base("system")];
        let bell = folders.sound("system", "Warm", "bell.oga");
        let window = folders.sound("system", FALLBACK_THEME, "bell-window.oga");
        assert_eq!(find(&bases, "Warm", "bell-window-system"), Some(window));
        assert_eq!(find(&bases, "Warm", "bell-terminal"), Some(bell));
    }

    #[test]
    fn themes_inheriting_each_other_are_looked_in_once() {
        let folders = Folders::new();
        let bases = [folders.base("system")];
        folders.index("system", "A", "B, C");
        folders.index("system", "B", "A");
        assert_eq!(themes(&bases, "A"), ["A", "B", "C", FALLBACK_THEME]);
    }

    #[test]
    fn a_frame_cut_short_is_left_out() {
        assert_eq!(
            two_channels(8000, 2, vec![0.5, 0.5, 0.25]).samples,
            [0.5, 0.5]
        );
    }

    #[test]
    fn a_wav_of_more_channels_keeps_the_first_two_as_floats() {
        let folders = Folders::new();
        let file = folders.base("four.wav");
        let spec = hound::WavSpec {
            channels: 4,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&file, spec).expect("a writer");
        for sample in [16384_i16, -16384, 0, 0, 8192, 0, 0, 0] {
            writer.write_sample(sample).expect("a sample");
        }
        writer.finalize().expect("a file");
        assert_eq!(
            decode(&file),
            Some(Clip {
                rate: 8000,
                channels: 2,
                samples: vec![0.5, -0.5, 0.25, 0.0],
            })
        );
    }

    #[test]
    fn a_wav_claiming_more_bits_than_its_samples_hold_is_refused() {
        let folders = Folders::new();
        let file = folders.base("wide.wav");
        // An extensible fmt chunk: one channel, 8000 Hz, 32 bits in the
        // container, 4096 of them said to be valid, integer samples.
        let mut fmt = Vec::new();
        fmt.extend(0xFFFE_u16.to_le_bytes());
        fmt.extend(1_u16.to_le_bytes());
        fmt.extend(8000_u32.to_le_bytes());
        fmt.extend(32_000_u32.to_le_bytes());
        fmt.extend(4_u16.to_le_bytes());
        fmt.extend(32_u16.to_le_bytes());
        fmt.extend(22_u16.to_le_bytes());
        fmt.extend(4096_u16.to_le_bytes());
        fmt.extend(4_u32.to_le_bytes());
        fmt.extend([
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ]);
        let data = [0_u8; 8];
        let mut wav = b"RIFF".to_vec();
        wav.extend(
            u32::try_from(4 + 8 + fmt.len() + 8 + data.len())
                .unwrap()
                .to_le_bytes(),
        );
        wav.extend(b"WAVEfmt ");
        wav.extend(u32::try_from(fmt.len()).unwrap().to_le_bytes());
        wav.extend(&fmt);
        wav.extend(b"data");
        wav.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        wav.extend(data);
        std::fs::write(&file, wav).expect("a file");
        assert_eq!(decode(&file), None);
    }

    #[test]
    fn no_more_samples_are_kept_than_ten_seconds_of_the_finest_stereo() {
        assert_eq!(most_samples(48_000, 2), 960_000);
        assert_eq!(most_samples(u32::MAX, 65_535), 3_840_000);
    }

    #[test]
    fn a_wav_claiming_a_rate_beyond_its_length_is_decoded_no_further_than_the_most_kept() {
        let folders = Folders::new();
        let file = folders.base("fast.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 1_000_000_000,
            bits_per_sample: 8,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&file, spec).expect("a writer");
        for _ in 0..4_000_000 {
            writer.write_sample(0_i8).expect("a sample");
        }
        writer.finalize().expect("a file");
        let clip = decode(&file).expect("a clip");
        assert_eq!(clip.samples.len(), MAX_SAMPLES);
    }

    #[test]
    fn what_is_not_a_file_is_not_played() {
        let folders = Folders::new();
        assert_eq!(decode(folders.0.path()), None);
    }

    #[test]
    fn sound_and_theme_names_cannot_escape_the_theme_folder() {
        let folders = Folders::new();
        let bases = [folders.base("system")];
        let outside = folders.base("outside.wav");
        std::fs::write(&outside, "").expect("outside sound");
        let theme_root = folders.base("system").join("Warm");
        std::fs::create_dir_all(theme_root.join("stereo")).expect("theme");
        std::fs::write(theme_root.join("escape.wav"), "").expect("escape sound");
        std::fs::write(folders.base("system").join("escape.wav"), "").expect("system escape");
        folders.index("system", "Warm", "../Evil, /tmp/abs, Base");
        folders.sound("system", "Base", "bell.oga");
        folders.sound("system", "../Evil", "evil.oga");

        let absolute = outside.with_extension("");
        assert_eq!(find(&bases, "Warm", absolute.to_str().unwrap()), None);
        assert_eq!(find(&bases, "Warm", "../escape"), None);
        assert_eq!(find(&bases, "Warm", "../../escape"), None);
        assert_eq!(find(&bases, "Warm", "sub/bell"), None);
        assert_eq!(find(&bases, "Warm", "..-extra"), None);
        assert_eq!(find(&bases, "../Evil", "evil"), None);
        assert_eq!(themes(&bases, "Warm"), ["Warm", "Base", FALLBACK_THEME]);
    }

    #[test]
    fn decoded_cache_bounds_entries_and_bytes() {
        let mut cache = Cache::default();
        let small = || {
            Rc::new(Clip {
                rate: 8000,
                channels: 1,
                samples: vec![0.0; 16],
            })
        };
        for index in 0..MAX_CACHED_CLIPS {
            cache.insert(PathBuf::from(format!("clip-{index}.wav")), None, small());
        }
        assert!(cache.get(Path::new("clip-0.wav"), None).is_some());
        cache.insert(PathBuf::from("clip-extra.wav"), None, small());
        assert_eq!(cache.entries.len(), MAX_CACHED_CLIPS);
        assert!(cache.get(Path::new("clip-0.wav"), None).is_some());
        assert!(cache.get(Path::new("clip-1.wav"), None).is_none());

        let half_limit = MAX_CACHED_BYTES / BYTES_PER_SAMPLE / 2 + 1;
        let large = || {
            Rc::new(Clip {
                rate: 48_000,
                channels: 2,
                samples: vec![0.0; half_limit],
            })
        };
        cache.insert(PathBuf::from("large-a.wav"), None, large());
        cache.insert(PathBuf::from("large-b.wav"), None, large());
        assert!(cache.bytes <= MAX_CACHED_BYTES);
        assert!(cache.get(Path::new("large-a.wav"), None).is_none());
        assert!(cache.get(Path::new("large-b.wav"), None).is_some());
    }

    #[test]
    fn pending_decodes_are_capped_and_released_on_drop() {
        let sounds = Sounds::new();
        let mut slots = Vec::new();
        for _ in 0..MAX_PENDING_DECODES {
            slots.push(sounds.begin_decode().expect("slot available"));
        }
        assert!(sounds.begin_decode().is_none());
        slots.pop();
        assert!(sounds.begin_decode().is_some());
    }

    #[test]
    fn voice_mixer_mixes_polyphonically_clamps_and_closes_when_idle() {
        let mut mixer = VoiceMixer::new(100);
        let clip = Rc::new(Clip {
            rate: 100,
            channels: 2,
            samples: vec![0.8, 0.8, 0.4, 0.4],
        });
        mixer.push(Rc::clone(&clip), 1.0);
        mixer.push(Rc::clone(&clip), 1.0);
        let mut bytes = vec![0_u8; 4 * 2 * BYTES_PER_SAMPLE];
        let (frames, close) = mixer.fill(&mut bytes, 4);
        assert_eq!(frames, 4);
        assert!(!close);
        let written: Vec<f32> = bytes
            .as_chunks::<BYTES_PER_SAMPLE>()
            .0
            .iter()
            .map(|&b| f32::from_le_bytes(b))
            .collect();
        // Frame 0: 0.8 + 0.8 clamped to 1.0; frame 1: 0.4 + 0.4 = 0.8; frames 2..4: silence.
        assert!((written[0] - 1.0).abs() < 1e-6);
        assert!((written[2] - 0.8).abs() < 1e-6);
        assert!(written[4].abs() < 1e-6);

        // Idle frames accumulate up to rate * KEY_STREAM_IDLE_SECS and trigger close once.
        let mut big = vec![0_u8; 100 * KEY_STREAM_IDLE_SECS * 2 * BYTES_PER_SAMPLE];
        let (_, should_close) = mixer.fill(&mut big, 0);
        assert!(should_close);
        let (_, again) = mixer.fill(&mut bytes, 4);
        assert!(!again);
    }

    #[test]
    fn key_gain_uses_quadratic_taper_and_clamps_range() {
        assert!(key_gain(-0.5).abs() < 1e-6);
        assert!(key_gain(0.0).abs() < 1e-6);
        assert!((key_gain(0.5) - 0.25).abs() < 1e-6);
        assert!((key_gain(1.0) - 1.0).abs() < 1e-6);
        assert!((key_gain(2.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn key_stream_watchdog_closes_stalled_slot_and_ignores_replaced_stream() {
        struct StubStream {
            id: u64,
            _watchdog: Option<meridian_loop::Source>,
        }

        let mut event_loop = meridian_loop::Loop::new().expect("event loop");
        let slot: Rc<RefCell<Option<StubStream>>> = Rc::default();

        // Stalled stream closes on wall-clock watchdog even when no audio callback fires.
        let id = 1;
        let watchdog = arm_watchdog(
            Rc::downgrade(&slot),
            Duration::from_millis(25),
            move |current| current.id == id,
        );
        slot.replace(Some(StubStream {
            id,
            _watchdog: Some(watchdog),
        }));
        meridian_loop::after(Duration::from_millis(70), meridian_loop::quit).keep();
        event_loop.run().expect("run watchdog");
        assert!(slot.borrow().is_none(), "stalled stream was not closed");

        // Replacing the stream id prevents an older watchdog from closing the new stream.
        let mut event_loop = meridian_loop::Loop::new().expect("second event loop");
        let stale_watchdog =
            arm_watchdog(Rc::downgrade(&slot), Duration::from_millis(15), |current| {
                current.id == 1
            });
        let fresh_watchdog = arm_watchdog(
            Rc::downgrade(&slot),
            Duration::from_millis(120),
            |current| current.id == 2,
        );
        slot.replace(Some(StubStream {
            id: 2,
            _watchdog: Some(fresh_watchdog),
        }));
        meridian_loop::after(Duration::from_millis(45), meridian_loop::quit).keep();
        event_loop.run().expect("run second watchdog");
        let kept = slot.borrow();
        assert_eq!(
            kept.as_ref().map(|stream| stream.id),
            Some(2),
            "stale watchdog dropped replacement stream"
        );
        drop(kept);
        drop(stale_watchdog);
        slot.replace(None);
    }

    #[test]
    fn sound_settings_cache_serves_repeated_reads_and_invalidates_on_write() {
        let folder = tempfile::tempdir().expect("temp config dir");
        let store = Store::at(folder.path());
        store
            .update(|sound: &mut groups::Sound| {
                sound.theme = "meridian".to_owned();
                sound.event_sounds = true;
            })
            .expect("write initial sound settings");

        let mut event_loop = meridian_loop::Loop::new().expect("event loop");
        let sounds = Sounds::with_store(store.clone(), true);
        assert!(sounds.settings.watch.is_some());
        assert_eq!(sounds.theme(), "meridian");
        assert!(sounds.settings.cached.borrow().is_some());

        store
            .update(|sound: &mut groups::Sound| {
                sound.theme = "custom-theme".to_owned();
                sound.event_sounds = false;
            })
            .expect("update sound settings");
        meridian_loop::after(Duration::from_millis(80), meridian_loop::quit).keep();
        event_loop.run().expect("dispatch config watch");

        assert!(
            sounds.settings.cached.borrow().is_none(),
            "watcher did not invalidate cached sound settings"
        );
        assert_eq!(sounds.theme(), "custom-theme");
        assert!(!sounds.enabled());
    }

    #[test]
    fn key_decode_guard_deduplicates_concurrent_cold_decodes_and_releases_on_drop() {
        let sounds = Sounds::new();
        let guard = sounds
            .begin_key_decode("meridian", "keyboard-key-press")
            .expect("first cold decode accepted");
        assert!(
            sounds
                .begin_key_decode("meridian", "keyboard-key-press")
                .is_none(),
            "duplicate concurrent cold decode must be skipped"
        );
        assert!(
            sounds
                .begin_key_decode("meridian", "keyboard-key-action")
                .is_some(),
            "distinct key sound may decode concurrently"
        );
        drop(guard);
        assert!(
            sounds
                .begin_key_decode("meridian", "keyboard-key-press")
                .is_some(),
            "dropping guard must release in-flight slot"
        );
    }
}
