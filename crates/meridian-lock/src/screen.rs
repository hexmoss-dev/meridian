//! The lock itself: the face the login screen has too on every monitor,
//! over the wallpaper, frosted, with what is playing and the
//! notifications waiting under the time. Every monitor shares the password, so whichever
//! the compositor gives the keyboard to takes the typing. Where the person
//! has a PIN, mdm keeping it, the lock asks for that first.

use meridian_locale::tr;
use std::{path::PathBuf, rc::Rc, sync::mpsc, time::Duration};

use meridian_config::{Group, Store, groups};
use meridian_dm::pin;
use meridian_face::{Face, Line, Parts, Power, Said};
use meridian_toolkit::{
    Context, Display, KeptPicture, Secret, Sender, Spring, Timer, View, WidgetLook, WidgetMotion,
    canvas::Filter,
    picture,
    style::{Choices, Scheme},
    surface::{Component, Locking, Output, SessionLock, Surface, lock_surface},
};
use zeroize::Zeroizing;

use crate::{
    fingerprint::{self, Reader, Scan},
    media::{self, Media},
    notifications::{self, App, Waiting},
    pam,
};

const SERVICE: &str = "meridian-lock";
const ICONS: &str = "/var/lib/AccountsService/icons";
/// How long a lock waits for the wallpaper to be read before it goes up
/// without it, fading it in once read.
const WALLPAPER_WAIT: Duration = Duration::from_millis(500);
/// The wallpaper, frosted. It is drawn larger than the screen so that its
/// blurred edges, faded to nothing, fall outside.
const FROST: Filter = Filter {
    blur: 48.0,
    brightness: 0.72,
    saturation: 1.3,
};
const WALLPAPER_SCALE: f32 = 1.1;
// Bounds how long standalone meridian-lock waits on exit for a background PIN
// reset so a stalled PAM stack never blocks process shutdown indefinitely.
const PIN_RESET_EXIT_WAIT: Duration = Duration::from_secs(2);

pub struct Handlers {
    /// The compositor has covered every output.
    pub locked: Box<dyn Fn()>,
    /// The lock is gone, or never came about; true when it failed.
    pub ended: Box<dyn Fn(bool)>,
    /// Escape was let go with nothing typed and no menu open.
    pub blank: Box<dyn Fn()>,
}

#[derive(Clone)]
pub enum Message {
    Lock,
    /// Locks without waiting for wallpaper decode, used on sleep preparation.
    LockImmediate,
    /// Pauses or resumes fingerprint reading around system sleep.
    Sleeping(bool),
    /// Ends the lock without a password, for the session manager.
    Unlock,
    LockEvent(Locking),
    /// The wallpaper in this file was read, or could not be.
    Read(PathBuf, bool),
    /// The wallpaper was waited for long enough.
    Raise,
    WallpaperChanged,
    Outputs(Vec<Output>),
    Face(Said),
    /// What PAM made of the password typed for the lock of this count.
    Checked(u32, Rc<pam::Verdict>),
    /// The PIN the person has for the lock of this count: how many digits,
    /// and how many tries are left.
    Pin(u32, u8, u8),
    /// What mdm made of the PIN typed for the lock of this count, none when
    /// it could not be asked.
    PinChecked(u32, Option<pin::Reply>),
    /// Events from the fingerprint reader for the lock of this count.
    Fingers(u32, Fingers),
    Media(media::MediaEvent),
    Waiting(Vec<App>),
    Avatar(Option<PathBuf>),
}

/// Events from the fingerprint reader.
#[derive(Clone)]
pub enum Fingers {
    Ready(Scan),
    Status(String),
    Missed,
    Matched,
    Done,
}

struct Wallpaper {
    path: PathBuf,
    _kept: KeptPicture,
}

