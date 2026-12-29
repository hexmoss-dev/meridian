//! `org.hexmoss.meridian.Audio`: the sound outputs and inputs, the default ones'
//! volumes, and the apps playing sound with theirs, for the top bar, the
//! volume keys and Settings; and the desktop's sounds, played as asked.
//! How loud both are, told in `Levels` every moment to those who asked.
//! `org.hexmoss.meridian.Privacy`: which apps record sound, and whether a camera
//! films or the screen is shared, for the top bar to show. What changes is announced by `PropertiesChanged`.

mod bus;
mod pacer;

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use meridian_loop::{
    Source, Task,
    bus::{self as loop_bus, Calls, Outbox},
};
use pipewire::{context::ContextRc, loop_::LoopRc, loop_::Timeout};
use zbus::{Connection, Variant};

#[cfg(test)]
use self::pacer::{ROUTE_SAVE_DELAY, VOLUME_PACE, VolumeAction, VolumeTarget};
use self::{
    bus::{
        INTERFACE, PATH, PRIVACY, PRIVACY_PATH, PRIVACY_PROPERTY_NAMES, PROPERTY_NAMES,
        PrivacyServed, Served, privacy_value_of, value_of,
    },
    pacer::VolumePacer,
};

use crate::{
    call_focus::{CallFocus, FocusEffects},
    levels::Meters,
    mixer::{CallSnapshot, Mixer, POSITIONS, Sound, Watched},
    sounds::{self, Sounds},
};

const LEVELS_EVERY: Duration = Duration::from_millis(50);
/// Caps simultaneous `Levels` D-Bus watchers so clients cannot accumulate
/// unbounded disconnect match rules and tasks.
const MAX_LEVEL_WATCHERS: usize = 16;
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

    fn may_watch(&self, sender: &str) -> bool {
        self.watchers.contains_key(sender) || self.watchers.len() < MAX_LEVEL_WATCHERS
    }
}

/// The objects on the bus, and PipeWire behind them.
pub struct Audio {
    _shared: Rc<Shared>,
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
                Served::new(
                    Calls::serve(Rc::downgrade(&shared)),
                    Arc::clone(&shared.told_state),
                ),
            )
            .await?;
        server
            .at(
                PRIVACY_PATH,
                PrivacyServed::new(Arc::clone(&shared.told_watched)),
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

    fn watch_levels(self: &Rc<Self>, sender: String) -> zbus::fdo::Result<()> {
        {
            let levels = self.levels.borrow();
            if levels.watchers.contains_key(&sender) {
                return Ok(());
            }
            if !levels.may_watch(&sender) {
                return Err(zbus::fdo::Error::LimitsExceeded(format!(
                    "at most {MAX_LEVEL_WATCHERS} level watchers may be active"
                )));
            }
        }
        let weak = Rc::downgrade(self);
        let name = sender.clone();
        let watcher = loop_bus::when_gone(&self.connection, sender.clone(), move || {
            if let Some(shared) = weak.upgrade() {
                shared.unwatch_levels(&name);
            }
        });
        self.levels.borrow_mut().watchers.insert(sender, watcher);
        self.start_meters();
        Ok(())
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
                Variant::from(effects.suppress_avrcp_play),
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
        values: impl Fn(&'static str) -> (Variant<'static>, Variant<'static>),
    ) {
        let changed: HashMap<&str, Variant<'static>> = names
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
    let apps_shared = Rc::downgrade(shared);
    meridian_loop::spawn(async move {
        let Ok(entries) = meridian_loop::off_thread(meridian_desktop::apps::all).await else {
            return;
        };
        let Some(shared) = apps_shared.upgrade() else {
            return;
        };
        shared
            .call_focus
            .borrow_mut()
            .set_browser_apps(crate::call_focus::browser_apps_in(&entries));
        if let Some(players) = shared.players.borrow().as_ref() {
            players.set_apps(entries);
        }
    });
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

fn output_audible(sound: &Sound) -> bool {
    sound.default_output.is_some() && !sound.muted && sound.volume > 0.0
}

#[cfg(test)]
mod tests;
