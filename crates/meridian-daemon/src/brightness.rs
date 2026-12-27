//! `org.hexmoss.meridian.Brightness`: the brightness of every display, from 0 to 1,
//! for the top bar, the brightness keys and `meridian output brightness`. A
//! built-in display's backlight is read from sysfs and set through logind,
//! which lets the session's user set it; displays plugged in by cable are
//! set over DDC/CI, when the display settings allow; one in HDR with
//! neither is dimmed in the picture by the compositor. While a stream shows
//! the session on a device of its own, the display made for it is the only
//! one, as the others are dark, and its brightness is the device's screen's.
//! What changes, here or by the firmware's own keys, is announced by
//! `PropertiesChanged`.
//!
//! A display plugged in by cable tells nobody when its brightness moves, and
//! many keep one for HDR and another for SDR. So it is asked again before a
//! step, which is why steps are asked of the daemon and not worked out by
//! its callers, and after HDR is switched on it.

mod backlight;
mod bus;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use meridian_config::{Group, Store, groups::Displays};
use meridian_loop::{
    Source,
    bus::{Answer, Calls, Outbox},
};
use zbus::{Connection, fdo, zvariant::Value};

use self::{
    backlight::{Backlight, devices, number, sysfs, watch},
    bus::{INTERFACE, PATH, ReportedState, Served, no_display},
};
use crate::{
    ddc::{self, Found},
    external::External,
    picture::Picture,
    streamed::Streamed,
};

const SCAN_INTERVAL: Duration = Duration::from_secs(3);
/// How many looks a display plugged in is asked at before it is taken to
/// have no brightness to set.
const PROBES: u32 = 3;
/// How long a display taken to have none is left before it is asked again:
/// one asleep as the session starts, or whose devices come or are opened to
/// the user later, answers then.
const ASK_AGAIN: Duration = Duration::from_mins(1);
/// How many looks a display HDR was switched on is asked at, at most, for
/// a level it says twice running: it may answer late or with the mode's
/// old level while it switches.
const SWITCH_LOOKS: u32 = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Rules {
    same: bool,
    lowest: f64,
}