pub struct Screen {
    display: Display,
    sender: Sender<Message>,
    handlers: Handlers,
    user: String,
    name: String,
    avatar: Option<PathBuf>,
    outputs: Vec<Output>,
    active: bool,
    lock: Option<SessionLock>,
    locked: bool,
    face: Option<Face>,
    checking: bool,
    pending_submit: bool,
    pin: Option<(u8, u8)>,
    generation: u32,
    reader: Option<Rc<Reader>>,
    finger_tries: FingerprintTries,
    media: Option<Media>,
    waiting: Option<Waiting>,
    apps: Vec<App>,
    wallpaper: Option<Wallpaper>,
    reading: Option<Wallpaper>,
    wallpaper_wait: Option<Timer>,
    blank_on_release: bool,
    sleeping: bool,
    pending_reset: Option<mpsc::Receiver<()>>,
}

impl Screen {
    pub fn new(display: &Display, sender: Sender<Message>, handlers: Handlers) -> Self {
        let user = meridian_desktop::system::user_name();
        let real_name = meridian_desktop::system::real_name();
        let name = if real_name.is_empty() || real_name == "Unknown" {
            user.clone()
        } else {
            real_name
        };
        let outputs = sender.clone();
        display.on_outputs(move |listed| outputs.send(Message::Outputs(listed.to_vec())));
        let caps_lock = sender.clone();
        display.on_caps_lock(move |on| caps_lock.send(Message::Face(Said::CapsLock(on))));
        let screen = Self {
            display: display.clone(),
            outputs: display.outputs(),
            sender,
            handlers,
            user,
            name,
            avatar: None,
            active: false,
            lock: None,
            locked: false,
            face: None,
            checking: false,
            pending_submit: false,
            pin: None,
            generation: 0,
            reader: None,
            finger_tries: FingerprintTries::default(),
            media: None,
            waiting: None,
            apps: Vec::new(),
            wallpaper: None,
            reading: None,
            wallpaper_wait: None,
            blank_on_release: false,
            sleeping: false,
            pending_reset: None,
        };
        screen.follow_wallpaper_settings();
        screen.load_avatar();
        screen
    }

    fn load_avatar(&self) {
        let sender = self.sender.clone();
        let path = PathBuf::from(ICONS).join(&self.user);
        meridian_loop::spawn(async move {
            let avatar = meridian_loop::off_thread(move || path.is_file().then_some(path))
                .await
                .ok()
                .flatten();
            sender.send(Message::Avatar(avatar));
        });
    }

    fn follow_wallpaper_settings(&self) {
        let sender = self.sender.clone();
        let following = meridian_loop::follow(
            &Store::desktop(),
            &[groups::Appearance::NAME, groups::Wallpaper::NAME],
            move |_| {
                sender.send(Message::WallpaperChanged);
            },
        );
        if let Some(following) = following {
            following.keep();
        }
    }

    fn lock(&mut self, immediate: bool) {
        if self.active {
            if immediate && self.lock.is_none() {
                self.raise();
            }
            return;
        }
        self.active = true;
        self.generation = self.generation.wrapping_add(1);
        self.checking = false;
        self.pin = None;
        self.finger_tries.reset();
        let mut face = Face::new(Power::Suspend, &self.display, &self.sender, Message::Face);
        face.name.clone_from(&self.name);
        face.picture.clone_from(&self.avatar);
        self.face = Some(face);
        let (sender, generation) = (self.sender.clone(), self.generation);
        meridian_loop::spawn(async move {
            let state = meridian_loop::off_thread(|| pin::ask(&pin::Request::State)).await;
            match state {
                Ok(Ok(pin::Reply::State {
                    length: Some(length),
                    left,
                })) => sender.send(Message::Pin(generation, length, left)),
                Ok(Err(error)) => tracing::debug!("no PIN to ask for: {error}"),
                _ => {}
            }
        });
        self.media = Some(Media::follow(&self.display, &self.sender, Message::Media));
        self.waiting = Some(Waiting::follow(&self.sender, Message::Waiting));
        // Waits briefly so the wallpaper appears on the first frame instead of the backdrop,
        // unless locking for sleep or the picture is already decoded.
        if self.read_wallpaper() || immediate {
            self.raise();
        } else {
            self.wallpaper_wait = Some(self.sender.after(WALLPAPER_WAIT, Message::Raise));
        }
    }

