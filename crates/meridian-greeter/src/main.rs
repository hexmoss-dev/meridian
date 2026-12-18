//! meridian-greeter, the login screen: the lock screen's face on every
//! monitor, run by mdm in a compositor of its own. Whoever is picked logs in through mdm, which
//! asks for what PAM wants, and once in, their session starts in the
//! desktop picked. The login screen ends once the session is in front, and
//! mdm starts it again for the next login.

mod keys;

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    os::unix::net::UnixStream,
    path::PathBuf,
    pin::pin,
    process::ExitCode,
    rc::Rc,
    task::{Poll, Waker},
};

use async_io::Async;
use futures_util::{AsyncBufReadExt, AsyncWriteExt as _, StreamExt as _};
use meridian_dm::protocol::{self, Reply, Request, Session, User};
use meridian_face::{
    Face, Line, Parts, Power, Said,
    look::{menu, menu_row},
};
use meridian_loop::bus;
use meridian_services::login1;
use meridian_toolkit::{
    Align, Context, Display, Secret, Sender, View, Widget, WidgetInput, WidgetLayout, avatar,
    label, row,
    style::Choices,
    surface::{
        Component, Locking, Output, Running, SessionLock, Surface, WidgetMaterial, lock_surface,
    },
};
use zeroize::Zeroizing;

const DM: &str = "the display manager";
const DEFAULT_SESSION: &str = "meridian";
const PEOPLE_WIDTH: f32 = 280.0;
const PERSON_AVATAR: f32 = 48.0;

async fn follow_front(sender: Sender<Message>) {
    let bus = match bus::system().await {
        Ok(bus) => bus,
        Err(error) => {
            tracing::warn!("no system bus to hear if the login screen is in front on: {error}");
            return;
        }
    };
    let path = match login1::session_path(&bus).await {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!("logind has no session for the login screen: {error}");
            return;
        }
    };
    let mut changes = match login1::watch_active(&bus, path.as_str()).await {
        Ok(changes) => pin!(changes),
        Err(error) => {
            tracing::warn!("cannot hear if the login screen is in front: {error}");
            return;
        }
    };
    while let Some(active) = changes.next().await {
        sender.send(Message::Front(active));
    }
}

