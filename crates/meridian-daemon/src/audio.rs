//! `org.hexmoss.meridian.Audio`: the sound outputs and inputs, the default ones'
//! volumes, and the apps playing sound with theirs, for the top bar, the
//! volume keys and Settings; and the desktop's sounds, played as asked.
//! How loud both are, told in `Levels` every moment to those who asked.
//! `org.hexmoss.meridian.Privacy`: which apps record sound, and whether a camera
//! films or the screen is shared, for the top bar to show. What changes is announced by `PropertiesChanged`.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Display,
    path::PathBuf,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use meridian_loop::{
    Source, Task,
    bus::{self, Calls, Outbox},
};
use pipewire::{context::ContextRc, loop_::LoopRc, loop_::Timeout};
use zbus::{Connection, fdo, message::Header, object_server::SignalEmitter, zvariant::Value};

use crate::{
    call_focus::{CallFocus, FocusEffects},
    levels::Meters,
    mixer::{CallSnapshot, Mixer, POSITIONS, Sound, Stream, Watched},
    sounds::{self, Sounds},
};

const PATH: &str = "/org/hexmoss/meridian/Audio";
const INTERFACE: &str = "org.hexmoss.meridian.Audio";
const PROPERTY_NAMES: [&str; 20] = [
    "Available",
    "Active",
    "Volume",
    "Muted",
    "Outputs",
    "DefaultOutput",
    "Balance",
    "Channels",
    "HasInput",
    "InputMuted",
    "Inputs",
    "DefaultInput",
    "InputVolume",
    "Streams",
    "RecordingStreams",
    "OutputProfiles",
    "OutputProfile",
    "InputProfiles",
    "InputProfile",
    "SuppressAvrcpPlay",
];
const PRIVACY_PATH: &str = "/org/hexmoss/meridian/Privacy";
const PRIVACY: &str = "org.hexmoss.meridian.Privacy";
const PRIVACY_PROPERTY_NAMES: [&str; 3] = ["Recording", "Filming", "SharingScreen"];
const MAX_VOLUME: f64 = 1.5;
const LEVELS_EVERY: Duration = Duration::from_millis(50);
/// Caps rapid PipeWire volume writes to ~30 Hz while applying the first write immediately.
const VOLUME_PACE: Duration = Duration::from_millis(33);
/// Persists PipeWire route state once a volume burst has been quiet for this long.
const ROUTE_SAVE_DELAY: Duration = Duration::from_millis(300);
/// How long to wait before trying PipeWire again.
const RETRY: Duration = Duration::from_secs(2);

enum Set {
    Volume(f64),
    Muted(bool),
    DefaultOutput(String),
    Balance(f64),
    OutputProfile(i32),
    InputProfile(i32),
    InputMuted(bool),
    DefaultInput(String),
    InputVolume(f64),
    StreamVolume(u32, f64),
    StreamMuted(u32, bool),
    StreamTarget(u32, String),
}

#[derive(Clone, Default)]
struct AudioState {
    sound: Sound,
    suppress_avrcp_play: bool,
}

struct Served {
    calls: Calls<Shared>,
    told: Arc<Mutex<AudioState>>,
}