    fn raise(&mut self) {
        self.wallpaper_wait = None;
        if !self.active || self.lock.is_some() {
            return;
        }
        self.lock = Some(SessionLock::new(
            &self.display,
            &self.sender,
            Message::LockEvent,
        ));
        if !self.sleeping {
            self.start_reader();
        }
    }

    fn start_reader(&mut self) {
        if self.finger_tries.exhausted() {
            return;
        }
        let (sender, generation) = (self.sender.clone(), self.generation);
        let told = move |fingers| sender.send(Message::Fingers(generation, fingers));
        let (ready, said, missed, matched, done) =
            (told.clone(), told.clone(), told.clone(), told.clone(), told);
        self.reader = Some(Reader::start(
            &self.user,
            self.finger_tries.misses,
            fingerprint::Handlers {
                ready: Box::new(move |scan| ready(Fingers::Ready(scan))),
                told: Box::new(move |text| said(Fingers::Status(text.to_owned()))),
                missed: Box::new(move || missed(Fingers::Missed)),
                matched: Box::new(move || matched(Fingers::Matched)),
                done: Box::new(move || done(Fingers::Done)),
            },
        ));
    }

    fn set_sleeping(&mut self, sleeping: bool) {
        if self.sleeping == sleeping {
            return;
        }
        self.sleeping = sleeping;
        if sleeping {
            if let Some(reader) = self.reader.take() {
                reader.stop();
            }
            if let Some(face) = &mut self.face {
                face.hint.clear();
            }
        } else if self.active
            && self.lock.is_some()
            && self.reader.is_none()
            && !self.finger_tries.exhausted()
        {
            self.start_reader();
        }
    }

    fn read_wallpaper(&mut self) -> bool {
        let Some(path) =
            Self::wallpaper_uri().and_then(|uri| meridian_desktop::exec::path_of_uri(&uri))
        else {
            self.wallpaper = None;
            self.reading = None;
            return true;
        };
        if self
            .wallpaper
            .as_ref()
            .is_some_and(|wallpaper| wallpaper.path == path)
        {
            self.reading = None;
            return true;
        }
        if self
            .reading
            .as_ref()
            .is_some_and(|reading| reading.path == path)
        {
            return false;
        }
        let sender = self.sender.clone();
        let read = path.clone();
        self.reading = Some(Wallpaper {
            _kept: self.display.read_picture(&path, move |done| {
                sender.send(Message::Read(read, done));
            }),
            path,
        });
        false
    }

    fn wallpaper_uri() -> Option<String> {
        let store = Store::desktop();
        let wallpaper = store.get::<groups::Wallpaper>();
        if wallpaper.placement == groups::Placement::None {
            return None;
        }
        let dark = store.get::<groups::Appearance>().style == groups::Style::Dark;
        let uri = if dark && !wallpaper.dark_picture.is_empty() {
            wallpaper.dark_picture
        } else {
            wallpaper.picture
        };
        (!uri.is_empty()).then_some(uri)
    }

    fn read(&mut self, path: &PathBuf, done: bool) {
        if self
            .reading
            .as_ref()
            .is_none_or(|reading| reading.path != *path)
        {
            return;
        }
        let reading = self.reading.take();
        if done {
            self.wallpaper = reading;
        } else {
            tracing::warn!(
                "no wallpaper on the lock: {} cannot be read",
                path.display()
            );
        }
        if self.active && self.lock.is_none() {
            self.raise();
        }
    }

    fn unlock(&mut self) {
        meridian_control::tell("on-screen-keyboard off");
        if let Some(lock) = &self.lock {
            lock.unlock();
        }
        self.end(false);
    }

