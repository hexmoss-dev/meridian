//! The shell on the session bus, at `org.hexmoss.meridian.Shell`: the actions the
//! compositor and the other parts of the session call, over the
//! `org.gtk.Actions` interface, and the objects others read there.

use std::{
    cell::RefCell,
    collections::HashMap,
    pin::pin,
    rc::{Rc, Weak},
};

use futures_util::{Stream, StreamExt};
use meridian_loop::bus::{self, Outbox, Refusal, Return};
use zbus::{
    Connection, MessageStream,
    fdo::{DBusProxy, RequestNameFlags, RequestNameReply},
    message::{Message, Type},
    names::MemberName,
    proxy::CacheProperties,
    zvariant::{OwnedValue, Signature},
};

pub const NAME: &str = "org.hexmoss.meridian.Shell";
const PATH: &str = "/org/hexmoss/meridian/Shell";
/// Caps cached caller trust entries so unique-name churn cannot grow memory without bound.
const MAX_CACHED_SENDERS: usize = 256;
/// Caps concurrent unknown senders awaiting D-Bus PID lookups.
const MAX_HELD_SENDERS: usize = 64;
/// Caps queued calls per sender while its initial PID lookup is in flight.
const MAX_HELD_PER_SENDER: usize = 32;
const INTROSPECTION: &str = r#"<node><interface name="org.gtk.Actions">
  <method name="Activate">
    <arg type="s" direction="in"/><arg type="av" direction="in"/>
    <arg type="a{sv}" direction="in"/>
  </method>
  <method name="Describe">
    <arg type="s" direction="in"/>
    <arg type="(bgav)" direction="out"/>
  </method>
</interface></node>"#;

/// Why the shell cannot take its name.
#[derive(Debug, thiserror::Error)]
pub enum TakeError {
    #[error("no session bus: {0}")]
    Bus(#[from] zbus::Error),
    #[error("another shell runs as {NAME}")]
    Taken,
}

type Activate = Rc<dyn Fn(Option<OwnedValue>)>;
type Answering = Rc<dyn Fn(&Actions, Message)>;

struct Action {
    parameter: Option<&'static str>,
    enabled: bool,
    activate: Activate,
}

/// The shell's actions and the objects served beside them, for as long as
/// the shell runs.
#[derive(Clone)]
pub struct Actions(Rc<Shared>);

struct Shared {
    connection: Connection,
    lookup: DBusProxy<'static>,
    outbox: Outbox,
    actions: RefCell<HashMap<String, Action>>,
    objects: RefCell<HashMap<&'static str, (&'static str, Answering)>>,
    gate: RefCell<CallerGate>,
    tasks: RefCell<Vec<meridian_loop::Task>>,
}

#[derive(Default)]
struct CallerGate {
    allowed: HashMap<String, bool>,
    held: HashMap<String, Vec<Message>>,
    looking_up: HashMap<String, u64>,
    next_generation: u64,
}

enum GateDecision {
    Allow(Message),
    Deny(Message),
    StartLookup { sender: String, generation: u64 },
    Queued,
    LimitsExceeded(Message, String),
}

impl CallerGate {
    fn admit(&mut self, call: Message) -> GateDecision {
        let Some(sender) = call.header().sender().map(ToString::to_string) else {
            return GateDecision::Deny(call);
        };
        if let Some(&allowed) = self.allowed.get(&sender) {
            return if allowed {
                GateDecision::Allow(call)
            } else {
                GateDecision::Deny(call)
            };
        }
        if let Some(queue) = self.held.get_mut(&sender) {
            if queue.len() >= MAX_HELD_PER_SENDER {
                return GateDecision::LimitsExceeded(
                    call,
                    format!("{sender} has {MAX_HELD_PER_SENDER} calls waiting"),
                );
            }
            queue.push(call);
            return GateDecision::Queued;
        }
        if self.held.len() >= MAX_HELD_SENDERS {
            return GateDecision::LimitsExceeded(
                call,
                format!("{MAX_HELD_SENDERS} action senders are already waiting"),
            );
        }
        self.held.insert(sender.clone(), vec![call]);
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.looking_up.insert(sender.clone(), generation);
        GateDecision::StartLookup { sender, generation }
    }

    fn finish_lookup(
        &mut self,
        sender: &str,
        generation: u64,
        allowed: bool,
    ) -> (bool, Vec<Message>) {
        let held = self.held.remove(sender).unwrap_or_default();
        let current = self.looking_up.get(sender).copied() == Some(generation);
        if !current {
            return (false, held);
        }
        self.looking_up.remove(sender);
        if self.allowed.len() < MAX_CACHED_SENDERS {
            self.allowed.insert(sender.to_owned(), allowed);
        }
        (allowed, held)
    }

    fn sender_disconnected(&mut self, sender: &str) {
        self.allowed.remove(sender);
        self.looking_up.remove(sender);
    }

