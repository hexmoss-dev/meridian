use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap, VecDeque},
    rc::Rc,
};

use futures_util::StreamExt;
use meridian_loop::{
    Task,
    bus::{self, SignalEvent},
};
use zbus::{
    Connection,
    fdo::DBusProxy,
    message::{self, Message, Type},
    proxy::CacheProperties,
    zvariant::Value,
};

use super::{
    ACCESS_DENIED, Answer, Call, Daemon, FAILED, INVALID_ARGS, LIMITS_EXCEEDED, MAX_PENDING_CALLS,
    MAX_PROMPTS, MAX_SESSIONS, MAX_TOTAL_PROMPTS, MAX_TOTAL_SESSIONS, NO_SESSION, NOT_SUPPORTED,
    ROOT, Refusal, Return, UNKNOWN_METHOD, collection::object_path, no_such_object, reply_to,
};
use crate::{
    prompt::{Action, Prompt},
    sessions::{self, Session},
};

pub(super) struct OpeningSession {
    sender: String,
    canceled: Cell<bool>,
}

struct OpeningGuard {
    daemon: Rc<Daemon>,
    entry: Rc<OpeningSession>,
}

impl Drop for OpeningGuard {
    fn drop(&mut self) {
        self.daemon
            .opening_sessions
            .borrow_mut()
            .retain(|entry| !Rc::ptr_eq(entry, &self.entry));
    }
}

/// Who made a D-Bus call to the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// An unsandboxed program of the user's session.
    Session,
    /// A sandboxed app with its verified app id, or none when unidentifiable.
    App(Option<String>),
}

impl Caller {
    pub fn is_session(&self) -> bool {
        matches!(self, Self::Session)
    }

    pub(super) fn sandbox_app(&self) -> Result<Option<&str>, Refusal> {
        match self {
            Self::Session => Ok(None),
            Self::App(Some(app_id)) => Ok(Some(app_id.as_str())),
            Self::App(None) => Err(Refusal::new(
                ACCESS_DENIED,
                "sandboxed application has no verified app id".to_owned(),
            )),
        }
    }
}

const MAX_PENDING_SENDERS: usize = 64;
const MAX_CACHED_CALLERS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
enum PendingOutcome {
    StartLookup,
    Queued,
    SenderFull,
    SendersFull,
}

fn queue_pending(
    pending: &mut HashMap<String, VecDeque<Message>>,
    sender: &str,
    message: Message,
) -> PendingOutcome {
    if let Some(queue) = pending.get_mut(sender) {
        if queue.len() >= MAX_PENDING_CALLS {
            return PendingOutcome::SenderFull;
        }
        queue.push_back(message);
        return PendingOutcome::Queued;
    }
    if pending.len() >= MAX_PENDING_SENDERS {
        return PendingOutcome::SendersFull;
    }
    let mut queue = VecDeque::with_capacity(1);
    queue.push_back(message);
    pending.insert(sender.to_owned(), queue);
    PendingOutcome::StartLookup
}

fn cache_caller(callers: &mut HashMap<String, Caller>, sender: String, caller: Caller) {
    if let Some(slot) = callers.get_mut(&sender) {
        *slot = caller;
    } else if callers.len() < MAX_CACHED_CALLERS {
        callers.insert(sender, caller);
    }
}

impl Daemon {
    pub(super) fn dispatch(self: &Rc<Self>, message: &Message) {
        let header = message.header();
        if header.message_type() != Type::MethodCall {
            return;
        }
        let sender = header.sender().map_or("", |sender| sender.as_str());
        if sender.is_empty() {
            self.dispatch_as(message, &Caller::App(None));
            return;
        }
        if let Some(caller) = self.callers.borrow().get(sender).cloned() {
            self.dispatch_as(message, &caller);
            return;
        }
        let outcome = queue_pending(&mut self.pending.borrow_mut(), sender, message.clone());
        match outcome {
            PendingOutcome::StartLookup => self.lookup_caller(sender.to_owned()),
            PendingOutcome::Queued => {}
            PendingOutcome::SenderFull => {
                self.reply_error(
                    &header,
                    &Refusal::new(
                        LIMITS_EXCEEDED,
                        format!("{sender} has {MAX_PENDING_CALLS} calls waiting"),
                    ),
                );
            }
            PendingOutcome::SendersFull => {
                self.reply_error(
                    &header,
                    &Refusal::new(
                        LIMITS_EXCEEDED,
                        format!("{MAX_PENDING_SENDERS} keyring senders are already waiting"),
                    ),
                );
            }
        }
    }