    fn end(&mut self, failed: bool) {
        if !self.active {
            return;
        }
        self.active = false;
        self.locked = false;
        self.checking = false;
        self.pending_submit = false;
        self.lock = None;
        self.face = None;
        self.finger_tries.reset();
        if let Some(reader) = self.reader.take() {
            reader.stop();
        }
        self.media = None;
        self.waiting = None;
        self.apps.clear();
        self.reading = None;
        self.wallpaper_wait = None;
        self.blank_on_release = false;
        (self.handlers.ended)(failed);
    }

    fn told(&mut self, locking: Locking) {
        match locking {
            Locking::Locked => {
                self.locked = true;
                (self.handlers.locked)();
            }
            // Before it held, the compositor refused it; after, the session
            // was unlocked some other way.
            Locking::Finished => self.end(!self.locked),
        }
    }

    fn said(&mut self, said: Said) {
        let Some(face) = &mut self.face else {
            return;
        };
        if matches!(
            said,
            Said::Typed(_) | Said::Erase | Said::Digit(_) | Said::Pad(_)
        ) {
            self.pending_submit = false;
        }
        match face.update(said) {
            Some(Said::Submitted) if face.pin.is_some() => self.submit_pin(),
            Some(Said::Submitted) => self.submit(),
            Some(Said::SwitchEntry) if !self.checking => {
                self.pending_submit = false;
                match switch_pin_target(face.pin, self.pin) {
                    EntrySwitch::Stay => {}
                    EntrySwitch::Password => {
                        face.ask_pin(None);
                        face.line = Line::Hint;
                    }
                    EntrySwitch::Pin(length) => {
                        face.ask_pin(Some(length));
                        face.line = Line::Hint;
                    }
                }
            }
            Some(Said::Escape { pressed: true, .. }) => {
                self.pending_submit = false;
                self.blank_on_release = !self.checking && face.password.is_empty();
                face.password = Secret::default();
            }
            Some(Said::Escape { pressed: false, .. })
                if std::mem::take(&mut self.blank_on_release) =>
            {
                (self.handlers.blank)();
            }
            _ => {}
        }
    }

    fn submit(&mut self) {
        let Some(face) = &mut self.face else {
            return;
        };
        if face.password.is_empty() {
            return;
        }
        if self.checking {
            self.pending_submit = true;
            return;
        }
        self.pending_submit = false;
        let password = Zeroizing::new(std::mem::take(&mut face.password).as_str().to_owned());
        face.hide_keys();
        self.checking = true;
        face.waiting = true;
        face.line = Line::Busy;
        let generation = self.generation;
        let user = self.user.clone();
        let sender = self.sender.clone();
        // The password lets the PIN be tried again after wrong ones.
        let reset = self.pin.is_some_and(|(_, left)| left < pin::TRIES);
        let reset_done = if reset {
            let (done_tx, done_rx) = mpsc::channel();
            self.pending_reset = Some(done_rx);
            Some(done_tx)
        } else {
            None
        };
        meridian_loop::spawn(async move {
            let outcome = meridian_loop::off_thread(move || {
                let verdict = pam::authenticate(SERVICE, &user, &password);
                (verdict, password)
            })
            .await;
            let verdict = match outcome {
                Ok((verdict, password)) => {
                    if verdict.accepted && reset {
                        meridian_loop::spawn_off_thread(move || {
                            let request = pin::Request::Reset { password };
                            if let Err(error) = pin::ask(&request) {
                                tracing::warn!("the PIN's tries are not counted again: {error}");
                            }
                            if let Some(done) = reset_done {
                                let _ = done.send(());
                            }
                        });
                    }
                    verdict
                }
                Err(_) => pam::Verdict {
                    accepted: false,
                    message: None,
                },
            };
            sender.send(Message::Checked(generation, Rc::new(verdict)));
        });
    }