    fn clear_cache(&mut self) {
        self.allowed.clear();
        self.looking_up.clear();
    }
}

fn allow_pid_lookup(pid: &zbus::fdo::Result<u32>, is_sandboxed: impl FnOnce(u32) -> bool) -> bool {
    matches!(*pid, Ok(pid) if !is_sandboxed(pid))
}

fn disconnected_sender<'a>(name: &str, old: &'a str, new: &str) -> Option<&'a str> {
    (name.starts_with(':') && new.is_empty() && !old.is_empty()).then_some(old)
}

impl Actions {
    /// Takes the shell's name on the session bus and answers what is
    /// called on it from now on.
    ///
    /// # Errors
    ///
    /// The bus cannot be reached, or another shell has the name.
    pub async fn take() -> Result<Self, TakeError> {
        let connection = bus::session().await?;
        // Read from now on, so that no call made once the name is taken is
        // missed.
        let calls = MessageStream::from(&connection);
        let lookup = DBusProxy::builder(&connection)
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let owners = bus::signals_with_overflow(
            &connection,
            (None, "/org/freedesktop/DBus", "org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
        )
        .await?;
        let owned = lookup
            .request_name(
                NAME.try_into().expect("the shell's name"),
                RequestNameFlags::DoNotQueue.into(),
            )
            .await
            .map_err(zbus::Error::from)?;
        if owned != RequestNameReply::PrimaryOwner {
            return Err(TakeError::Taken);
        }
        let actions = Self(Rc::new(Shared {
            outbox: Outbox::new(&connection),
            connection,
            lookup,
            actions: RefCell::default(),
            objects: RefCell::default(),
            gate: RefCell::default(),
            tasks: RefCell::default(),
        }));
        let answering = meridian_loop::Task::start(answer(Rc::downgrade(&actions.0), calls));
        let watching = meridian_loop::Task::start(watch_owners(Rc::downgrade(&actions.0), owners));
        *actions.0.tasks.borrow_mut() = vec![answering, watching];
        Ok(actions)
    }

    /// Adds the action `name`, which runs `activate` with the value of
    /// `parameter`'s signature it is called with, if it takes one.
    pub fn add(
        &self,
        name: &str,
        parameter: Option<&'static str>,
        activate: impl Fn(Option<OwnedValue>) + 'static,
    ) {
        self.0.actions.borrow_mut().insert(
            name.to_owned(),
            Action {
                parameter,
                enabled: true,
                activate: Rc::new(activate),
            },
        );
    }

    pub fn remove(&self, name: &str) {
        self.0.actions.borrow_mut().remove(name);
    }

    /// Whether `name` does anything when called.
    pub fn set_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self.0.actions.borrow_mut().get_mut(name) {
            action.enabled = enabled;
        }
    }

    /// Runs the action `name`, as a call over the bus would.
    pub fn activate(&self, name: &str, parameter: Option<OwnedValue>) {
        let activate = {
            let actions = self.0.actions.borrow();
            let Some(action) = actions.get(name).filter(|action| action.enabled) else {
                return;
            };
            Rc::clone(&action.activate)
        };
        activate(parameter);
    }

    /// Serves an object at `path`, described by `introspection`: `answer`
    /// takes each call of its own methods and replies to it through
    /// [`Actions::reply`].
    pub fn serve(
        &self,
        path: &'static str,
        introspection: &'static str,
        answer: impl Fn(&Self, Message) + 'static,
    ) {
        self.0
            .objects
            .borrow_mut()
            .insert(path, (introspection, Rc::new(answer)));
    }

    pub fn reply(&self, call: &Message, answer: Result<Return, Refusal>) {
        self.0.outbox.reply(call, answer);
    }

    pub fn signal(&self, path: &str, interface: &str, member: &str) {
        self.0.outbox.signal(path, interface, member, &());
    }

    pub fn signal_to<B>(
        &self,
        destination: Option<&str>,
        path: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.0
            .outbox
            .signal_to(destination, path, interface, member, body);
    }

    pub fn connection(&self) -> &Connection {
        &self.0.connection
    }

    fn call_gated_action(&self, call: Message) {
        match self.0.gate.borrow_mut().admit(call) {
            GateDecision::Allow(call) => self.reply(&call, self.call_action(&call)),
            GateDecision::Deny(call) => self.deny_action(&call),
            GateDecision::StartLookup { sender, generation } => {
                self.look_up_caller(sender, generation);
            }
            GateDecision::Queued => {}
            GateDecision::LimitsExceeded(call, detail) => {
                self.reply(&call, Err((bus::error::LIMITS_EXCEEDED, detail)));
            }
        }
    }

    fn deny_action(&self, call: &Message) {
        self.reply(
            call,
            Err((
                bus::error::ACCESS_DENIED,
                "only unsandboxed session callers may invoke shell actions".to_owned(),
            )),
        );
    }