/// Runs the login screen until a session starts from it; failure when mdm
/// cannot be reached or the compositor refuses the lock.
fn main() -> ExitCode {
    meridian_malloc::share_arenas();
    meridian_log::init();
    // The password typed is held here on its way to mdm.
    meridian_keyring::sys::harden();
    let mut running = match meridian_loop::Loop::new() {
        Ok(running) => running,
        Err(error) => {
            tracing::error!("cannot run the login screen's loop: {error}");
            return ExitCode::FAILURE;
        }
    };
    let failed = Rc::new(Cell::new(true));
    match start(&failed) {
        Ok(greeter) => {
            if let Err(error) = running.run() {
                tracing::error!("the login screen's loop stopped: {error}");
            }
            drop(greeter);
        }
        Err(error) => tracing::error!("{error}"),
    }
    if failed.get() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[derive(Debug, thiserror::Error)]
enum StartError {
    #[error("{} is not set", protocol::SOCKET_VARIABLE)]
    NoSocket,
    #[error("cannot reach {DM} at {path}: {source}")]
    Unreachable {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot show the login screen: {0}")]
    Display(#[from] meridian_toolkit::Error),
}

fn start(failed: &Rc<Cell<bool>>) -> Result<Running<Greeter>, StartError> {
    let path = std::env::var(protocol::SOCKET_VARIABLE).map_err(|_| StartError::NoSocket)?;
    let reached = UnixStream::connect(&path).and_then(|connection| {
        Ok((
            Async::new(connection.try_clone()?)?,
            Async::new(connection)?,
        ))
    });
    let (output, input) = reached.map_err(|source| StartError::Unreachable { path, source })?;
    let display = Display::connect()?;
    display.on_lost(meridian_loop::quit);
    let app = Running::new(&display, |sender| {
        Greeter::new(
            &display,
            &sender,
            SocketWriter::new(output),
            Ending {
                failed: Rc::clone(failed),
            },
        )
    });
    listen(input, &app.sender());
    Ok(app)
}

struct SocketWriter {
    queue: Rc<RefCell<VecDeque<Zeroizing<Vec<u8>>>>>,
    wake: Rc<Cell<Option<Waker>>>,
    closed: Rc<Cell<bool>>,
    _task: meridian_loop::Task,
}

impl SocketWriter {
    fn new(mut output: Async<UnixStream>) -> Self {
        let queue = Rc::new(RefCell::new(VecDeque::<Zeroizing<Vec<u8>>>::new()));
        let wake = Rc::new(Cell::new(None::<Waker>));
        let closed = Rc::new(Cell::new(false));
        let task_queue = Rc::clone(&queue);
        let task_wake = Rc::clone(&wake);
        let task_closed = Rc::clone(&closed);
        let task = meridian_loop::Task::start(async move {
            loop {
                let next = std::future::poll_fn(|cx| {
                    if let Some(chunk) = task_queue.borrow_mut().pop_front() {
                        Poll::Ready(Some(chunk))
                    } else if task_closed.get() {
                        Poll::Ready(None)
                    } else {
                        task_wake.set(Some(cx.waker().clone()));
                        Poll::Pending
                    }
                })
                .await;
                let Some(chunk) = next else {
                    return;
                };
                if let Err(error) = output.write_all(&chunk).await {
                    tracing::error!("cannot reach {DM}: {error}");
                    task_closed.set(true);
                    task_queue.borrow_mut().clear();
                    return;
                }
            }
        });
        Self {
            queue,
            wake,
            closed,
            _task: task,
        }
    }

    fn send(&self, bytes: Zeroizing<Vec<u8>>) {
        if self.closed.get() {
            return;
        }
        self.queue.borrow_mut().push_back(bytes);
        if let Some(waker) = self.wake.take() {
            waker.wake();
        }
    }
}

impl Drop for SocketWriter {
    fn drop(&mut self) {
        self.closed.set(true);
        if let Some(waker) = self.wake.take() {
            waker.wake();
        }
        self.queue.borrow_mut().clear();
    }
}

fn listen(input: Async<UnixStream>, sender: &Sender<Message>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let mut lines = futures_util::io::BufReader::new(input).lines();
        loop {
            let Some(Ok(line)) = lines.next().await else {
                sender.send(Message::Gone);
                return;
            };
            match serde_json::from_str::<Reply>(&line) {
                Ok(reply) => sender.send(Message::Heard(reply)),
                Err(error) => tracing::warn!("{DM} said {line}: {error}"),
            }
        }
    });
}

struct Ending {
    failed: Rc<Cell<bool>>,
}

#[derive(Clone)]
enum Message {
    Heard(Reply),
    Pictures(u64, Vec<Option<PathBuf>>),
    Gone,
    Front(bool),
    Told(Locking),
    Outputs(Vec<Output>),
    Face(Said),
    Pick(usize),
    Touchscreen(bool),
}

struct Greeter {
    sender: Sender<Message>,
    display: Display,
    output: SocketWriter,
    ending: Option<Ending>,
    lock: Option<SessionLock>,
    face: Face,
    outputs: Vec<Output>,
    users: Vec<User>,
    pictures: Vec<Option<PathBuf>>,
    users_generation: u64,
    user: usize,
    sessions: Vec<Session>,
    asked: bool,
    expecting_prompt: bool,
    active_prompt: Option<(String, bool)>,
    pending_submit: bool,
    status: String,
    showing_people: bool,
    started: bool,
    curtained: bool,
    /// Its terminal is in front. A login goes on only while it is, so that
    /// none waits in the background on a password or a finger meant for
    /// the session in front.
    shown: bool,
    talking: bool,
    _front: meridian_loop::Task,
    keys: keys::Keys,
}

impl Greeter {
    fn new(
        display: &Display,
        sender: &Sender<Message>,
        output: SocketWriter,
        ending: Ending,
    ) -> Self {
        let outputs = sender.clone();
        display.on_outputs(move |listed| outputs.send(Message::Outputs(listed.to_vec())));
        let caps_lock = sender.clone();
        display.on_caps_lock(move |on| caps_lock.send(Message::Face(Said::CapsLock(on))));
        let touch = sender.clone();
        display.on_touchscreen(move |there| touch.send(Message::Touchscreen(there)));
        let mut greeter = Self {
            sender: sender.clone(),
            face: Face::new(Power::All, display, sender, Message::Face),
            lock: Some(SessionLock::new(display, sender, Message::Told)),
            display: display.clone(),
            outputs: display.outputs(),
            output,
            ending: Some(ending),
            users: Vec::new(),
            pictures: Vec::new(),
            users_generation: 0,
            user: 0,
            sessions: Vec::new(),
            asked: false,
            expecting_prompt: false,
            active_prompt: None,
            pending_submit: false,
            status: String::new(),
            showing_people: false,
            started: false,
            curtained: false,
            shown: true,
            talking: false,
            _front: meridian_loop::Task::start(follow_front(sender.clone())),
            keys: keys::Keys::default(),
        };
        if greeter.display.touchscreen() {
            greeter.keys.start();
        }
        greeter.send(&Request::Users);
        greeter.send(&Request::Sessions);
        greeter.sync_input_disabled();
        greeter.set_waiting(true);
        greeter
    }

    fn sync_input_disabled(&mut self) {
        self.face.disabled = !self.shown || self.curtained || self.started || self.users.is_empty();
    }

    fn set_shown(&mut self, shown: bool) {
        if std::mem::replace(&mut self.shown, shown) == shown {
            return;
        }
        if shown {
            self.curtained = false;
            self.expecting_prompt = false;
            self.active_prompt = None;
            self.pending_submit = false;
            self.sync_input_disabled();
            self.set_waiting(true);
            self.status.clear();
            // Who can log in, and into what, may have changed meanwhile.
            self.send(&Request::Users);
            self.send(&Request::Sessions);
        } else {
            if std::mem::take(&mut self.talking) {
                self.send(&Request::Cancel);
            }
            self.users.clear();
            self.pictures.clear();
            self.user = 0;
            self.users_generation = self.users_generation.wrapping_add(1);
            self.showing_people = false;
            self.face.pickable = false;
            self.asked = false;
            self.expecting_prompt = false;
            self.active_prompt = None;
            self.pending_submit = false;
            self.face.password = Secret::default();
            self.sync_input_disabled();
            self.set_waiting(true);
        }
    }

    fn end(&mut self) {
        self.lock = None;
        if let Some(ending) = self.ending.take() {
            ending.failed.set(!self.started);
            meridian_loop::quit();
        }
    }

    fn gone(&mut self) {
        if !self.started {
            tracing::error!("{DM} is gone");
        }
        if let Some(lock) = &self.lock {
            lock.unlock();
        }
        self.end();
    }

    fn send(&self, request: &Request) {
        let mut line = Zeroizing::new(Vec::new());
        match protocol::send(&mut *line, request) {
            Ok(()) => self.output.send(line),
            Err(error) => tracing::error!("cannot reach {DM}: {error}"),
        }
    }

    fn set_users(&mut self, users: Vec<User>) {
        let previous = self.users.get(self.user).map(|user| user.name.clone());
        let next = users.first().map(|user| user.name.as_str());
        if users.is_empty() || previous.as_deref() != next {
            self.pending_submit = false;
            self.face.password = Secret::default();
            self.active_prompt = None;
        }
        self.users = users;
        self.user = 0;
        self.pictures = vec![None; self.users.len()];
        self.users_generation = self.users_generation.wrapping_add(1);
        self.status.clear();
        self.load_pictures();
        self.face.desktop = self.their_session();
        self.show_user();
        self.sync_input_disabled();
        self.log_in();
    }

    fn set_sessions(&mut self, sessions: Vec<Session>) {
        self.face.desktops = sessions
            .iter()
            .map(|session| session.name.clone())
            .collect();
        self.sessions = sessions;
        self.face.desktop = self.their_session();
    }

    fn show_message(&mut self, text: String, error: bool) {
        if error {
            self.show_status(text);
            return;
        }
        self.face.hint = text;
        if self.asked {
            self.face.line = Line::Hint;
        }
    }

    fn authenticated(&mut self) {
        self.expecting_prompt = false;
        self.active_prompt = None;
        self.pending_submit = false;
        self.face.password = Secret::default();
        self.face.disabled = true;
        let session = self
            .sessions
            .get(self.face.desktop)
            .map_or_else(|| DEFAULT_SESSION.to_owned(), |session| session.id.clone());
        self.send(&Request::Start { session });
    }

    fn session_started(&mut self) {
        self.started = true;
        self.talking = false;
        self.curtained = true;
        self.expecting_prompt = false;
        self.active_prompt = None;
        self.pending_submit = false;
        self.face.password = Secret::default();
        self.sync_input_disabled();
        self.set_waiting(true);
    }

    fn hear(&mut self, reply: Reply) {
        match reply {
            Reply::Users { users } => self.set_users(users),
            Reply::Sessions { sessions } => self.set_sessions(sessions),
            Reply::Started => self.session_started(),
            _ if !self.talking => {}
            Reply::Prompt { text, secret } => self.ask(&text, secret),
            Reply::Message { text, error } => self.show_message(text, error),
            Reply::Authenticated => self.authenticated(),
            Reply::Refused { text } => {
                self.turned_down(text);
                self.face.refuse();
            }
            Reply::Failed { text } => self.turned_down(text),
        }
    }

    fn log_in(&mut self) {
        if !self.shown {
            return;
        }
        let Some(user) = self.users.get(self.user).map(|user| user.name.clone()) else {
            self.show_status(tr!("no-one-can-log-in"));
            return;
        };
        self.asked = false;
        self.expecting_prompt = true;
        self.talking = true;
        if self.status.is_empty() {
            self.set_waiting(true);
        } else {
            self.face.waiting = true;
        }
        self.send(&Request::LogIn { user });
    }

    fn ask(&mut self, text: &str, secret: bool) {
        let placeholder = text.trim().trim_end_matches(':');
        if should_discard_queued_prompt(
            self.active_prompt.as_ref(),
            self.expecting_prompt,
            placeholder,
            secret,
        ) {
            self.face.password = Secret::default();
            self.pending_submit = false;
        }
        self.asked = true;
        self.expecting_prompt = false;
        self.active_prompt = Some((placeholder.to_owned(), secret));
        placeholder.clone_into(&mut self.face.placeholder);
        self.face.secret = secret;
        self.sync_input_disabled();
        self.set_waiting(false);
        if std::mem::take(&mut self.pending_submit) && !self.face.password.is_empty() {
            self.answer();
        }
    }

    fn answer(&mut self) {
        if self.face.disabled {
            return;
        }
        if !self.asked {
            self.pending_submit = !self.face.password.is_empty();
            return;
        }
        self.asked = false;
        self.expecting_prompt = false;
        self.pending_submit = false;
        self.face.hide_keys();
        let mut request = Request::Answer {
            text: std::mem::take(&mut self.face.password).as_str().to_owned(),
        };
        self.status.clear();
        self.set_waiting(true);
        self.send(&request);
        if let Request::Answer { text } = &mut request {
            zeroize::Zeroize::zeroize(text);
        }
    }

    fn pick_user(&mut self, index: usize) {
        self.showing_people = false;
        if index == self.user {
            return;
        }
        self.user = index;
        self.active_prompt = None;
        self.pending_submit = false;
        self.face.desktop = self.their_session();
        self.face.password = Secret::default();
        self.status.clear();
        self.face.hint.clear();
        self.show_user();
        self.log_in();
    }

    fn load_pictures(&self) {
        let generation = self.users_generation;
        let candidates: Vec<Option<PathBuf>> = self
            .users
            .iter()
            .map(|user| user.icon.as_deref().map(PathBuf::from))
            .collect();
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            if let Ok(pictures) =
                meridian_loop::off_thread(move || resolve_pictures(candidates)).await
            {
                sender.send(Message::Pictures(generation, pictures));
            }
        });
    }

    fn show_user(&mut self) {
        self.showing_people = false;
        self.face.pickable = self.users.len() > 1;
        let Some(user) = self.users.get(self.user) else {
            self.face.picture = None;
            return;
        };
        user.real_name
            .as_deref()
            .unwrap_or(&user.name)
            .clone_into(&mut self.face.name);
        self.face.picture = self.pictures.get(self.user).cloned().flatten();
    }

    fn their_session(&self) -> usize {
        let last = self
            .users
            .get(self.user)
            .and_then(|user| user.last_session.as_deref());
        last.and_then(|last| self.sessions.iter().position(|session| session.id == last))
            .or_else(|| {
                self.sessions
                    .iter()
                    .position(|session| session.id == DEFAULT_SESSION)
            })
            .unwrap_or(0)
    }

    fn set_waiting(&mut self, waiting: bool) {
        let spinning = waiting && self.shown && !self.curtained;
        self.face.waiting = waiting;
        if spinning {
            self.face.line = Line::Busy;
        } else if self.face.line == Line::Busy {
            self.face.line = if self.status.is_empty() {
                Line::Hint
            } else {
                Line::Status(self.status.clone())
            };
        }
    }

    fn turned_down(&mut self, text: String) {
        self.curtained = false;
        self.sync_input_disabled();
        let text = refusal_text(text);
        self.show_status(text);
        self.log_in();
    }

    fn show_status(&mut self, text: String) {
        self.face.line = Line::Status(text.clone());
        self.status = text;
    }

    fn said(&mut self, said: Said) {
        if matches!(said, Said::Typed(_) | Said::Erase) {
            self.pending_submit = false;
        }
        match self.face.update(said) {
            Some(Said::Submitted) => self.answer(),
            Some(Said::Person) => {
                self.face.close_menu();
                self.showing_people = true;
            }
            // Escape closes what is open, and with nothing open, forgets
            // what was typed.
            Some(Said::Escape { pressed: true, .. }) => {
                if self.showing_people {
                    self.showing_people = false;
                } else {
                    self.pending_submit = false;
                    self.face.password = Secret::default();
                }
            }
            _ => {}
        }
    }

    fn people(&self) -> View<Message> {
        let rows = self.users.iter().enumerate().map(|(index, user)| {
            let shown = user.real_name.as_deref().unwrap_or(&user.name);
            let avatar_picture = self.pictures.get(index).and_then(Option::as_deref);
            menu_row(
                row![
                    avatar(shown, PERSON_AVATAR)
                        .when_some(avatar_picture, meridian_toolkit::Avatar::picture),
                    label(shown).align(Align::Start, Align::Center),
                ]
                .spacing(12.0)
                .into(),
            )
            .flat_control()
            .on_press(Message::Pick(index))
        });
        menu(rows.collect())
            .min_size(PEOPLE_WIDTH, 0.0)
            .align(Align::Center, Align::End)
    }
}