    fn submit_pin(&mut self) {
        let Some(face) = &mut self.face else {
            return;
        };
        if face.password.is_empty() {
            return;
        }
        if self.checking {
            self.pending_submit = true;
            return;
        }
        self.pending_submit = false;
        let typed = Zeroizing::new(std::mem::take(&mut face.password).as_str().to_owned());
        self.checking = true;
        face.waiting = true;
        face.line = Line::Busy;
        let (sender, generation) = (self.sender.clone(), self.generation);
        meridian_loop::spawn(async move {
            let reply =
                meridian_loop::off_thread(move || pin::ask(&pin::Request::Check { pin: typed }))
                    .await
                    .ok()
                    .and_then(|res| {
                        res.inspect_err(|error| {
                            tracing::warn!("the PIN could not be checked: {error}");
                        })
                        .ok()
                    });
            sender.send(Message::PinChecked(generation, reply));
        });
    }

    fn pin_known(&mut self, generation: u32, length: u8, left: u8) {
        if generation != self.generation || !self.active {
            return;
        }
        self.pin = Some((length, left));
        let Some(face) = &mut self.face else {
            return;
        };
        face.pin_offered = left > 0;
        // Not while a password typed already is checked, nor over what is
        // being typed.
        if left > 0 && !self.checking && face.password.is_empty() && face.pin.is_none() {
            face.ask_pin(Some(usize::from(length)));
        }
    }

    fn pin_checked(&mut self, generation: u32, reply: Option<&pin::Reply>) {
        if generation != self.generation || !self.active {
            return;
        }
        if reply == Some(&pin::Reply::Right) {
            self.unlock();
            return;
        }
        self.checking = false;
        let Some(face) = &mut self.face else {
            return;
        };
        face.waiting = false;
        face.refuse();
        match reply {
            Some(&pin::Reply::Wrong { left }) => {
                if let Some((_, known)) = &mut self.pin {
                    *known = left;
                }
                face.line = Line::Status(tr!("wrong-pin-left-try-left", left = u32::from(left)));
                let ready = std::mem::take(&mut self.pending_submit)
                    || face
                        .pin
                        .is_some_and(|len| face.password.as_str().len() == len);
                if ready {
                    self.submit_pin();
                }
            }
            Some(pin::Reply::Spent) => {
                if let Some((_, known)) = &mut self.pin {
                    *known = 0;
                }
                self.pending_submit = false;
                face.pin_offered = false;
                face.ask_pin(None);
                face.line = Line::Status(tr!("too-many-wrong-pins-enter-the"));
            }
            _ => {
                self.pending_submit = false;
                face.pin_offered = false;
                face.ask_pin(None);
                face.line = Line::Status(tr!("the-pin-cannot-be-checked-enter"));
            }
        }
    }

    fn checked(&mut self, generation: u32, verdict: &pam::Verdict) {
        if generation != self.generation || !self.active {
            return;
        }
        if verdict.accepted {
            self.unlock();
            return;
        }
        self.checking = false;
        let submit_queued = if let Some(face) = &mut self.face {
            face.waiting = false;
            face.line = Line::Status(
                verdict
                    .message
                    .clone()
                    .unwrap_or_else(|| tr!("wrong-password")),
            );
            face.refuse();
            std::mem::take(&mut self.pending_submit) && !face.password.is_empty()
        } else {
            self.pending_submit = false;
            false
        };
        if submit_queued {
            if self.face.as_ref().is_some_and(|face| face.pin.is_some()) {
                self.submit_pin();
            } else {
                self.submit();
            }
        }
    }