impl Served {
    fn set(&self, set: Set) -> impl Future<Output = fdo::Result<()>> + use<'_> {
        self.calls.run(move |shared| shared.call(set))
    }

    fn get<T>(&self, name: &str) -> fdo::Result<T>
    where
        T: TryFrom<Value<'static>>,
        T::Error: Display,
    {
        let value = value_of(
            &self.told.lock().unwrap_or_else(PoisonError::into_inner),
            name,
        );
        T::try_from(value).map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

fn sender(header: &Header<'_>) -> fdo::Result<String> {
    header
        .sender()
        .map(ToString::to_string)
        .ok_or_else(|| fdo::Error::InvalidArgs("a caller with no name".to_owned()))
}

fn finite(value: f64) -> fdo::Result<f64> {
    value
        .is_finite()
        .then_some(value)
        .ok_or_else(|| fdo::Error::InvalidArgs(format!("{value} is not finite")))
}

#[zbus::interface(name = "org.hexmoss.meridian.Audio")]
impl Served {
    async fn set_volume(&self, volume: f64) -> fdo::Result<()> {
        self.set(Set::Volume(finite(volume)?)).await
    }

    async fn set_muted(&self, muted: bool) -> fdo::Result<()> {
        self.set(Set::Muted(muted)).await
    }

    async fn set_default_output(&self, name: String) -> fdo::Result<()> {
        self.set(Set::DefaultOutput(name)).await
    }

    async fn set_balance(&self, balance: f64) -> fdo::Result<()> {
        self.set(Set::Balance(finite(balance)?)).await
    }

    async fn set_output_profile(&self, index: i32) -> fdo::Result<()> {
        self.set(Set::OutputProfile(index)).await
    }

    async fn set_input_profile(&self, index: i32) -> fdo::Result<()> {
        self.set(Set::InputProfile(index)).await
    }

    async fn set_input_muted(&self, muted: bool) -> fdo::Result<()> {
        self.set(Set::InputMuted(muted)).await
    }

    async fn set_default_input(&self, name: String) -> fdo::Result<()> {
        self.set(Set::DefaultInput(name)).await
    }

    async fn set_input_volume(&self, volume: f64) -> fdo::Result<()> {
        self.set(Set::InputVolume(finite(volume)?)).await
    }

    async fn set_stream_volume(&self, id: u32, volume: f64) -> fdo::Result<()> {
        self.set(Set::StreamVolume(id, finite(volume)?)).await
    }

    async fn set_stream_muted(&self, id: u32, muted: bool) -> fdo::Result<()> {
        self.set(Set::StreamMuted(id, muted)).await
    }

    async fn set_stream_target(&self, id: u32, name: String) -> fdo::Result<()> {
        self.set(Set::StreamTarget(id, name)).await
    }

    async fn play(&self, name: String) -> fdo::Result<()> {
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        self.calls
            .run(move |shared| shared.play_theme(name, false))
            .await
    }

    async fn play_if_quiet(&self, name: String) -> fdo::Result<()> {
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        self.calls
            .run(move |shared| shared.play_theme(name, true))
            .await
    }

    async fn play_key(&self, name: String, volume: f64) -> fdo::Result<()> {
        if !sounds::is_valid_name(&name) {
            return Err(fdo::Error::InvalidArgs(format!(
                "invalid sound name: {name}"
            )));
        }
        let volume = finite(volume)?;
        self.calls
            .run(move |shared| shared.play_key(name, volume))
            .await
    }

    async fn play_file(&self, path: String) -> fdo::Result<()> {
        self.calls
            .run(move |shared| shared.play_file(path.into()))
            .await
    }

    async fn test_channel(&self, channel: String) -> fdo::Result<()> {
        self.calls
            .run(move |shared| shared.test_channel(&channel))
            .await
    }

    /// `Levels` told to the caller until it asks no more or goes away.
    async fn watch_levels(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        let sender = sender(&header)?;
        self.calls
            .run(move |shared| shared.watch_levels(sender))
            .await
    }

    async fn unwatch_levels(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        let sender = sender(&header)?;
        self.calls
            .run(move |shared| shared.unwatch_levels(&sender))
            .await
    }

    #[zbus(signal)]
    async fn levels(emitter: &SignalEmitter<'_>, output: f64, input: f64) -> zbus::Result<()>;

    #[zbus(property)]
    fn available(&self) -> fdo::Result<bool> {
        self.get("Available")
    }

    #[zbus(property)]
    fn active(&self) -> fdo::Result<bool> {
        self.get("Active")
    }

    #[zbus(property)]
    fn volume(&self) -> fdo::Result<f64> {
        self.get("Volume")
    }

    #[zbus(property)]
    fn muted(&self) -> fdo::Result<bool> {
        self.get("Muted")
    }

    #[zbus(property)]
    fn outputs(&self) -> fdo::Result<Vec<(String, String)>> {
        self.get("Outputs")
    }

    #[zbus(property)]
    fn default_output(&self) -> fdo::Result<String> {
        self.get("DefaultOutput")
    }

    #[zbus(property)]
    fn balance(&self) -> fdo::Result<f64> {
        self.get("Balance")
    }

    #[zbus(property)]
    fn channels(&self) -> fdo::Result<Vec<String>> {
        self.get("Channels")
    }

    #[zbus(property)]
    fn has_input(&self) -> fdo::Result<bool> {
        self.get("HasInput")
    }

    #[zbus(property)]
    fn input_muted(&self) -> fdo::Result<bool> {
        self.get("InputMuted")
    }

    #[zbus(property)]
    fn inputs(&self) -> fdo::Result<Vec<(String, String)>> {
        self.get("Inputs")
    }

    #[zbus(property)]
    fn default_input(&self) -> fdo::Result<String> {
        self.get("DefaultInput")
    }

    #[zbus(property)]
    fn input_volume(&self) -> fdo::Result<f64> {
        self.get("InputVolume")
    }

    #[zbus(property)]
    fn streams(&self) -> fdo::Result<Vec<StreamValue>> {
        self.get("Streams")
    }

    #[zbus(property)]
    fn recording_streams(&self) -> fdo::Result<Vec<StreamValue>> {
        self.get("RecordingStreams")
    }

    #[zbus(property)]
    fn output_profiles(&self) -> fdo::Result<Vec<(i32, String)>> {
        self.get("OutputProfiles")
    }

    #[zbus(property)]
    fn output_profile(&self) -> fdo::Result<i32> {
        self.get("OutputProfile")
    }

    #[zbus(property)]
    fn input_profiles(&self) -> fdo::Result<Vec<(i32, String)>> {
        self.get("InputProfiles")
    }

    #[zbus(property)]
    fn input_profile(&self) -> fdo::Result<i32> {
        self.get("InputProfile")
    }

    #[zbus(property)]
    fn suppress_avrcp_play(&self) -> fdo::Result<bool> {
        self.get("SuppressAvrcpPlay")
    }
}

type StreamValue = (u32, String, String, String, f64, bool, String);

struct PrivacyServed {
    told: Arc<Mutex<Watched>>,
}

impl PrivacyServed {
    fn get<T>(&self, name: &str) -> fdo::Result<T>
    where
        T: TryFrom<Value<'static>>,
        T::Error: Display,
    {
        let watched = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        T::try_from(privacy_value_of(&watched, name))
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

#[zbus::interface(name = "org.hexmoss.meridian.Privacy")]
impl PrivacyServed {
    #[zbus(property)]
    fn recording(&self) -> fdo::Result<Vec<String>> {
        self.get("Recording")
    }

    #[zbus(property)]
    fn filming(&self) -> fdo::Result<bool> {
        self.get("Filming")
    }

    #[zbus(property)]
    fn sharing_screen(&self) -> fdo::Result<bool> {
        self.get("SharingScreen")
    }
}

#[derive(Default)]
struct Levels {
    watchers: HashMap<String, Task>,
    meters: Option<Meters>,
    tick: Option<Source>,
}

impl Levels {
    fn stop(&mut self) {
        self.meters = None;
        self.tick = None;
    }
}

/// The objects on the bus, and PipeWire behind them.
pub struct Audio {
    _shared: Rc<Shared>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum VolumeTarget {
    Output,
    Input,
    Balance,
    Stream(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum VolumeAction {
    ApplyNow { value: f64, save: bool },
    Defer(Duration),
}

struct PacedTarget {
    last_applied: Instant,
    pending: Option<f64>,
}

#[derive(Default)]
struct VolumePacer {
    entries: HashMap<VolumeTarget, PacedTarget>,
    flush_timer: Option<Source>,
    save_output: bool,
    save_input: bool,
    save_timer: Option<Source>,
}

impl VolumePacer {
    fn submit(&mut self, target: VolumeTarget, value: f64, now: Instant) -> VolumeAction {
        self.entries.retain(|key, entry| {
            !matches!(key, VolumeTarget::Stream(_))
                || *key == target
                || entry.pending.is_some()
                || now.saturating_duration_since(entry.last_applied) < ROUTE_SAVE_DELAY
        });
        match self.entries.get_mut(&target) {
            None => {
                self.entries.insert(
                    target,
                    PacedTarget {
                        last_applied: now,
                        pending: None,
                    },
                );
                VolumeAction::ApplyNow { value, save: true }
            }
            Some(entry) => {
                let elapsed = now.saturating_duration_since(entry.last_applied);
                if elapsed >= VOLUME_PACE {
                    let save = elapsed >= ROUTE_SAVE_DELAY;
                    entry.last_applied = now;
                    entry.pending = None;
                    VolumeAction::ApplyNow { value, save }
                } else {
                    entry.pending = Some(value);
                    VolumeAction::Defer(VOLUME_PACE.saturating_sub(elapsed))
                }
            }
        }
    }

    fn flush_due(&mut self, now: Instant) -> (Vec<(VolumeTarget, f64)>, Option<Duration>) {
        let mut ready = Vec::new();
        let mut next_wait: Option<Duration> = None;
        for (&target, entry) in &mut self.entries {
            let Some(value) = entry.pending else {
                continue;
            };
            let wait =
                VOLUME_PACE.saturating_sub(now.saturating_duration_since(entry.last_applied));
            if wait.is_zero() {
                entry.pending = None;
                entry.last_applied = now;
                ready.push((target, value));
            } else {
                next_wait = Some(next_wait.map_or(wait, |prev| prev.min(wait)));
            }
        }
        (ready, next_wait)
    }

    fn take_pending(&mut self, target: VolumeTarget, now: Instant) -> Option<f64> {
        let entry = self.entries.get_mut(&target)?;
        let value = entry.pending.take()?;
        entry.last_applied = now;
        Some(value)
    }

    fn drop_target(&mut self, target: VolumeTarget) {
        self.entries.remove(&target);
    }

    fn mark_unsaved(&mut self, target: VolumeTarget) -> bool {
        match target {
            VolumeTarget::Output | VolumeTarget::Balance => {
                self.save_output = true;
                true
            }
            VolumeTarget::Input => {
                self.save_input = true;
                true
            }
            VolumeTarget::Stream(_) => false,
        }
    }

    fn drop_output_for_switch(&mut self) -> bool {
        self.drop_target(VolumeTarget::Output);
        self.drop_target(VolumeTarget::Balance);
        let save = std::mem::take(&mut self.save_output);
        if !self.save_input {
            self.save_timer = None;
        }
        save
    }

    fn drop_input_for_switch(&mut self) -> bool {
        self.drop_target(VolumeTarget::Input);
        let save = std::mem::take(&mut self.save_input);
        if !self.save_output {
            self.save_timer = None;
        }
        save
    }

    fn clear_all(&mut self) {
        self.entries.clear();
        self.flush_timer = None;
        self.save_output = false;
        self.save_input = false;
        self.save_timer = None;
    }
}

struct Shared {
    connection: Connection,
    outbox: Outbox,
    state: RefCell<AudioState>,
    watched: RefCell<Watched>,
    told_state: Arc<Mutex<AudioState>>,
    told_watched: Arc<Mutex<Watched>>,
    mixer: RefCell<Option<Mixer>>,
    volumes: RefCell<VolumePacer>,
    sounds: Sounds,
    levels: RefCell<Levels>,
    players: RefCell<Option<Rc<meridian_mpris::Players>>>,
    call_snapshot: RefCell<CallSnapshot>,
    call_focus: RefCell<CallFocus>,
    focus_timer: RefCell<Option<Source>>,
    context: ContextRc,
    _loop: LoopRc,
    _watch: Source,
}

impl Audio {
    /// Serves the sound on `session`.
    pub async fn serve(session: &Connection) -> zbus::Result<Self> {
        let failed = |error: pipewire::Error| zbus::Error::Failure(error.to_string());
        let pipewire_loop = LoopRc::new(None).map_err(failed)?;
        let context = ContextRc::new(&pipewire_loop, None).map_err(failed)?;
        // PipeWire's loop runs inside the daemon's: its fd wakes the loop,
        // which lets it dispatch what is ready.
        let iterated = pipewire_loop.clone();
        let fd = pipewire_loop.fd().try_clone_to_owned()?;
        let watch = meridian_loop::readable(fd, move || {
            iterated.iterate(Timeout::None);
            true
        })?;
        let shared = Rc::new(Shared {
            connection: session.clone(),
            outbox: Outbox::new(session),
            state: RefCell::default(),
            watched: RefCell::default(),
            told_state: Arc::default(),
            told_watched: Arc::default(),
            mixer: RefCell::default(),
            volumes: RefCell::default(),
            sounds: Sounds::watching(),
            levels: RefCell::default(),
            players: RefCell::default(),
            call_snapshot: RefCell::default(),
            call_focus: RefCell::default(),
            focus_timer: RefCell::default(),
            context,
            _loop: pipewire_loop,
            _watch: watch,
        });
        let server = session.object_server();
        server
            .at(
                PATH,
                Served {
                    calls: Calls::serve(Rc::downgrade(&shared)),
                    told: Arc::clone(&shared.told_state),
                },
            )
            .await?;
        server
            .at(
                PRIVACY_PATH,
                PrivacyServed {
                    told: Arc::clone(&shared.told_watched),
                },
            )
            .await?;
        start_call_focus(&shared);
        connect(&shared);
        Ok(Self { _shared: shared })
    }
}

impl Shared {
    fn resolve_theme(
        self: &Rc<Self>,
        lookup: Vec<String>,
        on_ready: impl FnOnce(&Self, &Mixer, Rc<sounds::Clip>) + 'static,
    ) {
        let Some(slot) = self.sounds.begin_decode() else {
            tracing::debug!("too many sounds decoding; dropping {:?}", lookup.first());
            return;
        };
        let bases = sounds::bases();
        let theme = self.sounds.theme();
        let cached = self.sounds.cached_mtimes();
        let shared = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let _slot = slot;
            let Ok(Some(resolved)) = meridian_loop::off_thread(move || {
                sounds::resolve(&bases, &theme, &lookup, &cached)
            })
            .await
            else {
                return;
            };
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let mixer = shared.mixer.borrow();
            let Some(mixer) = mixer.as_ref() else {
                return;
            };
            if let Some(clip) = shared.sounds.take_resolved(resolved) {
                on_ready(&shared, mixer, clip);
            }
        });
    }

    fn play_theme(self: &Rc<Self>, name: String, quiet: bool) {
        if !self.sounds.enabled() {
            return;
        }
        {
            let mixer = self.mixer.borrow();
            let Some(mixer) = mixer.as_ref() else {
                return;
            };
            if quiet && (mixer.playing() || self.sounds.busy_but(&name)) {
                return;
            }
        }
        let played = name.clone();
        self.resolve_theme(vec![name], move |shared, mixer, clip| {
            if !shared.sounds.enabled() {
                return;
            }
            if quiet && (mixer.playing() || shared.sounds.busy_but(&played)) {
                return;
            }
            if quiet {
                shared.sounds.cut(&played);
            }
            shared.sounds.play_clip(mixer.core(), &played, clip);
        });
    }

    fn output_audible(&self) -> bool {
        output_audible(&self.state.borrow().sound)
    }

    fn play_key(self: &Rc<Self>, name: String, volume: f64) {
        if sounds::key_gain(volume) <= 0.0 || !self.output_audible() {
            return;
        }
        let theme = self.sounds.theme();
        if let Some(clip) = self.sounds.cached_key_clip(&theme, &name) {
            if let Some(mixer) = self.mixer.borrow().as_ref() {
                self.sounds.play_key_clip(mixer.core(), clip, volume);
            }
            return;
        }
        if self.mixer.borrow().is_none() {
            return;
        }
        let Some(decoding) = self.sounds.begin_key_decode(&theme, &name) else {
            return;
        };
        let cached_name = name.clone();
        self.resolve_theme(vec![name], move |shared, mixer, clip| {
            let _decoding = decoding;
            let stereo = shared.sounds.cache_key_clip(theme, cached_name, &clip);
            if shared.output_audible() {
                shared.sounds.play_key_clip(mixer.core(), stereo, volume);
            }
        });
    }

    fn test_channel(self: &Rc<Self>, channel: &str) {
        let Some(&(_, position)) = POSITIONS.iter().find(|(name, _)| *name == channel) else {
            return;
        };
        let Some(names) = sounds::channel_names(position) else {
            return;
        };
        if self.mixer.borrow().is_none() {
            return;
        }
        let lookup = names.iter().map(|name| (*name).to_owned()).collect();
        let label = names[0];
        self.resolve_theme(lookup, move |shared, mixer, clip| {
            shared
                .sounds
                .play_channel_clip(mixer.core(), label, &clip, position);
        });
    }

    fn play_file(self: &Rc<Self>, file: PathBuf) {
        if !self.sounds.enabled() || self.mixer.borrow().is_none() {
            return;
        }
        let Some(slot) = self.sounds.begin_decode() else {
            tracing::debug!("too many sounds decoding; dropping {}", file.display());
            return;
        };
        let shared = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let _slot = slot;
            let read = file.clone();
            let Ok(Some(clip)) = meridian_loop::off_thread(move || sounds::decode(&read)).await
            else {
                return;
            };
            let Some(shared) = shared.upgrade() else {
                return;
            };
            if let Some(mixer) = shared.mixer.borrow().as_ref() {
                shared.sounds.play_file(mixer.core(), &file, clip);
            }
        });
    }

    fn apply_volume(&self, target: VolumeTarget, value: f64, save: bool) {
        let mixer = self.mixer.borrow();
        let Some(mixer) = mixer.as_ref() else {
            return;
        };
        match target {
            VolumeTarget::Output => mixer.set_volume(value, save),
            VolumeTarget::Balance => mixer.set_balance(value, save),
            VolumeTarget::Input => mixer.set_input_volume(value, save),
            VolumeTarget::Stream(id) => mixer.set_stream_volume(id, value),
        }
    }

    fn arm_volume_flush(self: &Rc<Self>, delay: Duration) {
        let weak = Rc::downgrade(self);
        self.volumes.borrow_mut().flush_timer = Some(meridian_loop::after(delay, move || {
            if let Some(shared) = weak.upgrade() {
                shared.flush_volumes();
            }
        }));
    }

    fn arm_route_save(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.volumes.borrow_mut().save_timer =
            Some(meridian_loop::after(ROUTE_SAVE_DELAY, move || {
                if let Some(shared) = weak.upgrade() {
                    shared.save_routes();
                }
            }));
    }

    fn submit_volume(self: &Rc<Self>, target: VolumeTarget, value: f64) {
        let now = Instant::now();
        let action = self.volumes.borrow_mut().submit(target, value, now);
        match action {
            VolumeAction::ApplyNow { value, save } => {
                self.apply_volume(target, value, save);
                if !save && self.volumes.borrow_mut().mark_unsaved(target) {
                    self.arm_route_save();
                }
            }
            VolumeAction::Defer(delay) => {
                if self.volumes.borrow().flush_timer.is_none() {
                    self.arm_volume_flush(delay);
                }
            }
        }
    }

    fn flush_volumes(self: &Rc<Self>) {
        let (ready, next) = {
            let mut pacer = self.volumes.borrow_mut();
            pacer.flush_timer = None;
            pacer.flush_due(Instant::now())
        };
        let mut needs_save = false;
        for (target, value) in ready {
            self.apply_volume(target, value, false);
            needs_save |= self.volumes.borrow_mut().mark_unsaved(target);
        }
        if needs_save {
            self.arm_route_save();
        }
        if let Some(delay) = next {
            self.arm_volume_flush(delay);
        }
    }

    fn save_routes(&self) {
        let (output, input) = {
            let mut pacer = self.volumes.borrow_mut();
            pacer.save_timer = None;
            (
                std::mem::take(&mut pacer.save_output),
                std::mem::take(&mut pacer.save_input),
            )
        };
        let mixer = self.mixer.borrow();
        let Some(mixer) = mixer.as_ref() else {
            return;
        };
        if output {
            mixer.save_output_route();
        }
        if input {
            mixer.save_input_route();
        }
    }

    fn flush_pending_target(&self, target: VolumeTarget) {
        let pending = self
            .volumes
            .borrow_mut()
            .take_pending(target, Instant::now());
        if let Some(value) = pending {
            self.apply_volume(target, value, true);
        }
    }

    fn drop_output_pending(&self) {
        let save = self.volumes.borrow_mut().drop_output_for_switch();
        if save && let Some(mixer) = self.mixer.borrow().as_ref() {
            mixer.save_output_route();
        }
    }

    fn drop_input_pending(&self) {
        let save = self.volumes.borrow_mut().drop_input_for_switch();
        if save && let Some(mixer) = self.mixer.borrow().as_ref() {
            mixer.save_input_route();
        }
    }

    fn call(self: &Rc<Self>, call: Set) {
        if self.mixer.borrow().is_none() {
            return;
        }
        match call {
            Set::Volume(volume) => {
                self.submit_volume(VolumeTarget::Output, volume.clamp(0.0, MAX_VOLUME));
            }
            Set::Balance(balance) => self.submit_volume(VolumeTarget::Balance, balance),
            Set::InputVolume(volume) => {
                self.submit_volume(VolumeTarget::Input, volume.clamp(0.0, MAX_VOLUME));
            }
            Set::StreamVolume(id, volume) => {
                self.submit_volume(VolumeTarget::Stream(id), volume.clamp(0.0, MAX_VOLUME));
            }
            Set::Muted(muted) => {
                self.flush_pending_target(VolumeTarget::Output);
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_muted(muted);
                }
            }
            Set::InputMuted(muted) => {
                self.flush_pending_target(VolumeTarget::Input);
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_input_muted(muted);
                }
            }
            Set::StreamMuted(id, muted) => {
                self.flush_pending_target(VolumeTarget::Stream(id));
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_stream_muted(id, muted);
                }
            }
            Set::OutputProfile(index) => {
                self.drop_output_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_output_profile(index);
                }
            }
            Set::InputProfile(index) => {
                self.drop_input_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_input_profile(index);
                }
            }
            Set::DefaultOutput(name) => {
                self.drop_output_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_default_output(&name);
                }
            }
            Set::DefaultInput(name) => {
                self.drop_input_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_default_input(&name);
                }
            }
            Set::StreamTarget(id, name) => {
                self.volumes
                    .borrow_mut()
                    .drop_target(VolumeTarget::Stream(id));
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_stream_target(id, &name);
                }
            }
        }
    }

    fn watch_levels(self: &Rc<Self>, sender: String) {
        if self.levels.borrow().watchers.contains_key(&sender) {
            return;
        }
        let weak = Rc::downgrade(self);
        let name = sender.clone();
        let watcher = bus::when_gone(&self.connection, sender.clone(), move || {
            if let Some(shared) = weak.upgrade() {
                shared.unwatch_levels(&name);
            }
        });
        self.levels.borrow_mut().watchers.insert(sender, watcher);
        self.start_meters();
    }

    fn unwatch_levels(&self, sender: &str) {
        let mut levels = self.levels.borrow_mut();
        levels.watchers.remove(sender);
        if levels.watchers.is_empty() {
            levels.stop();
        }
    }

    fn start_meters(self: &Rc<Self>) {
        let mut levels = self.levels.borrow_mut();
        if levels.meters.is_some() || levels.watchers.is_empty() {
            return;
        }
        let Some(mixer) = self.mixer.borrow().as_ref().map(Mixer::core).cloned() else {
            return;
        };
        match Meters::new(&mixer) {
            Ok(meters) => levels.meters = Some(meters),
            Err(error) => {
                tracing::warn!("no level meters: {error}");
                return;
            }
        }
        let weak = Rc::downgrade(self);
        levels.tick = Some(meridian_loop::every(LEVELS_EVERY, move || {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let told = shared.levels.borrow().meters.as_ref().map(Meters::take);
            if let Some(told) = told {
                shared.outbox.signal(PATH, INTERFACE, "Levels", &told);
            }
        }));
    }

    fn apply(&self, sound: Sound, watched: Watched) {
        let before = {
            let mut state = self.state.borrow_mut();
            let before = state.clone();
            state.sound = sound;
            self.told_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone_from(&state);
            before
        };
        if !self.output_audible() {
            self.sounds.stop_key_stream();
        }
        self.announce(PATH, INTERFACE, &PROPERTY_NAMES, |name| {
            (
                value_of(&before, name),
                value_of(&self.state.borrow(), name),
            )
        });
        self.apply_watched(watched);
    }

    fn update_call_focus_pipewire(self: &Rc<Self>, snapshot: CallSnapshot) {
        self.call_snapshot.replace(snapshot);
        let players = self.player_snapshots();
        let snapshot = self.call_snapshot.borrow().clone();
        let effects = self
            .call_focus
            .borrow_mut()
            .on_pipewire(&snapshot, &players, Instant::now());
        self.apply_focus_effects(&effects);
    }

    fn update_call_focus_players(self: &Rc<Self>) {
        let players = self.player_snapshots();
        let effects = self
            .call_focus
            .borrow_mut()
            .on_players(&players, Instant::now());
        self.apply_focus_effects(&effects);
    }

    fn tick_call_focus(self: &Rc<Self>) {
        self.focus_timer.replace(None);
        let players = self.player_snapshots();
        let snapshot = self.call_snapshot.borrow().clone();
        let effects = self
            .call_focus
            .borrow_mut()
            .on_timer(&snapshot, &players, Instant::now());
        self.apply_focus_effects(&effects);
    }

    fn reset_call_focus(self: &Rc<Self>) {
        self.focus_timer.replace(None);
        self.call_snapshot.replace(CallSnapshot::default());
        let effects = self.call_focus.borrow_mut().on_pipewire_lost();
        self.apply_focus_effects(&effects);
    }

    fn player_snapshots(&self) -> Vec<meridian_mpris::PlayerSnapshot> {
        self.players
            .borrow()
            .as_deref()
            .map_or_else(Vec::new, meridian_mpris::Players::snapshots)
    }

    fn apply_focus_effects(self: &Rc<Self>, effects: &FocusEffects) {
        if let Some(players) = self.players.borrow().as_ref() {
            for name in &effects.pause {
                players.pause_player(name);
            }
            for name in &effects.play {
                players.play_player(name);
            }
        }
        if let Some(deadline) = effects.next_deadline {
            let delay = deadline.saturating_duration_since(Instant::now());
            let weak = Rc::downgrade(self);
            self.focus_timer
                .replace(Some(meridian_loop::after(delay, move || {
                    if let Some(shared) = weak.upgrade() {
                        shared.tick_call_focus();
                    }
                })));
        } else {
            self.focus_timer.replace(None);
        }
        let changed = {
            let mut state = self.state.borrow_mut();
            if state.suppress_avrcp_play == effects.suppress_avrcp_play {
                false
            } else {
                state.suppress_avrcp_play = effects.suppress_avrcp_play;
                self.told_state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .suppress_avrcp_play = effects.suppress_avrcp_play;
                true
            }
        };
        if changed {
            let values = HashMap::from([(
                "SuppressAvrcpPlay",
                Value::from(effects.suppress_avrcp_play),
            )]);
            self.outbox.properties_changed(PATH, INTERFACE, &values);
        }
    }

    fn apply_watched(&self, watched: Watched) {
        self.told_watched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(&watched);
        let before = self.watched.replace(watched);
        self.announce(PRIVACY_PATH, PRIVACY, &PRIVACY_PROPERTY_NAMES, |name| {
            (
                privacy_value_of(&before, name),
                privacy_value_of(&self.watched.borrow(), name),
            )
        });
    }

    fn announce(
        &self,
        path: &str,
        interface: &str,
        names: &[&'static str],
        values: impl Fn(&'static str) -> (Value<'static>, Value<'static>),
    ) {
        let changed: HashMap<&str, Value<'static>> = names
            .iter()
            .filter_map(|&name| {
                let (before, now) = values(name);
                (now != before).then_some((name, now))
            })
            .collect();
        self.outbox.properties_changed(path, interface, &changed);
    }
}

fn start_call_focus(shared: &Rc<Shared>) {
    let weak = Rc::downgrade(shared);
    let players = meridian_mpris::Players::watch_without_apps(move || {
        if let Some(shared) = weak.upgrade() {
            shared.update_call_focus_players();
        }
    });
    shared.players.replace(Some(players));
}

fn connect(shared: &Rc<Shared>) {
    let changed = Rc::downgrade(shared);
    let lost = Rc::downgrade(shared);
    let mixer = Mixer::connect(
        &shared.context,
        move || {
            if let Some(shared) = changed.upgrade() {
                let told = shared
                    .mixer
                    .borrow()
                    .as_ref()
                    .map(|mixer| (mixer.sound(), mixer.watched(), mixer.call_snapshot()));
                let (sound, watched, call) = told.unwrap_or_default();
                shared.apply(sound, watched);
                shared.update_call_focus_pipewire(call);
            }
        },
        move || {
            if let Some(shared) = lost.upgrade() {
                shared.levels.borrow_mut().stop();
                shared.volumes.borrow_mut().clear_all();
                shared.sounds.clear_playing();
                shared.sounds.stop_key_stream();
                shared.mixer.replace(None);
                shared.reset_call_focus();
                // Gone with PipeWire, as far as anyone watching can tell.
                shared.apply(Sound::default(), Watched::default());
                retry(Rc::downgrade(&shared));
            }
        },
    );
    match mixer {
        Ok(mixer) => {
            shared.mixer.replace(Some(mixer));
            shared.start_meters();
        }
        Err(error) => {
            tracing::debug!("no PipeWire yet: {error}");
            retry(Rc::downgrade(shared));
        }
    }
}

fn retry(shared: Weak<Shared>) {
    meridian_loop::after(RETRY, move || {
        if let Some(shared) = shared.upgrade() {
            connect(&shared);
        }
    })
    .keep();
}

fn value_of(state: &AudioState, name: &str) -> Value<'static> {
    let sound = &state.sound;
    let named = |devices: &[crate::mixer::Output]| {
        devices
            .iter()
            .map(|device| (device.name.clone(), device.description.clone()))
            .collect::<Vec<_>>()
    };
    match name {
        "Available" => sound.default_output.is_some().into(),
        "Active" => sound.active.into(),
        "Volume" => sound.volume.into(),
        "Muted" => sound.muted.into(),
        "Outputs" => named(&sound.outputs).into(),
        "DefaultOutput" => sound.default_output.clone().unwrap_or_default().into(),
        // Centered when there is no left and right to be between.
        "Balance" => sound.balance.unwrap_or(0.0).into(),
        "Channels" => sound.channels.clone().into(),
        "HasInput" => sound.input_muted.is_some().into(),
        "InputMuted" => sound.input_muted.unwrap_or(false).into(),
        "Inputs" => named(&sound.inputs).into(),
        "DefaultInput" => sound.default_input.clone().unwrap_or_default().into(),
        "InputVolume" => sound.input_volume.into(),
        "Streams" => streams_value(&sound.streams),
        "RecordingStreams" => streams_value(&sound.recording_streams),
        "OutputProfiles" => sound.output_profiles.choices.clone().into(),
        // -1 for none.
        "OutputProfile" => sound.output_profiles.current.unwrap_or(-1).into(),
        "InputProfiles" => sound.input_profiles.choices.clone().into(),
        "InputProfile" => sound.input_profiles.current.unwrap_or(-1).into(),
        "SuppressAvrcpPlay" => state.suppress_avrcp_play.into(),
        _ => unreachable!("only {INTERFACE}'s own properties are asked for, not {name}"),
    }
}