impl Component for Greeter {
    type Message = Message;

    fn update_changed(&mut self, message: Message) -> bool {
        if let Message::Pictures(generation, pictures) = message {
            if generation != self.users_generation || self.pictures == pictures {
                return false;
            }
            self.pictures = pictures;
            self.face.picture = self.pictures.get(self.user).cloned().flatten();
            return true;
        }
        self.update(message);
        true
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Heard(reply) => self.hear(reply),
            Message::Pictures(generation, pictures) => {
                if generation == self.users_generation {
                    self.pictures = pictures;
                    self.face.picture = self.pictures.get(self.user).cloned().flatten();
                }
            }
            Message::Gone => self.gone(),
            Message::Front(active) => self.set_shown(active),
            Message::Told(Locking::Locked) => {}
            Message::Told(Locking::Finished) => {
                if !self.started {
                    tracing::error!("the compositor refused the login screen");
                }
                self.end();
            }
            Message::Outputs(outputs) => self.outputs = outputs,
            Message::Face(said) => self.said(said),
            Message::Pick(index) => self.pick_user(index),
            Message::Touchscreen(there) => {
                if there {
                    self.keys.start();
                }
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        let Some(lock) = &self.lock else {
            return Vec::new();
        };
        self.outputs
            .iter()
            .map(|output| {
                let parts = Parts {
                    people: (self.users.len() > 1).then(|| self.people()),
                    showing_people: self.showing_people,
                    curtain: Some(self.curtained),
                    ..Parts::default()
                };
                lock_surface(
                    lock,
                    &output.name,
                    self.face.view(output, Message::Face, parts),
                )
            })
            .collect()
    }

    fn choices(&self, session: Choices) -> Choices {
        session.for_login_screen()
    }
}

fn resolve_pictures(candidates: Vec<Option<PathBuf>>) -> Vec<Option<PathBuf>> {
    candidates
        .into_iter()
        .map(|path| path.filter(|path| path.is_file()))
        .collect()
}

fn refusal_text(text: String) -> String {
    if text.is_empty() {
        tr!("authentication-failed")
    } else {
        text
    }
}

fn should_discard_queued_prompt(
    active_prompt: Option<&(String, bool)>,
    expecting_prompt: bool,
    placeholder: &str,
    secret: bool,
) -> bool {
    if !secret || !expecting_prompt {
        return true;
    }
    active_prompt
        .is_some_and(|(prev_text, prev_secret)| prev_text != placeholder || *prev_secret != secret)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixStream,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    };

