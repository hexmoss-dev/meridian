use std::rc::Rc;

use futures_util::StreamExt;
use meridian_loop::Task;
use zbus::{
    Connection,
    fdo::DBusProxy,
    message::{self, Message, Type},
    proxy::CacheProperties,
    zvariant::Value,
};

use super::{
    ACCESS_DENIED, Answer, Call, Daemon, INVALID_ARGS, LIMITS_EXCEEDED, MAX_PENDING_CALLS,
    MAX_PROMPTS, MAX_SESSIONS, NO_SESSION, NOT_SUPPORTED, ROOT, Refusal, Return, UNKNOWN_METHOD,
    collection::object_path, no_such_object,
};
use crate::{
    prompt::{Action, Prompt},
    sessions::{self, Session},
};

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
        let start_lookup = {
            let mut pending = self.pending.borrow_mut();
            let queue = pending.entry(sender.to_owned()).or_default();
            if queue.len() >= MAX_PENDING_CALLS {
                self.reply_error(
                    &header,
                    &Refusal::new(
                        LIMITS_EXCEEDED,
                        format!("{sender} has {MAX_PENDING_CALLS} calls waiting"),
                    ),
                );
                return;
            }
            let first = queue.is_empty();
            queue.push_back(message.clone());
            first
        };
        if start_lookup {
            self.lookup_caller(sender.to_owned());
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
            daemon
                .callers
                .borrow_mut()
                .insert(sender.clone(), caller.clone());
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
    ) -> Answer {
        let open = self
            .sessions
            .borrow()
            .iter()
            .filter(|session| session.sender == sender)
            .count();
        if open >= MAX_SESSIONS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("{sender} has {MAX_SESSIONS} sessions open"),
            ));
        }
        let path = format!("{ROOT}/session/s{}", self.fresh_number());
        let (session, output) = Session::open(sender.to_owned(), path.clone(), algorithm, input)
            .map_err(|error| match error {
                sessions::SessionError::Algorithm(_) => {
                    Refusal::new(NOT_SUPPORTED, error.to_string())
                }
                _ => Refusal::new(INVALID_ARGS, error.to_string()),
            })?;
        self.sessions.borrow_mut().push(session);
        Ok(Return::with((output, object_path(&path))))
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
        let open = self
            .prompts
            .borrow()
            .iter()
            .filter(|prompt| prompt.sender == sender)
            .count();
        if open >= MAX_PROMPTS {
            return Err(Refusal::new(
                LIMITS_EXCEEDED,
                format!("{sender} has {MAX_PROMPTS} prompts open"),
            ));
        }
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
            let changes = async {
                DBusProxy::builder(&bus)
                    .cache_properties(CacheProperties::No)
                    .build()
                    .await?
                    .receive_name_owner_changed()
                    .await
            };
            let mut changes = match changes.await {
                Ok(changes) => changes,
                Err(error) => {
                    tracing::warn!("clients leaving the bus are not followed: {error}");
                    return;
                }
            };
            while let Some(change) = changes.next().await {
                let Some(daemon) = weak.upgrade() else {
                    return;
                };
                if let Ok(args) = change.args() {
                    if args.new_owner().is_none() && args.name().starts_with(':') {
                        daemon.forget_client(args.name());
                    } else if args.name() == crate::prompter::NAME
                        && let Some(old) = args.old_owner().as_deref()
                        && args.new_owner().as_deref() != Some(old)
                    {
                        daemon.cancel_owner(old);
                    }
                }
            }
        });
        self.tasks.borrow_mut().push(following);
    }

    fn forget_client(self: &Rc<Self>, name: &str) {
        self.callers.borrow_mut().remove(name);
        self.pending.borrow_mut().remove(name);
        self.looking_up.borrow_mut().left(name);
        self.cancel_owner(name);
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
    match proxy.get_connection_unix_process_id(name).await {
        Ok(pid) if !meridian_desktop::access::sandboxed(pid) => Caller::Session,
        Ok(pid) => Caller::App(meridian_desktop::access::app_id(pid)),
        Err(_) => Caller::App(None),
    }
}