fn streams_value(streams: &[Stream]) -> Value<'static> {
    streams
        .iter()
        .map(|stream| -> StreamValue {
            (
                stream.id,
                stream.app.clone(),
                stream.icon.clone(),
                stream.app_id.clone(),
                stream.volume,
                stream.muted,
                stream.target.clone(),
            )
        })
        .collect::<Vec<_>>()
        .into()
}

fn output_audible(sound: &Sound) -> bool {
    sound.default_output.is_some() && !sound.muted && sound.volume > 0.0
}

fn privacy_value_of(watched: &Watched, name: &str) -> Value<'static> {
    match name {
        "Recording" => watched.recording.clone().into(),
        "Filming" => watched.filming.into(),
        "SharingScreen" => watched.sharing_screen.into(),
        _ => unreachable!("only {PRIVACY}'s own properties are asked for, not {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_audible_rejects_muted_zero_volume_and_missing_default_sink() {
        let mut sound = Sound::default();
        assert!(!output_audible(&sound), "no default output");

        sound.default_output = Some("alsa_output.speakers".to_owned());
        sound.volume = 0.0;
        assert!(!output_audible(&sound), "zero volume");

        sound.volume = 0.5;
        sound.muted = true;
        assert!(!output_audible(&sound), "muted output");

        sound.muted = false;
        assert!(output_audible(&sound), "unmuted positive volume");
    }

    fn at(ms: u64) -> Instant {
        thread_local!(static START: Instant = Instant::now());
        START.with(|start| *start + Duration::from_millis(ms))
    }

    #[test]
    fn volume_pacer_applies_first_immediately_coalesces_bursts_and_defers_route_saves() {
        let mut pacer = VolumePacer::default();
        assert_eq!(
            pacer.submit(VolumeTarget::Output, 0.50, at(1_000)),
            VolumeAction::ApplyNow {
                value: 0.50,
                save: true,
            }
        );
        // Calls inside VOLUME_PACE coalesce to the latest value.
        assert_eq!(
            pacer.submit(VolumeTarget::Output, 0.55, at(1_008)),
            VolumeAction::Defer(VOLUME_PACE.saturating_sub(Duration::from_millis(8)))
        );
        assert_eq!(
            pacer.submit(VolumeTarget::Output, 0.62, at(1_016)),
            VolumeAction::Defer(VOLUME_PACE.saturating_sub(Duration::from_millis(16)))
        );
        assert_eq!(
            pacer.flush_due(at(1_000) + VOLUME_PACE),
            (vec![(VolumeTarget::Output, 0.62)], None)
        );
        // Follow-up inside ROUTE_SAVE_DELAY applies immediately without repeating route save.
        assert_eq!(
            pacer.submit(
                VolumeTarget::Output,
                0.70,
                at(1_000) + VOLUME_PACE * 2 + Duration::from_millis(10)
            ),
            VolumeAction::ApplyNow {
                value: 0.70,
                save: false,
            }
        );
        // After ROUTE_SAVE_DELAY of quiet, a single write saves immediately again.
        assert_eq!(
            pacer.submit(
                VolumeTarget::Output,
                0.75,
                at(1_000) + VOLUME_PACE * 2 + Duration::from_millis(10) + ROUTE_SAVE_DELAY
            ),
            VolumeAction::ApplyNow {
                value: 0.75,
                save: true,
            }
        );
    }

    #[test]
    fn volume_pacer_flushes_unsaved_route_before_switching_device_or_profile() {
        let mut pacer = VolumePacer::default();
        assert_eq!(
            pacer.submit(VolumeTarget::Output, 0.40, at(1_000)),
            VolumeAction::ApplyNow {
                value: 0.40,
                save: true,
            }
        );
        assert_eq!(
            pacer.submit(
                VolumeTarget::Output,
                0.65,
                at(1_000) + VOLUME_PACE + Duration::from_millis(10)
            ),
            VolumeAction::ApplyNow {
                value: 0.65,
                save: false,
            }
        );
        assert!(pacer.mark_unsaved(VolumeTarget::Output));
        assert!(pacer.drop_output_for_switch());
        assert!(!pacer.drop_output_for_switch());

        assert!(pacer.mark_unsaved(VolumeTarget::Input));
        assert!(pacer.drop_input_for_switch());
        assert!(!pacer.drop_input_for_switch());
    }
}
