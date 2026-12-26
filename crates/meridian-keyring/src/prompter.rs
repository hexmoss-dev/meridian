//! The keyring's side of the system prompter: a callback object the
//! prompter answers on, and the secret exchange that brings the password
//! back encrypted.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    pin::pin,
    rc::{Rc, Weak},
    time::Duration,
};

use futures_channel::{mpsc, oneshot};
use futures_util::{
    StreamExt,
    future::{Either, select},
};
use meridian_loop::bus::Outbox;
use zbus::{
    Connection, Message, Proxy,
    message::Flags,
    proxy::{CacheProperties, MethodFlags},
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    exchange::Exchange,
    service::{ACCESS_DENIED, Answer, Call, Daemon, Other, Refusal, Return},
    sys::Locked,
};

pub const NAME: &str = "org.gnome.keyring.SystemPrompter";
const PATH: &str = "/org/gnome/keyring/Prompter";
const INTERFACE: &str = "org.gnome.keyring.internal.Prompter";
const INTROSPECTION: &str = r#"<interface name="org.gnome.keyring.internal.Prompter.Callback">
    <method name="PromptReady">
      <arg name="reply" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="in"/>
      <arg name="exchange" type="s" direction="in"/>
    </method>
    <method name="PromptDone"/>
  </interface>"#;