    fn lookup_caller(self: &Rc<Self>, sender: String) {
        self.looking_up.borrow_mut().start(&sender);
        let weak = Rc::downgrade(self);
        let bus = self.bus.clone();
        meridian_loop::spawn(async move {
            let caller = identify_caller(&bus, &sender).await;
            let Some(daemon) = weak.upgrade() else {
                return;
            };
            if !daemon.looking_up.borrow_mut().end(&sender) {
                daemon.pending.borrow_mut().remove(&sender);
                return;
            }
            cache_caller(
                &mut daemon.callers.borrow_mut(),
                sender.clone(),
                caller.clone(),
            );
            let queued = daemon.pending.borrow_mut().remove(&sender);
            if let Some(queued) = queued {
                for message in queued {
                    daemon.dispatch_as(&message, &caller);
                }
            }
        });
    }

    fn reply_error(&self, header: &message::Header<'_>, refusal: &Refusal) {
        if header
            .primary()
            .flags()
            .contains(message::Flags::NoReplyExpected)
        {
            return;
        }
        if let Ok(reply) = Message::error(header, refusal.name)
            .and_then(|builder| builder.build(&(&refusal.message,)))
        {
            self.outbox.send(reply);
        }
    }

    pub(super) fn open_session(
        self: &Rc<Self>,
        sender: &str,
        algorithm: &str,
        input: &Value<'_>,
        message: &Message,
    ) -> Answer {
        let total = self.sessions.borrow().len() + self.opening_sessions.borrow().len();
        if total >= MAX_TOTAL_SESSIONS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("at most {MAX_TOTAL_SESSIONS} sessions may be open"),
            ));
        }
        let open = self
            .sessions
            .borrow()
            .iter()
            .filter(|session| session.sender == sender)
            .count()
            + self
                .opening_sessions
                .borrow()
                .iter()
                .filter(|entry| !entry.canceled.get() && entry.sender == sender)
                .count();
        if open >= MAX_SESSIONS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("{sender} has {MAX_SESSIONS} sessions open"),
            ));
        }
        match algorithm {
            sessions::PLAIN => {
                let path = format!("{ROOT}/session/s{}", self.fresh_number());
                let (session, output) = Session::open_plain(sender.to_owned(), path.clone());
                self.sessions.borrow_mut().push(session);
                Ok(Return::with((output, object_path(&path))))
            }
            sessions::DH_AES => {
                let peer = Session::dh_peer_bytes(input)
                    .map_err(|error| Refusal::new(INVALID_ARGS, error.to_string()))?;
                let path = format!("{ROOT}/session/s{}", self.fresh_number());
                let entry = Rc::new(OpeningSession {
                    sender: sender.to_owned(),
                    canceled: Cell::new(false),
                });
                self.opening_sessions.borrow_mut().push(Rc::clone(&entry));
                let guard = OpeningGuard {
                    daemon: Rc::clone(self),
                    entry: Rc::clone(&entry),
                };
                let sender = sender.to_owned();
                let message = message.clone();
                let weak = Rc::downgrade(self);
                meridian_loop::spawn(async move {
                    let _guard = guard;
                    let opened = meridian_loop::off_thread({
                        let path = path.clone();
                        move || Session::open_dh(sender, path, &peer)
                    })
                    .await;
                    let Some(daemon) = weak.upgrade() else {
                        return;
                    };
                    if entry.canceled.get() {
                        return;
                    }
                    let answer = match opened {
                        Ok(Ok((session, output))) => {
                            daemon.sessions.borrow_mut().push(session);
                            Ok(Return::with((output, object_path(&path))))
                        }
                        Ok(Err(error)) => Err(session_refusal(&error)),
                        Err(_) => Err(Refusal::new(
                            FAILED,
                            "Diffie-Hellman key agreement did not finish".to_owned(),
                        )),
                    };
                    reply_to(&daemon.outbox, &message, answer);
                });
                Ok(Return::deferred())
            }
            other => Err(Refusal::new(
                NOT_SUPPORTED,
                sessions::SessionError::Algorithm(other.to_owned()).to_string(),
            )),
        }
    }

    pub(super) fn session_call(&self, call: &Call<'_>) -> Answer {
        let (sender, path) = (call.sender, call.path);
        if call.member != "Close" {
            return Err(Refusal::new(
                UNKNOWN_METHOD,
                format!("no method {}", call.member),
            ));
        }
        let closed = {
            let mut sessions = self.sessions.borrow_mut();
            let at = sessions
                .iter()
                .position(|session| session.path == path && session.sender == sender);
            at.map(|at| sessions.remove(at))
        };
        match closed {
            Some(_) => Ok(Return::empty()),
            None => Err(Refusal::new(
                NO_SESSION,
                format!("no session {path} of {sender}"),
            )),
        }
    }

    pub(super) fn prompt_call(self: &Rc<Self>, call: &Call<'_>) -> Answer {
        let (sender, path) = (call.sender, call.path);
        let prompt = self
            .prompts
            .borrow()
            .iter()
            .find(|prompt| prompt.path == path)
            .cloned()
            .ok_or_else(|| no_such_object(path))?;
        if prompt.sender != sender {
            return Err(no_such_object(path));
        }
        match call.member {
            "Prompt" => {
                call.args::<(String,)>()?;
                prompt.start(self);
                Ok(Return::empty())
            }
            "Dismiss" => {
                prompt.dismiss(self);
                Ok(Return::empty())
            }
            method => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {method}"))),
        }
    }

    pub(super) fn new_prompt(
        self: &Rc<Self>,
        sender: &str,
        action: Action,
    ) -> Result<String, Refusal> {
        let prompts = self.prompts.borrow();
        if prompts.len() >= MAX_TOTAL_PROMPTS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("at most {MAX_TOTAL_PROMPTS} prompts may be open"),
            ));
        }
        let open = prompts
            .iter()
            .filter(|prompt| prompt.sender == sender)
            .count();
        if open >= MAX_PROMPTS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("{sender} has {MAX_PROMPTS} prompts open"),
            ));
        }
        drop(prompts);
        let path = format!("{ROOT}/prompt/p{}", self.fresh_number());
        self.prompts
            .borrow_mut()
            .push(Prompt::new(path.clone(), sender.to_owned(), action));
        Ok(path)
    }

    /// Takes a finished prompt off the bus.
    pub fn drop_prompt(&self, path: &str) {
        self.prompts
            .borrow_mut()
            .retain(|prompt| prompt.path != path);
    }

    pub(super) fn follow_clients(self: &Rc<Self>) {
        let (weak, bus) = (Rc::downgrade(self), self.bus.clone());
        let following = Task::start(async move {
            let changes = bus::signals_with_overflow(
                &bus,
                (
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                ),
                Some("NameOwnerChanged"),
            )
            .await;
            let mut changes = match changes {
                Ok(changes) => Box::pin(changes),
                Err(error) => {
                    tracing::warn!("clients leaving the bus are not followed: {error}");
                    return;
                }
            };
            while let Some(event) = changes.next().await {
                let Some(daemon) = weak.upgrade() else {
                    return;
                };
                match event {
                    SignalEvent::Message(signal) => {
                        if let Ok((name, old_owner, new_owner)) =
                            signal.body().deserialize::<(String, String, String)>()
                        {
                            if new_owner.is_empty() && name.starts_with(':') {
                                daemon.forget_client(&name);
                            } else if name == crate::prompter::NAME
                                && !old_owner.is_empty()
                                && new_owner != old_owner
                            {
                                daemon.cancel_owner(&old_owner);
                            }
                        }
                    }
                    SignalEvent::Overflow => {
                        daemon.callers.borrow_mut().clear();
                        reconcile_clients(&weak, &bus).await;
                    }
                }
            }
        });
        self.tasks.borrow_mut().push(following);
    }

    fn tracked_senders(&self) -> Vec<String> {
        let mut senders = BTreeSet::new();
        for session in self.sessions.borrow().iter() {
            senders.insert(session.sender.clone());
        }
        for opening in self.opening_sessions.borrow().iter() {
            senders.insert(opening.sender.clone());
        }
        for prompt in self.prompts.borrow().iter() {
            senders.insert(prompt.sender.clone());
        }
        for other in self.others.borrow().values() {
            if let Some(owner) = &other.owner {
                senders.insert(owner.clone());
            }
        }
        for sender in self.pending.borrow().keys() {
            senders.insert(sender.clone());
        }
        senders.into_iter().collect()
    }

    fn forget_client(self: &Rc<Self>, name: &str) {
        self.callers.borrow_mut().remove(name);
        self.pending.borrow_mut().remove(name);
        self.looking_up.borrow_mut().left(name);
        self.cancel_owner(name);
        for opening in self.opening_sessions.borrow().iter() {
            if opening.sender == name {
                opening.canceled.set(true);
            }
        }
        self.sessions
            .borrow_mut()
            .retain(|session| session.sender != name);
        let prompts: Vec<Rc<Prompt>> = self
            .prompts
            .borrow()
            .iter()
            .filter(|prompt| prompt.sender == name)
            .cloned()
            .collect();
        for prompt in prompts {
            prompt.dismiss(self);
        }
    }
}