    use async_io::Async;
    use meridian_dm::protocol::{self, Request};
    use zeroize::Zeroizing;

    use super::{SocketWriter, refusal_text, resolve_pictures, should_discard_queued_prompt};

    #[test]
    fn queued_prompt_check_only_keeps_matching_secret_reprompts() {
        let password = ("Password".to_owned(), true);
        assert!(!should_discard_queued_prompt(None, true, "Password", true));
        assert!(should_discard_queued_prompt(None, true, "Username", false));
        assert!(!should_discard_queued_prompt(
            Some(&password),
            true,
            "Password",
            true
        ));
        assert!(should_discard_queued_prompt(
            Some(&password),
            false,
            "Password",
            true
        ));
        assert!(should_discard_queued_prompt(
            Some(&password),
            true,
            "New password",
            true
        ));
        assert!(should_discard_queued_prompt(
            Some(&password),
            true,
            "Verification code",
            false
        ));
    }

    #[test]
    fn empty_refusal_uses_localized_fallback() {
        assert_eq!(refusal_text(String::new()), "Authentication failed");
        assert_eq!(refusal_text("Wrong password".to_owned()), "Wrong password");
    }

    #[test]
    fn queued_writes_over_nonblocking_socket_deliver_every_request_intact() {
        let mut running = meridian_loop::Loop::new().expect("event loop");
        let (client, server) = UnixStream::pair().expect("socket pair");
        let output = Async::new(client.try_clone().expect("cloned output")).expect("async output");
        let _input = Async::new(client).expect("async input");
        let writer = SocketWriter::new(output);

        let count = 128;
        let payload = "p".repeat(4096);
        for index in 0..count {
            let request = Request::Answer {
                text: format!("{index}:{payload}"),
            };
            let mut line = Zeroizing::new(Vec::new());
            protocol::send(&mut *line, &request).expect("request encodes");
            writer.send(line);
        }

        let seen = Arc::new(AtomicUsize::new(0));
        let reader_seen = Arc::clone(&seen);
        let reader = thread::spawn(move || {
            let mut lines = BufReader::new(server).lines();
            let mut received = 0usize;
            while received < count {
                let line = lines
                    .next()
                    .expect("expected line before eof")
                    .expect("valid utf-8 line");
                let parsed: Request = serde_json::from_str(&line).expect("valid request json");
                match parsed {
                    Request::Answer { text } => {
                        assert!(text.starts_with(&format!("{received}:")));
                    }
                    other => panic!("unexpected request: {other:?}"),
                }
                received += 1;
                reader_seen.store(received, Ordering::Release);
            }
            received
        });

        running.turn_until(|| seen.load(Ordering::Acquire) == count);
        drop(writer);
        assert_eq!(reader.join().expect("reader finished"), count);
    }

    #[test]
    fn resolve_pictures_keeps_only_existing_regular_files() {
        let dir = std::env::temp_dir().join(format!(
            "meridian-greeter-avatars-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let existing = dir.join("avatar.png");
        let subdir = dir.join("folder");
        let missing = dir.join("missing.png");
        std::fs::write(&existing, b"png").expect("write avatar");
        std::fs::create_dir(&subdir).expect("create subdir");

        let resolved = resolve_pictures(vec![
            Some(existing.clone()),
            Some(subdir),
            Some(missing),
            None,
        ]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(resolved, vec![Some(existing), None, None, None]);
    }
}
