//! The desktop's sounds, named as the freedesktop sound naming
//! specification names them: found in the sound theme the sound settings
//! pick, the themes it inherits and the freedesktop one last, decoded once and played on PipeWire streams of
//! their own, in the notification role, as loud as the sound settings'
//! alert volume says. Event sounds turned off silence them all.

mod decode;
mod playback;

#[cfg(test)]
use std::time::Duration;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use meridian_config::{Group, Store, groups};

pub use self::decode::{bases, channel_names, decode, is_valid_name, resolve};
use self::playback::{
    KEY_STREAM_WATCHDOG, KeyStream, Place, Playing, arm_watchdog, open_key_stream, stream,
};
#[cfg(test)]
use self::{
    decode::{
        FALLBACK_THEME, INDEX, MAX_SAMPLES, find, most_samples, read_index, themes, two_channels,
    },
    playback::{CUT_FADE_PER_SECOND, KEY_STREAM_IDLE_SECS, VoiceMixer},
};
use crate::mixer::Core;

/// The name the streams' nodes go by, which the mixer does not count as
/// something playing.
pub const NODE_NAME: &str = "meridian-sound";
const BYTES_PER_SAMPLE: usize = size_of::<f32>();
// Caps cached clips so distinct theme sounds cannot grow daemon memory without bound.
const MAX_CACHED_CLIPS: usize = 32;
// Caps cached PCM at about two full-length 192 kHz stereo clips.
const MAX_CACHED_BYTES: usize = 32 * 1024 * 1024;
// Caps simultaneous PipeWire streams to prevent node and fd exhaustion.
const MAX_PLAYING: usize = 8;
// Caps concurrent off-thread decodes so burst calls cannot exhaust memory.
const MAX_PENDING_DECODES: usize = 8;
// Caps cached key-press clips by (theme, name) to bound resident daemon memory.
const MAX_KEY_CLIPS: usize = 8;

/// A sound decoded: interleaved samples, one or two channels.
#[derive(Debug, PartialEq)]
pub struct Clip {
    pub(super) rate: u32,
    pub(super) channels: usize,
    pub(super) samples: Vec<f32>,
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

#[cfg(test)]
mod tests;