fn session_refusal(error: &sessions::SessionError) -> Refusal {
    match error {
        sessions::SessionError::Algorithm(_) => Refusal::new(NOT_SUPPORTED, error.to_string()),
        sessions::SessionError::Memory(_) => Refusal::new(FAILED, error.to_string()),
        _ => Refusal::new(INVALID_ARGS, error.to_string()),
    }
}

pub(super) fn own_session<'a>(
    sessions: &'a [Session],
    sender: &str,
    path: &str,
) -> Result<&'a Session, Refusal> {
    sessions
        .iter()
        .find(|session| session.path == path && session.sender == sender)
        .ok_or_else(|| Refusal::new(NO_SESSION, format!("no session {path} of {sender}")))
}

async fn reconcile_clients(weak: &std::rc::Weak<Daemon>, bus: &Connection) {
    let tracked = {
        let Some(daemon) = weak.upgrade() else {
            return;
        };
        daemon.tracked_senders()
    };
    if tracked.is_empty() {
        return;
    }
    let Ok(proxy) = DBusProxy::builder(bus)
        .cache_properties(CacheProperties::No)
        .build()
        .await
    else {
        return;
    };
    let mut gone = Vec::new();
    for sender in tracked {
        let Ok(name) = zbus::names::BusName::try_from(sender.as_str()) else {
            gone.push(sender);
            continue;
        };
        if matches!(proxy.name_has_owner(name).await, Ok(false)) {
            gone.push(sender);
        }
    }
    let Some(daemon) = weak.upgrade() else {
        return;
    };
    for sender in gone {
        daemon.forget_client(&sender);
    }
}

async fn identify_caller(bus: &Connection, sender: &str) -> Caller {
    let Ok(proxy) = DBusProxy::builder(bus)
        .cache_properties(CacheProperties::No)
        .build()
        .await
    else {
        return Caller::App(None);
    };
    let Ok(name) = zbus::names::BusName::try_from(sender) else {
        return Caller::App(None);
    };
    let Ok(pid) = proxy.get_connection_unix_process_id(name).await else {
        return Caller::App(None);
    };
    meridian_loop::off_thread(move || {
        if meridian_desktop::access::sandboxed(pid) {
            Caller::App(meridian_desktop::access::app_id(pid))
        } else {
            Caller::Session
        }
    })
    .await
    .unwrap_or(Caller::App(None))
}

#[cfg(test)]
mod tests;