    fn fingers(&mut self, generation: u32, fingers: Fingers) {
        if generation != self.generation || !self.active {
            return;
        }
        match fingers {
            Fingers::Matched => {
                self.unlock();
                return;
            }
            Fingers::Missed => {
                self.finger_tries.record_miss();
                return;
            }
            _ => {}
        }
        let Some(face) = &mut self.face else {
            return;
        };
        match fingers {
            Fingers::Ready(Scan::Press) => face.hint = tr!("or-touch-the-fingerprint-reader"),
            Fingers::Ready(Scan::Swipe) => face.hint = tr!("or-swipe-a-finger-on-the"),
            Fingers::Status(text) if !self.checking => face.line = Line::Status(text),
            Fingers::Done => face.hint.clear(),
            Fingers::Status(_) | Fingers::Missed | Fingers::Matched => {}
        }
    }

    fn backdrop<M>(&self) -> Option<View<M>> {
        let (shown, opacity) = match (&self.wallpaper, &self.reading) {
            (Some(wallpaper), _) => (wallpaper, 1.0),
            (None, Some(reading)) => (reading, 0.0),
            (None, None) => return None,
        };
        Some(
            picture(&shown.path)
                .filter(FROST)
                .scale(WALLPAPER_SCALE)
                .opacity(opacity)
                .animate(Spring::SLOW),
        )
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Some(done) = self.pending_reset.take() {
            let _ = done.recv_timeout(PIN_RESET_EXIT_WAIT);
        }
    }
}

impl Component for Screen {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Lock => self.lock(false),
            Message::LockImmediate => self.lock(true),
            Message::Sleeping(sleeping) => self.set_sleeping(sleeping),
            Message::Unlock => self.unlock(),
            Message::LockEvent(locking) => self.told(locking),
            Message::Read(path, done) => self.read(&path, done),
            Message::Raise => self.raise(),
            Message::WallpaperChanged => {
                if self.active {
                    self.read_wallpaper();
                }
            }
            Message::Outputs(outputs) => self.outputs = outputs,
            Message::Face(said) => self.said(said),
            Message::Checked(generation, verdict) => self.checked(generation, &verdict),
            Message::Pin(generation, length, left) => self.pin_known(generation, length, left),
            Message::PinChecked(generation, reply) => self.pin_checked(generation, reply.as_ref()),
            Message::Fingers(generation, fingers) => self.fingers(generation, fingers),
            Message::Media(told) => {
                if let Some(media) = &mut self.media {
                    media.update(told);
                }
            }
            Message::Waiting(apps) => self.apps = apps,
            Message::Avatar(avatar) => {
                self.avatar.clone_from(&avatar);
                if let Some(face) = &mut self.face {
                    face.picture = avatar;
                }
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        let (Some(lock), Some(face)) = (&self.lock, &self.face) else {
            return Vec::new();
        };
        self.outputs
            .iter()
            .map(|output| {
                let cards = (self.media.as_ref())
                    .and_then(|media| media.card(Message::Media))
                    .into_iter()
                    .chain(notifications::card_of(&self.apps))
                    .collect();
                let parts = Parts {
                    backdrop: self.backdrop(),
                    cards,
                    ..Parts::default()
                };
                lock_surface(lock, &output.name, face.view(output, Message::Face, parts))
            })
            .collect()
    }

    fn choices(&self, session: Choices) -> Choices {
        Choices {
            scheme: Scheme::Dark,
            ..session.for_shell()
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct FingerprintTries {
    misses: u32,
}

impl FingerprintTries {
    fn record_miss(&mut self) {
        self.misses = self.misses.saturating_add(1).min(fingerprint::TRIES);
    }

    fn exhausted(self) -> bool {
        self.misses >= fingerprint::TRIES
    }

    fn reset(&mut self) {
        self.misses = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntrySwitch {
    Stay,
    Password,
    Pin(usize),
}

fn switch_pin_target(active_pin: Option<usize>, pin: Option<(u8, u8)>) -> EntrySwitch {
    match active_pin {
        Some(_) => EntrySwitch::Password,
        None => pin
            .filter(|&(_, left)| left > 0)
            .map_or(EntrySwitch::Stay, |(length, _)| {
                EntrySwitch::Pin(usize::from(length))
            }),
    }
}

#[cfg(test)]
mod tests;