impl Rules {
    fn clamped(self, level: f64) -> f64 {
        level.clamp(self.lowest.clamp(0.0, 1.0), 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target<'a> {
    Main,
    All,
    Named(&'a str),
}

fn plan<'a>(
    names: &[&'a str],
    target: Target<'_>,
    level: f64,
    rules: Rules,
) -> Option<(Vec<&'a str>, f64)> {
    let level = rules.clamped(level);
    let displays = match target {
        Target::Named(name) => {
            let found = *names.iter().find(|known| **known == name)?;
            if rules.same {
                names.to_vec()
            } else {
                vec![found]
            }
        }
        Target::All => names.to_vec(),
        Target::Main if rules.same => names.to_vec(),
        Target::Main => names.first().copied().into_iter().collect(),
    };
    Some((displays, level))
}

#[derive(Default)]
struct Switched {
    looks: u32,
    told: Option<f64>,
}

impl Switched {
    fn looked(&mut self, level: Option<f64>) -> (bool, bool) {
        self.looks += 1;
        let held = level.is_some() && level == self.told;
        let moved = level.is_some() && !held;
        if level.is_some() {
            self.told = level;
        }
        (moved, held || self.looks >= SWITCH_LOOKS)
    }
}

pub struct Brightness {
    _shared: Rc<Shared>,
}

#[derive(Default)]
struct BacklightQueue {
    busy: Cell<bool>,
    pending: Cell<Option<(u32, f64)>>,
}

impl BacklightQueue {
    fn is_busy(&self) -> bool {
        self.busy.get()
    }

    fn submit(&self, value: u32, level: f64) -> Option<u32> {
        if self.busy.get() {
            self.pending.set(Some((value, level)));
            None
        } else {
            self.busy.set(true);
            Some(value)
        }
    }

    fn next_or_finish(&self) -> Option<u32> {
        if let Some((value, _)) = self.pending.take() {
            Some(value)
        } else {
            self.busy.set(false);
            None
        }
    }
}

fn submit_backlight_write<F, Fut>(
    queue: &Rc<BacklightQueue>,
    value: u32,
    level: f64,
    write: F,
    on_settled: impl FnOnce() + 'static,
) where
    F: Fn(u32) -> Fut + 'static,
    Fut: std::future::Future<Output = ()> + 'static,
{
    let Some(initial) = queue.submit(value, level) else {
        return;
    };
    let queue = Rc::clone(queue);
    meridian_loop::spawn(async move {
        let mut current = initial;
        loop {
            write(current).await;
            if let Some(next) = queue.next_or_finish() {
                current = next;
            } else {
                on_settled();
                return;
            }
        }
    });
}

struct Shared {
    outbox: Outbox,
    told: Arc<Mutex<ReportedState>>,
    system: Option<Connection>,
    sysfs: PathBuf,
    backlight: Option<Backlight>,
    value: Cell<u32>,
    /// The value the backlight was last set to and the level asked for,
    /// which that value rounds and is told as while the backlight stays
    /// there, so that a level is told back as it was asked for.
    set_to: Cell<Option<(u32, f64)>>,
    backlight_queue: Rc<BacklightQueue>,
    /// How many times the main display's brightness was set otherwise than
    /// by the light, and the level last set so.
    set_by_hand: Cell<(u32, f64)>,
    watch: RefCell<Option<Source>>,
    displays: RefCell<Displays>,
    following: RefCell<Option<Source>>,
    externals: RefCell<Vec<Rc<External>>>,
    plugged: RefCell<Vec<Found>>,
    misses: RefCell<HashMap<String, u32>>,
    given_up: RefCell<HashMap<String, Instant>>,
    scan: RefCell<Option<Source>>,
    picture: RefCell<Option<Rc<Picture>>>,
    in_hdr: RefCell<Option<Vec<String>>>,
    switched: RefCell<HashMap<String, Switched>>,
    streamed: RefCell<Option<Rc<Streamed>>>,
}

impl Brightness {
    /// Serves the brightness on `session`, setting the backlight through
    /// logind on `system`.
    pub async fn serve(session: &Connection, system: Option<&Connection>) -> zbus::Result<Self> {
        let sysfs = sysfs();
        let backlight = Backlight::find(&sysfs);
        let value = backlight
            .as_ref()
            .and_then(|backlight| number(&backlight.actual(&sysfs)))
            .unwrap_or(0);
        let shared = Rc::new(Shared {
            outbox: Outbox::new(session),
            told: Arc::default(),
            system: system.cloned(),
            sysfs,
            backlight,
            value: Cell::new(value),
            set_to: Cell::default(),
            backlight_queue: Rc::default(),
            set_by_hand: Cell::default(),
            watch: RefCell::default(),
            displays: RefCell::new(Store::desktop().get::<Displays>()),
            following: RefCell::default(),
            externals: RefCell::default(),
            plugged: RefCell::default(),
            misses: RefCell::default(),
            given_up: RefCell::default(),
            scan: RefCell::default(),
            picture: RefCell::default(),
            in_hdr: RefCell::default(),
            switched: RefCell::default(),
            streamed: RefCell::default(),
        });
        let streaming = Rc::downgrade(&shared);
        shared
            .streamed
            .replace(Some(Streamed::follow(session, move || {
                if let Some(shared) = streaming.upgrade() {
                    shared.announce();
                }
            })));
        shared.watch.replace(watch(&shared));
        shared.follow_settings();
        shared.publish();
        session
            .object_server()
            .at(
                PATH,
                Served::new(
                    Calls::serve(Rc::downgrade(&shared)),
                    Arc::clone(&shared.told),
                ),
            )
            .await?;
        Ok(Self { _shared: shared })
    }
}

impl Shared {
    fn rules(&self) -> Rules {
        let displays = self.displays.borrow();
        Rules {
            same: displays.same_brightness,
            lowest: displays.lowest_brightness,
        }
    }

    fn left_alone(&self, connector: &str) -> bool {
        self.displays
            .borrow()
            .brightness_off
            .iter()
            .any(|off| off == connector)
    }

    fn backlight(&self) -> Option<&Backlight> {
        self.backlight
            .as_ref()
            .filter(|backlight| !self.left_alone(&backlight.connector))
    }

    fn backlight_level(&self, backlight: &Backlight) -> f64 {
        let value = self.value.get();
        match self.set_to.get() {
            Some((set, level)) if set == value => level,
            _ => f64::from(value) / f64::from(backlight.max),
        }
    }

    fn displays(&self) -> Vec<(String, f64, bool)> {
        let streamed = self
            .streamed
            .borrow()
            .as_ref()
            .and_then(|streamed| streamed.shown());
        if let Some((name, level)) = streamed {
            return vec![(name, level, false)];
        }
        let mut displays: Vec<(String, f64, bool)> = self
            .backlight()
            .map(|backlight| {
                (
                    backlight.connector.clone(),
                    self.backlight_level(backlight),
                    false,
                )
            })
            .into_iter()
            .chain(
                self.externals
                    .borrow()
                    .iter()
                    .map(|external| (external.connector.clone(), external.level(), true)),
            )
            .collect();
        for (name, level) in self.pictured() {
            if !displays.iter().any(|(listed, _, _)| *listed == name) {
                displays.push((name, level, true));
            }
        }
        displays
    }

    fn pictured(&self) -> Vec<(String, f64)> {
        let Some(picture) = self.picture.borrow().clone() else {
            return Vec::new();
        };
        let plugged = self.plugged.borrow();
        let given_up = self.given_up.borrow();
        picture
            .displays()
            .into_iter()
            .filter(|(name, _)| {
                let probing = plugged.iter().any(|found| found.connector == *name)
                    && !given_up.contains_key(name);
                !probing && !self.left_alone(name)
            })
            .collect()
    }

    fn follow_picture(self: &Rc<Self>) {
        if self
            .picture
            .borrow()
            .as_ref()
            .is_some_and(|picture| !picture.lost())
        {
            return;
        }
        let shared = Rc::downgrade(self);
        let picture = Picture::connect(move || {
            if let Some(shared) = shared.upgrade() {
                shared.note_hdr_switches();
                shared.scan_once();
                shared.announce();
            }
        });
        self.in_hdr.take();
        self.picture.replace(picture);
    }

    /// Marks the displays plugged in by cable whose HDR was switched since
    /// the last time told, for their level to be asked again. Nothing is
    /// written to them: each mode's level stays the display's own.
    fn note_hdr_switches(&self) {
        let now = self
            .picture
            .borrow()
            .as_ref()
            .filter(|picture| !picture.lost())
            .map(|picture| picture.in_hdr());
        let before = self.in_hdr.replace(now.clone());
        let (Some(now), Some(before)) = (now, before) else {
            return;
        };
        let externals = self.externals.borrow();
        for external in externals.iter() {
            let name = &external.connector;
            if now.contains(name) != before.contains(name) {
                external.switched();
                self.switched
                    .borrow_mut()
                    .insert(name.clone(), Switched::default());
            }
        }
    }

    fn ask_switched(self: &Rc<Self>) {
        let externals = self.externals.borrow().clone();
        self.switched
            .borrow_mut()
            .retain(|name, _| externals.iter().any(|external| external.connector == *name));
        let names: Vec<String> = self.switched.borrow().keys().cloned().collect();
        for name in names {
            let Some(external) = externals.iter().find(|external| external.connector == name)
            else {
                continue;
            };
            let asked = Rc::clone(external);
            let shared = Rc::downgrade(self);
            external.ask(move |answered| {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let (moved, done) = {
                    let mut switched = shared.switched.borrow_mut();
                    // Set meanwhile, it is what it was set to.
                    let Some(state) = switched.get_mut(&name) else {
                        return;
                    };
                    let (moved, done) = state.looked(answered.then(|| asked.level()));
                    if done {
                        switched.remove(&name);
                    }
                    (moved, done)
                };
                if done {
                    shared.sync_scan_timer();
                }
                if moved {
                    shared.announce();
                }
            });
        }
    }

    /// Where a step on `name` goes from: the level last asked of the
    /// backlight while logind has not answered, so that steps add up, else
    /// what it has.
    fn stepped_from(&self, name: &str) -> f64 {
        if self.backlight_queue.is_busy()
            && self
                .backlight()
                .is_some_and(|backlight| backlight.connector == name)
            && let Some((_, level)) = self.set_to.get()
        {
            return level;
        }
        self.displays()
            .iter()
            .find(|(listed, _, _)| listed == name)
            .map_or(0.0, |(_, level, _)| *level)
    }

    fn step(self: &Rc<Self>, display: Option<String>, step: f64, answer: Answer<fdo::Result<f64>>) {
        if !self.backlight_queue.is_busy() {
            self.refresh();
        }
        let displays = self.displays();
        let name = match &display {
            Some(name) if !displays.iter().any(|(listed, _, _)| listed == name) => {
                answer.give(Err(no_display(name)));
                return;
            }
            Some(name) => name.clone(),
            None => {
                let Some((main, _, _)) = displays.first() else {
                    answer.give(Ok(0.0));
                    return;
                };
                main.clone()
            }
        };
        let external = self
            .externals
            .borrow()
            .iter()
            .find(|external| external.connector == name)
            .cloned();
        let shared = Rc::clone(self);
        let apply = move || {
            let level = shared.rules().clamped(shared.stepped_from(&name) + step);
            let target = if display.is_some() {
                Target::Named(&name)
            } else {
                Target::Main
            };
            answer.give(if shared.set(target, level, true) {
                Ok(level)
            } else {
                Err(no_display(&name))
            });
        };
        match external {
            Some(external) => external.before_step(apply),
            None => apply(),
        }
    }

    fn main_level(&self) -> f64 {
        self.displays().first().map_or(0.0, |(_, level, _)| *level)
    }

    fn set(self: &Rc<Self>, target: Target<'_>, level: f64, by_hand: bool) -> bool {
        let displays = self.displays();
        let names: Vec<&str> = displays.iter().map(|(name, _, _)| name.as_str()).collect();
        let Some((chosen, level)) = plan(&names, target, level, self.rules()) else {
            return false;
        };
        if by_hand && names.first().is_some_and(|main| chosen.contains(main)) {
            self.tell_set_by_hand(level);
        }
        let externals = self.externals.borrow().clone();
        let built_in = self
            .backlight()
            .map(|backlight| backlight.connector.as_str());
        let streamed = self.streamed.borrow().clone();
        let mut told_later = false;
        for name in chosen {
            if streamed
                .as_ref()
                .is_some_and(|streamed| streamed.set(name, level))
            {
                continue;
            }
            if let Some(external) = externals.iter().find(|external| external.connector == name) {
                self.switched.borrow_mut().remove(name);
                external.set(level);
            } else if built_in == Some(name) {
                self.set_backlight(level);
                told_later = true;
            } else if let Some(picture) = self.picture.borrow().as_ref() {
                picture.set(name, level);
            }
        }
        if !told_later {
            self.announce();
        }
        true
    }

    fn set_backlight(self: &Rc<Self>, level: f64) {
        let Some(backlight) = self.backlight() else {
            return;
        };
        // Never quite off, which would leave the display black.
        let value = (level * f64::from(backlight.max))
            .round()
            .clamp(1.0, f64::from(backlight.max)) as u32;
        self.set_to.set(Some((value, level)));
        let name = backlight.name.clone();
        let system = self.system.clone();
        let shared = Rc::downgrade(self);
        submit_backlight_write(
            &self.backlight_queue,
            value,
            level,
            move |target| {
                let name = name.clone();
                let system = system.clone();
                async move {
                    let reply = match system {
                        Some(system) => system
                            .call_method(
                                Some("org.freedesktop.login1"),
                                "/org/freedesktop/login1/session/auto",
                                Some("org.freedesktop.login1.Session"),
                                "SetBrightness",
                                &("backlight", name.as_str(), target),
                            )
                            .await
                            .map(drop),
                        None => Err(zbus::Error::Failure("no system bus".to_owned())),
                    };
                    if let Err(error) = reply {
                        tracing::warn!("logind did not set the brightness: {error}");
                    }
                }
            },
            move || {
                // Told even when the backlight did not move, as a level that
                // rounds to the same value or was refused: whoever set it, and
                // the displays set along with it, hear how it went.
                if let Some(shared) = shared.upgrade()
                    && !shared.refresh()
                {
                    shared.announce();
                }
            },
        );
    }

    fn refresh(self: &Rc<Self>) -> bool {
        let Some(value) = self
            .backlight
            .as_ref()
            .and_then(|backlight| backlight.lit_actual(&self.sysfs))
        else {
            return false;
        };
        if self.value.replace(value) == value {
            return false;
        }
        if self.rules().same
            && let Some(backlight) = self.backlight()
        {
            // The firmware's own keys move the others along too.
            let level = self.backlight_level(backlight);
            for external in self.externals.borrow().iter() {
                external.set(level);
            }
            if let Some(picture) = self.picture.borrow().as_ref() {
                for (name, _) in self.pictured() {
                    picture.set(&name, level);
                }
            }
        }
        self.announce();
        true
    }

    fn tell_set_by_hand(&self, level: f64) {
        let set = (self.set_by_hand.get().0.wrapping_add(1), level);
        self.set_by_hand.set(set);
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_by_hand = set;
        let changed = HashMap::from([("SetByHand", Value::from(set))]);
        self.outbox.properties_changed(PATH, INTERFACE, &changed);
    }

    fn publish(&self) -> Vec<(String, f64, bool)> {
        let displays = self.displays();
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.available = !displays.is_empty();
        told.brightness = displays.first().map_or(0.0, |(_, level, _)| *level);
        told.displays.clone_from(&displays);
        displays
    }

    fn announce(&self) {
        let displays = self.publish();
        let changed = HashMap::from([
            ("Available", Value::from(!displays.is_empty())),
            (
                "Brightness",
                Value::from(displays.first().map_or(0.0, |(_, level, _)| *level)),
            ),
            ("Displays", Value::from(displays)),
        ]);
        self.outbox.properties_changed(PATH, INTERFACE, &changed);
    }

    fn follow_settings(self: &Rc<Self>) {
        let shared = Rc::downgrade(self);
        self.following.replace(meridian_loop::follow(
            &meridian_config::Store::desktop(),
            &[Displays::NAME],
            move |_| {
                if let Some(shared) = shared.upgrade() {
                    shared.reread();
                }
            },
        ));
        self.start_scanning();
    }

    fn reread(self: &Rc<Self>) {
        let displays = Store::desktop().get::<Displays>();
        let old = self.displays.replace(displays.clone());
        if old.external_brightness != displays.external_brightness
            || old.brightness_off != displays.brightness_off
        {
            self.start_scanning();
            self.announce();
        }
        if displays.same_brightness && !old.same_brightness {
            self.set(Target::All, self.main_level(), false);
        }
    }

    fn missed(self: &Rc<Self>, connector: &str, error: &io::Error) {
        let misses = {
            let mut misses = self.misses.borrow_mut();
            let count = misses.entry(connector.to_owned()).or_default();
            *count += 1;
            *count
        };
        let lasting = matches!(
            error.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound
        );
        if misses < PROBES && !lasting {
            self.plugged
                .borrow_mut()
                .retain(|found| found.connector != connector);
            self.sync_scan_timer();
            return;
        }
        self.misses.borrow_mut().remove(connector);
        let again = self
            .given_up
            .borrow_mut()
            .insert(connector.to_owned(), Instant::now())
            .is_some();
        self.sync_scan_timer();
        if again {
            tracing::debug!("still no brightness for {connector}: {error}");
            return;
        }
        let hint = if error.kind() == io::ErrorKind::PermissionDenied {
            "; the session's user needs access to the display's I²C devices"
        } else {
            ""
        };
        tracing::warn!("no brightness for {connector} over DDC/CI: {error}{hint}");
    }

    /// Looks for displays plugged in by cable and arms a follow-up timer only
    /// while probes, HDR queries, retries, or compositor reconnection need one.
    fn start_scanning(self: &Rc<Self>) {
        self.scan.take();
        self.plugged.borrow_mut().clear();
        self.misses.borrow_mut().clear();
        self.given_up.borrow_mut().clear();
        self.switched.borrow_mut().clear();
        self.in_hdr.take();
        self.externals.take();
        if !self.displays.borrow().external_brightness {
            self.picture.take();
            return;
        }
        self.scan_once();
    }

    fn sync_scan_timer(self: &Rc<Self>) {
        if !self.displays.borrow().external_brightness {
            self.scan.take();
            return;
        }
        let picture_connected = self
            .picture
            .borrow()
            .as_ref()
            .is_some_and(|picture| !picture.lost());
        let pending_probes = !self.misses.borrow().is_empty();
        let switched_active = !self.switched.borrow().is_empty();
        let delay = next_scan_delay(
            picture_connected,
            pending_probes,
            switched_active,
            &self.given_up.borrow(),
            Instant::now(),
        );
        self.scan.replace(delay.map(|delay| {
            let shared = Rc::downgrade(self);
            meridian_loop::after(delay, move || {
                if let Some(shared) = shared.upgrade() {
                    shared.scan.take();
                    shared.scan_once();
                }
            })
        }));
    }

    fn scan_once(self: &Rc<Self>) {
        self.follow_picture();
        self.ask_switched();
        let now = Instant::now();
        for connector in due(&self.given_up.borrow(), now) {
            self.misses.borrow_mut().remove(&connector);
            self.plugged
                .borrow_mut()
                .retain(|found| found.connector != connector);
            self.given_up.borrow_mut().insert(connector, now);
        }
        self.probe_plugged();
        self.sync_scan_timer();
    }

    fn probe_plugged(self: &Rc<Self>) {
        let found: Vec<Found> = ddc::find(&self.sysfs.join("class/drm"), &devices())
            .into_iter()
            .filter(|found| !self.left_alone(&found.connector))
            .collect();
        if *self.plugged.borrow() == found {
            return;
        }
        self.misses
            .borrow_mut()
            .retain(|connector, _| found.iter().any(|found| found.connector == *connector));
        self.given_up
            .borrow_mut()
            .retain(|connector, _| found.iter().any(|found| found.connector == *connector));
        let new: Vec<Found> = found
            .iter()
            .filter(|found| !self.plugged.borrow().contains(found))
            .cloned()
            .collect();
        let before = self.externals.borrow().len();
        self.externals.borrow_mut().retain(|external| {
            found
                .iter()
                .any(|found| found.connector == external.connector)
        });
        if self.externals.borrow().len() != before {
            self.announce();
        }
        self.plugged.replace(found);
        for found in new {
            let shared = Rc::downgrade(self);
            meridian_loop::spawn(async move {
                let connector = found.connector.clone();
                let probed = External::probe(found).await;
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let external = match probed {
                    Ok(external) => {
                        shared.misses.borrow_mut().remove(&connector);
                        shared.given_up.borrow_mut().remove(&connector);
                        shared.sync_scan_timer();
                        external
                    }
                    Err(error) => {
                        shared.missed(&connector, &error);
                        return;
                    }
                };
                let still = shared
                    .plugged
                    .borrow()
                    .iter()
                    .any(|found| found.connector == connector);
                let known = shared
                    .externals
                    .borrow()
                    .iter()
                    .any(|external| external.connector == connector);
                if !still || known {
                    return;
                }
                let external = Rc::new(external);
                {
                    let mut externals = shared.externals.borrow_mut();
                    externals.push(Rc::clone(&external));
                    externals.sort_by(|a, b| a.connector.cmp(&b.connector));
                }
                if shared.rules().same && shared.backlight().is_some() {
                    external.set(shared.main_level());
                }
                shared.announce();
            });
        }
    }
}

fn due(given_up: &HashMap<String, Instant>, now: Instant) -> Vec<String> {
    given_up
        .iter()
        .filter(|&(_, &at)| now.duration_since(at) >= ASK_AGAIN)
        .map(|(connector, _)| connector.clone())
        .collect()
}

fn next_scan_delay(
    picture_connected: bool,
    pending_probes: bool,
    switched_active: bool,
    given_up: &HashMap<String, Instant>,
    now: Instant,
) -> Option<Duration> {
    if !picture_connected || pending_probes || switched_active {
        return Some(SCAN_INTERVAL);
    }
    given_up
        .values()
        .map(|&at| ASK_AGAIN.saturating_sub(now.saturating_duration_since(at)))
        .min()
}

#[cfg(test)]
mod tests;