const CALLBACK: &str = "org.gnome.keyring.internal.Prompter.Callback";
/// Only Meridian's prompter shows it: a third button, answered "other".
pub const OTHER_LABEL: &str = "meridian-other-label";
/// Bounded callback queue between the D-Bus loop and a running prompt.
const MAX_PROMPTER_EVENTS: usize = 16;
/// Maximum time to wait for `BeginPrompting` and the initial `PromptReady`.
const BEGIN_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum PrompterError {
    #[error("no system prompter is running")]
    Missing,
    #[error("the system prompter is sandboxed or cannot be verified")]
    Refused,
    #[error("the system prompter failed: {0}")]
    Bus(#[from] zbus::Error),
    #[error("the system prompter stopped")]
    Stopped,
    #[error("the system prompter's answer did not decrypt")]
    Exchange,
}

fn verify_prompter_pid(
    pid: &zbus::fdo::Result<u32>,
    is_sandboxed: impl FnOnce(u32) -> bool,
) -> Result<(), PrompterError> {
    let Ok(pid) = *pid else {
        return Err(PrompterError::Refused);
    };
    if is_sandboxed(pid) {
        return Err(PrompterError::Refused);
    }
    Ok(())
}

/// What a prompt says, by the names of the prompter's protocol.
#[derive(Default)]
pub struct Text {
    pub title: String,
    pub message: String,
    pub description: String,
    pub warning: String,
    pub continue_label: String,
    pub cancel_label: String,
    pub choice_label: String,
    pub choice_chosen: bool,
    /// A new password: asked twice.
    pub new_password: bool,
    pub other_label: String,
}

impl Text {
    fn properties(&self) -> HashMap<&'static str, Value<'_>> {
        let mut properties = HashMap::new();
        for (name, value) in [
            ("title", &self.title),
            ("message", &self.message),
            ("description", &self.description),
            ("warning", &self.warning),
            ("continue-label", &self.continue_label),
            ("cancel-label", &self.cancel_label),
            ("choice-label", &self.choice_label),
            (OTHER_LABEL, &self.other_label),
        ] {
            properties.insert(name, Value::from(value.as_str()));
        }
        properties.insert("choice-chosen", Value::from(self.choice_chosen));
        properties.insert("password-new", Value::from(self.new_password));
        properties
    }
}

pub enum Reply {
    Yes {
        password: Option<Locked>,
        choice: bool,
    },
    No,
    Other,
}

enum Event {
    Ready {
        reply: String,
        properties: HashMap<String, OwnedValue>,
        exchange: String,
    },
    Done,
}

pub struct Prompter {
    bus: Connection,
    outbox: Outbox,
    daemon: Weak<Daemon>,
    prompter: String,
    path: String,
    exchange: Exchange,
    events_tx: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
    cancel_tx: Rc<RefCell<Option<oneshot::Sender<()>>>>,
    stopped: Rc<Cell<bool>>,
}

impl Prompter {
    /// Asks the prompter for the screen, and waits until it gives it.
    pub async fn begin(daemon: &Rc<Daemon>, number: u64) -> Result<Self, PrompterError> {
        Self::begin_within(daemon, number, None, None, BEGIN_TIMEOUT).await
    }

    /// Asks the prompter for the screen while registering `stopper` before
    /// awaiting `BeginPrompting` and `PromptReady`.
    pub async fn begin_cancellable(
        daemon: &Rc<Daemon>,
        number: u64,
        stopper: &RefCell<Option<Stopper>>,
        cancelled: &Cell<bool>,
    ) -> Result<Self, PrompterError> {
        Self::begin_within(
            daemon,
            number,
            Some(stopper),
            Some(cancelled),
            BEGIN_TIMEOUT,
        )
        .await
    }

    pub(crate) async fn begin_within(
        daemon: &Rc<Daemon>,
        number: u64,
        stopper: Option<&RefCell<Option<Stopper>>>,
        cancelled: Option<&Cell<bool>>,
        timeout: Duration,
    ) -> Result<Self, PrompterError> {
        let bus = daemon.bus.clone();
        let dbus = zbus::fdo::DBusProxy::builder(&bus)
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let owner = dbus
            .get_name_owner(NAME.try_into().map_err(zbus::Error::from)?)
            .await
            .map_err(|_| PrompterError::Missing)?;
        if cancelled.is_some_and(Cell::get) {
            return Err(PrompterError::Stopped);
        }
        let pid = dbus
            .get_connection_unix_process_id(owner.as_ref().into())
            .await;
        let verified = match pid {
            Ok(pid) => meridian_loop::off_thread(move || {
                verify_prompter_pid(&Ok(pid), meridian_desktop::access::sandboxed).is_ok()
            })
            .await
            .unwrap_or(false),
            Err(error) => verify_prompter_pid(&Err(error), |_| true).is_ok(),
        };
        if !verified {
            tracing::warn!(owner = %owner, "refused sandboxed or unverified system prompter");
            return Err(PrompterError::Refused);
        }
        if cancelled.is_some_and(Cell::get) {
            return Err(PrompterError::Stopped);
        }
        let prompter = owner.to_string();
        let path = format!("/org/hexmoss/meridian/keyring/prompt/p{number}");
        let (events_tx, events, cancel_tx, cancel_recv) =
            register_callback(daemon, &path, &prompter);
        let mut this = Self {
            bus,
            outbox: daemon.outbox.clone(),
            daemon: Rc::downgrade(daemon),
            prompter,
            path,
            exchange: Exchange::new(),
            events_tx,
            events,
            cancel_tx,
            stopped: Rc::new(Cell::new(false)),
        };
        if let Some(slot) = stopper {
            slot.replace(Some(this.stopper()));
        }
        if cancelled.is_some_and(Cell::get) {
            return Err(PrompterError::Stopped);
        }
        let mut deadline = pin!(meridian_loop::sleep(timeout));
        let mut cancel_recv = pin!(cancel_recv);
        let wait_result = {
            let begin = pin!(async {
                this.call("BeginPrompting", &(this.object(),)).await?;
                match this.events.next().await {
                    Some(Event::Ready { exchange, .. }) => Ok(exchange),
                    _ => Err(PrompterError::Stopped),
                }
            });
            let abort = pin!(select(cancel_recv.as_mut(), deadline.as_mut()));
            match select(begin, abort).await {
                Either::Left((outcome, _)) => outcome,
                Either::Right(_) => Err(PrompterError::Stopped),
            }
        };
        let exchange = wait_result?;
        this.exchange
            .receive(&exchange)
            .map_err(|_| PrompterError::Exchange)?;
        Ok(this)
    }

    fn object(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(self.path.as_str()).expect("a valid object path")
    }

    async fn call<B>(&self, method: &str, arguments: &B) -> Result<(), PrompterError>
    where
        B: serde::Serialize + DynamicType,
    {
        ask(&self.bus, &self.prompter, method, arguments).await?;
        Ok(())
    }

    /// Asks for a password.
    pub async fn password(&mut self, text: &Text) -> Result<Reply, PrompterError> {
        self.perform("password", text).await
    }

    /// Asks for a yes or no.
    pub async fn confirm(&mut self, text: &Text) -> Result<Reply, PrompterError> {
        self.perform("confirm", text).await
    }

    async fn perform(&mut self, kind: &str, text: &Text) -> Result<Reply, PrompterError> {
        let exchange = self
            .exchange
            .send(None)
            .map_err(|_| PrompterError::Exchange)?;
        self.call(
            "PerformPrompt",
            &(self.object(), kind, text.properties(), exchange),
        )
        .await?;
        let Some(Event::Ready {
            reply,
            properties,
            exchange,
        }) = self.events.next().await
        else {
            self.stopped.set(true);
            return Err(PrompterError::Stopped);
        };
        let choice = properties
            .get("choice-chosen")
            .and_then(|chosen| bool::try_from(chosen).ok())
            .unwrap_or(text.choice_chosen);
        Ok(match reply.as_str() {
            "yes" => Reply::Yes {
                password: self
                    .exchange
                    .receive(&exchange)
                    .map_err(|_| PrompterError::Exchange)?,
                choice,
            },
            "other" => Reply::Other,
            _ => Reply::No,
        })
    }

    /// What stops this prompting from elsewhere, while the prompts wait.
    pub fn stopper(&self) -> Stopper {
        Stopper {
            outbox: self.outbox.clone(),
            prompter: self.prompter.clone(),
            path: self.path.clone(),
            events_tx: self.events_tx.clone(),
            cancel_tx: Rc::clone(&self.cancel_tx),
            stopped: Rc::clone(&self.stopped),
        }
    }

    /// Lets the screen go; the prompter takes the card down.
    pub fn stop(&mut self) {
        self.stopper().stop();
    }
}

impl Drop for Prompter {
    fn drop(&mut self) {
        self.stop();
        if let Some(daemon) = self.daemon.upgrade() {
            daemon.take_object(&self.path);
        }
    }
}

/// Stops a prompting; whatever waits on it hears it stopped.
pub struct Stopper {
    outbox: Outbox,
    prompter: String,
    path: String,
    events_tx: mpsc::Sender<Event>,
    cancel_tx: Rc<RefCell<Option<oneshot::Sender<()>>>>,
    stopped: Rc<Cell<bool>>,
}

impl Stopper {
    /// Asks the prompter to stop, before anything the daemon sends after:
    /// a client told its prompt completed finds the card already going.
    pub fn stop(&self) {
        if let Some(cancel) = self.cancel_tx.borrow_mut().take() {
            let _ = cancel.send(());
        }
        let mut events_tx = self.events_tx.clone();
        if self.stopped.replace(true) {
            let _ = events_tx.try_send(Event::Done);
            return;
        }
        let Ok(path) = OwnedObjectPath::try_from(self.path.as_str()) else {
            let _ = events_tx.try_send(Event::Done);
            return;
        };
        let message = Message::method_call(PATH, "StopPrompting")
            .and_then(|builder| builder.destination(self.prompter.as_str()))
            .and_then(|builder| builder.interface(INTERFACE))
            .and_then(|builder| builder.with_flags(Flags::NoAutoStart))
            .and_then(|builder| builder.with_flags(Flags::NoReplyExpected))
            .and_then(|builder| builder.build(&(path,)));
        match message {
            Ok(message) => self.outbox.send(message),
            Err(error) => tracing::warn!("cannot ask the prompter to stop: {error}"),
        }
        let _ = events_tx.try_send(Event::Done);
    }
}

type CallbackChannels = (
    mpsc::Sender<Event>,
    mpsc::Receiver<Event>,
    Rc<RefCell<Option<oneshot::Sender<()>>>>,
    oneshot::Receiver<()>,
);

fn register_callback(daemon: &Rc<Daemon>, path: &str, prompter: &str) -> CallbackChannels {
    let (sender, events) = mpsc::channel(MAX_PROMPTER_EVENTS);
    let events_tx = sender.clone();
    let (cancel_send, cancel_recv) = oneshot::channel();
    let cancel_tx = Rc::new(RefCell::new(Some(cancel_send)));
    let owner_cancel = Rc::clone(&cancel_tx);
    let owner_events = sender.clone();
    let heard = prompter.to_owned();
    let answer = move |call: &Call<'_>| -> Answer {
        if call.sender != heard {
            return Err(Refusal::new(
                ACCESS_DENIED,
                "only the system prompter answers here".to_owned(),
            ));
        }
        let event = match call.member {
            "PromptReady" => {
                let (reply, properties, exchange) =
                    call.args::<(String, HashMap<String, OwnedValue>, String)>()?;
                Event::Ready {
                    reply,
                    properties,
                    exchange,
                }
            }
            "PromptDone" => Event::Done,
            member => {
                return Err(Refusal::new(
                    crate::service::UNKNOWN_METHOD,
                    format!("no method {member}"),
                ));
            }
        };
        let _ = sender.clone().try_send(event);
        Ok(Return::empty())
    };
    daemon.put_object(
        path,
        Other {
            interface: CALLBACK,
            introspection: INTROSPECTION,
            answer: Rc::new(answer),
            owner: Some(prompter.to_owned()),
            on_owner_lost: Some(Rc::new(move || {
                if let Some(cancel) = owner_cancel.borrow_mut().take() {
                    let _ = cancel.send(());
                }
                let _ = owner_events.clone().try_send(Event::Done);
            })),
        },
    );
    (events_tx, events, cancel_tx, cancel_recv)
}

async fn ask<B>(bus: &Connection, prompter: &str, method: &str, arguments: &B) -> zbus::Result<()>
where
    B: serde::Serialize + DynamicType,
{
    let proxy: Proxy<'_> = zbus::proxy::Builder::new(bus)
        .destination(prompter)?
        .path(PATH)?
        .interface(INTERFACE)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    proxy
        .call_with_flags::<_, _, ()>(method, MethodFlags::NoAutoStart.into(), arguments)
        .await
        .map(drop)
}

#[cfg(test)]
mod tests;