    fn look_up_caller(&self, sender: String, generation: u64) {
        let weak = Rc::downgrade(&self.0);
        let lookup = self.0.lookup.clone();
        meridian_loop::spawn(async move {
            let pid = match zbus::names::BusName::try_from(sender.as_str()) {
                Ok(name) => lookup.get_connection_unix_process_id(name).await,
                Err(error) => Err(zbus::fdo::Error::InvalidArgs(error.to_string())),
            };
            let allowed = match pid {
                Ok(pid) => meridian_loop::off_thread(move || {
                    allow_pid_lookup(&Ok(pid), meridian_desktop::access::sandboxed)
                })
                .await
                .unwrap_or(false),
                Err(error) => allow_pid_lookup(&Err(error), |_| true),
            };
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let actions = Actions(shared);
            let (allowed, held) = actions
                .0
                .gate
                .borrow_mut()
                .finish_lookup(&sender, generation, allowed);
            for call in held {
                if allowed {
                    actions.reply(&call, actions.call_action(&call));
                } else {
                    actions.deny_action(&call);
                }
            }
        });
    }

    fn call_action(&self, call: &Message) -> Result<Return, Refusal> {
        let header = call.header();
        let method = header.member().map(MemberName::as_str).unwrap_or_default();
        match method {
            "Activate" => self.activate_call(call),
            "Describe" => self.describe_call(call),
            _ => Err((bus::error::UNKNOWN_METHOD, format!("no method {method}"))),
        }
    }

    fn activate_call(&self, call: &Message) -> Result<Return, Refusal> {
        let (name, mut values, _) =
            bus::args::<(String, Vec<OwnedValue>, HashMap<String, OwnedValue>)>(call)?;
        let parameter = {
            let actions = self.0.actions.borrow();
            let action = actions
                .get(&name)
                .ok_or_else(|| (bus::error::INVALID_ARGS, format!("no action {name}")))?;
            match (action.parameter, values.len()) {
                (None, 0) => None,
                (Some(signature), 1) if values[0].value_signature() == signature => values.pop(),
                _ => {
                    return Err((
                        bus::error::INVALID_ARGS,
                        format!("{name} takes {}", action.parameter.unwrap_or("nothing")),
                    ));
                }
            }
        };
        self.activate(&name, parameter);
        Ok(Return::empty())
    }

    fn describe_call(&self, call: &Message) -> Result<Return, Refusal> {
        let (name,) = bus::args::<(String,)>(call)?;
        let (enabled, parameter) = {
            let actions = self.0.actions.borrow();
            let action = actions
                .get(&name)
                .ok_or_else(|| (bus::error::INVALID_ARGS, format!("no action {name}")))?;
            (action.enabled, action.parameter)
        };
        let signature = match parameter {
            Some(signature) => Signature::try_from(signature)
                .expect("registered action parameter signatures are valid D-Bus signatures"),
            None => Signature::Unit,
        };
        Ok(Return::with(((
            enabled,
            signature,
            Vec::<OwnedValue>::new(),
        ),)))
    }
}

async fn answer(shared: Weak<Shared>, mut calls: MessageStream) {
    while let Some(call) = calls.next().await {
        let Ok(call) = call else {
            continue;
        };
        if call.message_type() != Type::MethodCall {
            continue;
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let actions = Actions(shared);
        let path = call.header().path().map(ToString::to_string);
        let object = path.as_deref().and_then(|path| {
            let objects = actions.0.objects.borrow();
            objects
                .get_key_value(path)
                .map(|(&path, (introspection, answer))| (path, *introspection, Rc::clone(answer)))
        });
        if let Some((path, introspection, answer)) = object {
            match bus::standard(&call, path, introspection) {
                Some(answered) => actions.reply(&call, answered),
                None => answer(&actions, call),
            }
        } else if let Some(answered) = bus::standard(&call, PATH, INTROSPECTION) {
            actions.reply(&call, answered);
        } else {
            actions.call_gated_action(call);
        }
    }
}

async fn watch_owners(shared: Weak<Shared>, owners: impl Stream<Item = bus::SignalEvent>) {
    let mut owners = pin!(owners);
    while let Some(event) = owners.next().await {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        match event {
            bus::SignalEvent::Overflow => shared.gate.borrow_mut().clear_cache(),
            bus::SignalEvent::Message(signal) => {
                if signal
                    .header()
                    .sender()
                    .is_none_or(|sender| sender.as_str() != "org.freedesktop.DBus")
                {
                    continue;
                }
                if let Some((name, old, new)) = bus::body::<(String, String, String)>(&signal)
                    && let Some(departed) = disconnected_sender(&name, &old, &new)
                {
                    shared.gate.borrow_mut().sender_disconnected(departed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
