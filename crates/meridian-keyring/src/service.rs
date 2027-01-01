//! The Secret Service on the session bus: the service object, a
//! collection object for each keyring and alias, an item object for each
//! item, and the sessions and prompts clients open.

mod collection;
mod item;
mod session;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fmt::Write as _,
    rc::Rc,
};

use futures_util::StreamExt;
use meridian_loop::{Task, bus::Outbox};
use serde::{Serialize, de::DeserializeOwned};
use zbus::{
    Connection, DynamicType, MessageStream, OwnedObjectPath, OwnedVariant,
    message::{self, Message},
};

pub use self::collection::{collection_path, item_path, object_path, object_paths};
pub use self::session::Caller;

use self::item::text_property;
use crate::{
    keyring::{Attributes, Keyring, KeyringError},
    prompt::{Action, Prompt},
    sessions::Session,
    store::Store,
};

pub const NAME: &str = "org.freedesktop.secrets";
pub const ROOT: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const SESSION: &str = "org.freedesktop.Secret.Session";
pub const PROMPT: &str = "org.freedesktop.Secret.Prompt";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
const PEER: &str = "org.freedesktop.DBus.Peer";

const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";
const NO_SESSION: &str = "org.freedesktop.Secret.Error.NoSession";
const NO_SUCH_OBJECT: &str = "org.freedesktop.Secret.Error.NoSuchObject";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const NOT_SUPPORTED: &str = "org.freedesktop.DBus.Error.NotSupported";
const FAILED: &str = "org.freedesktop.DBus.Error.Failed";
const LIMITS_EXCEEDED: &str = "org.freedesktop.DBus.Error.LimitsExceeded";
pub const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";
const UNKNOWN_INTERFACE: &str = "org.freedesktop.DBus.Error.UnknownInterface";
pub const ACCESS_DENIED: &str = "org.freedesktop.DBus.Error.AccessDenied";

/// The collection that lives in memory only, and its alias.
pub const SESSION_ID: &str = "session";
pub const DEFAULT_ALIAS: &str = "default";
pub const LOGIN_ID: &str = "login";

const MAX_SESSIONS: usize = 64;
// Caps total open Secret Service sessions across all callers to bound locked
// session key pages.
const MAX_TOTAL_SESSIONS: usize = 256;
const MAX_PROMPTS: usize = 16;
// Caps total pending prompts across all callers to bound bus objects.
const MAX_TOTAL_PROMPTS: usize = 64;
const MAX_PENDING_CALLS: usize = 64;
/// Attribute tagging items owned by a sandboxed app on `org.freedesktop.secrets`.
pub const APP_ATTRIBUTE: &str = "org.hexmoss.meridian.app_id";

const INTROSPECTION: &str = r#"<node>
<interface name="org.freedesktop.Secret.Service">
  <property name="Collections" type="ao" access="read"/>
  <method name="OpenSession">
    <arg name="algorithm" type="s" direction="in"/><arg name="input" type="v" direction="in"/>
    <arg name="output" type="v" direction="out"/><arg name="result" type="o" direction="out"/>
  </method>
  <method name="CreateCollection">
    <arg name="properties" type="a{sv}" direction="in"/><arg name="alias" type="s" direction="in"/>
    <arg name="collection" type="o" direction="out"/><arg name="prompt" type="o" direction="out"/>
  </method>
  <method name="SearchItems">
    <arg name="attributes" type="a{ss}" direction="in"/>
    <arg name="unlocked" type="ao" direction="out"/><arg name="locked" type="ao" direction="out"/>
  </method>
  <method name="Unlock">
    <arg name="objects" type="ao" direction="in"/>
    <arg name="unlocked" type="ao" direction="out"/><arg name="prompt" type="o" direction="out"/>
  </method>
  <method name="Lock">
    <arg name="objects" type="ao" direction="in"/>
    <arg name="locked" type="ao" direction="out"/><arg name="Prompt" type="o" direction="out"/>
  </method>
  <method name="LockService"/>
  <method name="ChangeLock">
    <arg name="collection" type="o" direction="in"/><arg name="prompt" type="o" direction="out"/>
  </method>
  <method name="GetSecrets">
    <arg name="items" type="ao" direction="in"/><arg name="session" type="o" direction="in"/>
    <arg name="secrets" type="a{o(oayays)}" direction="out"/>
  </method>
  <method name="ReadAlias">
    <arg name="name" type="s" direction="in"/><arg name="collection" type="o" direction="out"/>
  </method>
  <method name="SetAlias">
    <arg name="name" type="s" direction="in"/><arg name="collection" type="o" direction="in"/>
  </method>
  <signal name="CollectionCreated"><arg name="collection" type="o"/></signal>
  <signal name="CollectionDeleted"><arg name="collection" type="o"/></signal>
  <signal name="CollectionChanged"><arg name="collection" type="o"/></signal>
</interface>
<interface name="org.freedesktop.Secret.Collection">
  <property name="Items" type="ao" access="read"/>
  <property name="Label" type="s" access="readwrite"/>
  <property name="Locked" type="b" access="read"/>
  <property name="Created" type="t" access="read"/>
  <property name="Modified" type="t" access="read"/>
  <method name="Delete"><arg name="prompt" type="o" direction="out"/></method>
  <method name="SearchItems">
    <arg name="attributes" type="a{ss}" direction="in"/><arg name="results" type="ao" direction="out"/>
  </method>
  <method name="CreateItem">
    <arg name="properties" type="a{sv}" direction="in"/><arg name="secret" type="(oayays)" direction="in"/>
    <arg name="replace" type="b" direction="in"/>
    <arg name="item" type="o" direction="out"/><arg name="prompt" type="o" direction="out"/>
  </method>
  <signal name="ItemCreated"><arg name="item" type="o"/></signal>
  <signal name="ItemDeleted"><arg name="item" type="o"/></signal>
  <signal name="ItemChanged"><arg name="item" type="o"/></signal>
</interface>
<interface name="org.freedesktop.Secret.Item">
  <property name="Locked" type="b" access="read"/>
  <property name="Attributes" type="a{ss}" access="readwrite"/>
  <property name="Label" type="s" access="readwrite"/>
  <property name="Type" type="s" access="readwrite"/>
  <property name="Created" type="t" access="read"/>
  <property name="Modified" type="t" access="read"/>
  <method name="Delete"><arg name="Prompt" type="o" direction="out"/></method>
  <method name="GetSecret">
    <arg name="session" type="o" direction="in"/><arg name="secret" type="(oayays)" direction="out"/>
  </method>
  <method name="SetSecret"><arg name="secret" type="(oayays)" direction="in"/></method>
</interface>
<interface name="org.freedesktop.Secret.Session">
  <method name="Close"/>
</interface>
<interface name="org.freedesktop.Secret.Prompt">
  <method name="Prompt"><arg name="window_id" type="s" direction="in"/></method>
  <method name="Dismiss"/>
  <signal name="Completed"><arg name="dismissed" type="b"/><arg name="result" type="v"/></signal>
</interface>
</node>"#;
const STANDARD_INTERFACES: &str = r#"<interface name="org.freedesktop.DBus.Properties">
  <method name="Get">
    <arg name="interface" type="s" direction="in"/><arg name="name" type="s" direction="in"/>
    <arg name="value" type="v" direction="out"/>
  </method>
  <method name="GetAll">
    <arg name="interface" type="s" direction="in"/>
    <arg name="properties" type="a{sv}" direction="out"/>
  </method>
  <method name="Set">
    <arg name="interface" type="s" direction="in"/><arg name="name" type="s" direction="in"/>
    <arg name="value" type="v" direction="in"/>
  </method>
  <signal name="PropertiesChanged">
    <arg name="interface" type="s"/><arg name="changed" type="a{sv}"/>
    <arg name="invalidated" type="as"/>
  </signal>
</interface>
<interface name="org.freedesktop.DBus.Introspectable">
  <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
</interface>
<interface name="org.freedesktop.DBus.Peer">
  <method name="Ping"/>
  <method name="GetMachineId"><arg name="id" type="s" direction="out"/></method>
</interface>
"#;

/// Why a keyring or an alias was not made, changed or saved.
#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    #[error("the session alias cannot be changed")]
    SessionAlias,
    #[error("cannot save the aliases: {0}")]
    Aliases(#[source] std::io::Error),
    #[error("the keyring could not be saved: {0}")]
    Save(#[source] std::io::Error),
    #[error("cannot put the old keyring aside: {0}")]
    SetAside(#[source] std::io::Error),
    #[error("the key derivation did not finish")]
    Derivation,
    #[error("too many key derivations are running")]
    Busy,
    #[error("the keyring {0} is locked")]
    Locked(String),
    #[error("the keyring {0} is gone")]
    Gone(String),
    #[error("the keyring {0} already exists")]
    Exists(String),
    #[error("there is no login password to start over with")]
    NoLoginPassword,
    #[error(transparent)]
    Keyring(#[from] KeyringError),
    #[error(transparent)]
    Format(#[from] crate::format::FormatError),
}

/// An object a path names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Collection(String),
    Item(String, u32),
}

/// An object another part of the daemon puts on the bus: its interface,
/// how it introspects, and what answers its calls.
pub struct Other {
    pub interface: &'static str,
    pub introspection: &'static str,
    pub answer: Rc<dyn Fn(&Call<'_>) -> Answer>,
    pub owner: Option<String>,
    pub on_owner_lost: Option<Rc<dyn Fn()>>,
}

/// A method call, as the daemon is handed it.
pub struct Call<'a> {
    pub sender: &'a str,
    pub caller: &'a Caller,
    pub path: &'a str,
    pub member: &'a str,
    pub message: &'a Message,
}

impl Call<'_> {
    /// The call's arguments, as `T`.
    pub fn args<T: DeserializeOwned + zbus::Type>(&self) -> Result<T, Refusal> {
        self.message.body().deserialize::<T>().map_err(|_| {
            Refusal::new(
                INVALID_ARGS,
                format!(
                    "{} is not {}",
                    self.message.body().signature(),
                    T::SIGNATURE
                ),
            )
        })
    }
}

/// The objects come and go with keyrings, items, sessions and prompts,
/// and are not registered one by one: every method call is read on the
/// loop's thread and answered by the daemon, which looks up what its path
/// names, as do the standard interfaces every object has. Replies and
/// signals go out in the order they are made.
pub struct Daemon {
    pub bus: Connection,
    pub outbox: Outbox,
    pub store: Store,
    pub keyrings: RefCell<Vec<Keyring>>,
    creating: RefCell<BTreeSet<String>>,
    pub(crate) control_turn: futures_util::lock::Mutex<()>,
    aliases: RefCell<Vec<(String, String)>>,
    sessions: RefCell<Vec<Session>>,
    opening_sessions: RefCell<Vec<Rc<session::OpeningSession>>>,
    pub prompts: RefCell<Vec<Rc<Prompt>>>,
    next: Cell<u64>,
    exported: RefCell<BTreeMap<String, &'static str>>,
    others: RefCell<BTreeMap<String, Other>>,
    tasks: RefCell<Vec<Task>>,
    /// The password the login gave that did not unlock the login keyring:
    /// its password was changed elsewhere, and the old one is asked for to
    /// wrap it again with this.
    pub login_password: RefCell<Option<crate::sys::Locked>>,
    /// Wrong passwords in a row, by keyring, for backing off.
    pub failures: RefCell<HashMap<String, u32>>,
    /// In-flight Argon2id KDF unlock/verify operations, capped to bound RAM use.
    pub unlocking: Cell<usize>,
    callers: RefCell<HashMap<String, Caller>>,
    looking_up: RefCell<meridian_desktop::access::Lookups>,
    pending: RefCell<HashMap<String, VecDeque<Message>>>,
}

impl Daemon {
    pub fn start(bus: Connection, store: Store) -> Rc<Self> {
        let mut keyrings = store.load();
        keyrings.push(Keyring::session());
        let mut aliases = store.aliases();
        aliases.retain(|(name, _)| name != SESSION_ID);
        if !aliases.iter().any(|(name, _)| name == DEFAULT_ALIAS)
            && keyrings.iter().any(|keyring| keyring.id() == LOGIN_ID)
        {
            aliases.push((DEFAULT_ALIAS.to_owned(), LOGIN_ID.to_owned()));
        }
        // Read from now on, so that no call made once the name is taken
        // is missed.
        let calls = MessageStream::from(&bus);
        let daemon = Rc::new(Self {
            outbox: Outbox::new(&bus),
            bus,
            store,
            keyrings: RefCell::new(keyrings),
            creating: RefCell::default(),
            control_turn: futures_util::lock::Mutex::new(()),
            aliases: RefCell::new(aliases),
            sessions: RefCell::default(),
            opening_sessions: RefCell::default(),
            prompts: RefCell::default(),
            next: Cell::new(1),
            exported: RefCell::default(),
            others: RefCell::default(),
            tasks: RefCell::default(),
            login_password: RefCell::default(),
            failures: RefCell::default(),
            unlocking: Cell::new(0),
            callers: RefCell::default(),
            looking_up: RefCell::default(),
            pending: RefCell::default(),
        });
        daemon.sync_objects();
        let weak = Rc::downgrade(&daemon);
        let answering = Task::start(async move {
            let mut calls = calls;
            while let Some(message) = calls.next().await {
                let Some(daemon) = weak.upgrade() else {
                    return;
                };
                if let Ok(message) = message {
                    daemon.dispatch(&message);
                }
            }
        });
        daemon.tasks.borrow_mut().push(answering);
        daemon.follow_clients();
        daemon
    }

    /// Puts another part's object at `path`.
    pub fn put_object(&self, path: &str, object: Other) {
        self.others.borrow_mut().insert(path.to_owned(), object);
    }

    pub fn take_object(&self, path: &str) {
        self.others.borrow_mut().remove(path);
    }

    fn cancel_owner(&self, owner: &str) {
        let mut callbacks = Vec::new();
        self.others.borrow_mut().retain(|_, object| {
            if object.owner.as_deref() == Some(owner) {
                if let Some(cancel) = object.on_owner_lost.clone() {
                    callbacks.push(cancel);
                }
                return false;
            }
            true
        });
        for cancel in callbacks {
            cancel();
        }
    }

    fn interface_at(&self, path: &str) -> Option<&'static str> {
        if path == ROOT {
            return Some(SERVICE);
        }
        if let Some(interface) = self.exported.borrow().get(path) {
            return Some(interface);
        }
        if self
            .sessions
            .borrow()
            .iter()
            .any(|session| session.path == path)
        {
            return Some(SESSION);
        }
        if self
            .prompts
            .borrow()
            .iter()
            .any(|prompt| prompt.path == path)
        {
            return Some(PROMPT);
        }
        self.others.borrow().get(path).map(|other| other.interface)
    }

    pub fn fresh_number(&self) -> u64 {
        let number = self.next.get();
        self.next.set(number + 1);
        number
    }

    pub fn emit<B: Serialize + DynamicType>(
        &self,
        path: &str,
        interface: &str,
        signal: &str,
        arguments: &B,
    ) {
        self.outbox.signal(path, interface, signal, arguments);
    }

    fn dispatch_as(self: &Rc<Self>, message: &Message, caller: &Caller) {
        let header = message.header();
        let (Some(path), Some(member)) = (header.path(), header.member()) else {
            return;
        };
        let interface = header
            .interface()
            .map_or("", |interface| interface.as_str());
        let call = Call {
            sender: header.sender().map_or("", |sender| sender.as_str()),
            caller,
            path: path.as_str(),
            member: member.as_str(),
            message,
        };
        // A panic answering a call would end the daemon; the client gets
        // an error instead.
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.answer(interface, &call)
        }))
        .unwrap_or_else(|_| {
            Err(Refusal::new(
                FAILED,
                format!("{interface}.{member} failed in the keyring"),
            ))
        });
        reply_to(&self.outbox, message, answer);
    }

    fn answer(self: &Rc<Self>, interface: &str, call: &Call<'_>) -> Answer {
        match interface {
            PEER => peer(call.member),
            INTROSPECTABLE if call.member == "Introspect" => Ok(Return::with((self.introspect(
                call.path,
                call.caller,
                call.sender,
            )?,))),
            PROPERTIES => self.properties_call(call),
            _ => {
                let at = self.interface_at(call.path).ok_or_else(|| {
                    Refusal::new(UNKNOWN_OBJECT, format!("no object {}", call.path))
                })?;
                if !interface.is_empty() && interface != at {
                    return Err(Refusal::new(
                        UNKNOWN_INTERFACE,
                        format!("no interface {interface} at {}", call.path),
                    ));
                }
                match at {
                    SERVICE => self.service_call(call),
                    COLLECTION => self.collection_call(call),
                    ITEM => self.item_call(call),
                    SESSION => self.session_call(call),
                    PROMPT => self.prompt_call(call),
                    _ => {
                        let answer = self
                            .others
                            .borrow()
                            .get(call.path)
                            .map(|other| Rc::clone(&other.answer));
                        answer.map_or_else(|| Err(no_such_object(call.path)), |answer| answer(call))
                    }
                }
            }
        }
    }

    fn introspect(&self, path: &str, caller: &Caller, sender: &str) -> Result<String, Refusal> {
        let app_id = caller.sandbox_app()?;
        let mut xml = String::from(
            "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n\
             \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n",
        );
        if self.path_visible_to(path, app_id, sender)
            && let Some(interface) = self.interface_at(path)
        {
            xml.push_str(STANDARD_INTERFACES);
            let own = self
                .others
                .borrow()
                .get(path)
                .map(|other| other.introspection)
                .or_else(|| interface_xml(INTROSPECTION, interface));
            if let Some(own) = own {
                xml.push_str(own);
                xml.push('\n');
            }
        }
        for child in self.children(path, app_id, sender) {
            let _ = writeln!(xml, "<node name=\"{child}\"/>");
        }
        xml.push_str("</node>\n");
        Ok(xml)
    }

    fn path_visible_to(&self, path: &str, app_id: Option<&str>, sender: &str) -> bool {
        let Some(app_id) = app_id else {
            return true;
        };
        if let Some(Target::Item(id, number)) = self.resolve(path) {
            return self.item_owned_by(&id, number, app_id);
        }
        if let Some(session) = self
            .sessions
            .borrow()
            .iter()
            .find(|session| session.path == path)
        {
            return session.sender == sender;
        }
        if let Some(prompt) = self
            .prompts
            .borrow()
            .iter()
            .find(|prompt| prompt.path == path)
        {
            return prompt.sender == sender;
        }
        if let Some(other) = self.others.borrow().get(path) {
            return other.owner.as_deref() == Some(sender);
        }
        true
    }

    fn children(&self, path: &str, app_id: Option<&str>, sender: &str) -> BTreeSet<String> {
        let mut paths = vec![ROOT.to_owned()];
        paths.extend(
            self.exported
                .borrow()
                .keys()
                .filter(|known| match (app_id, self.resolve(known)) {
                    (Some(app_id), Some(Target::Item(id, number))) => {
                        self.item_owned_by(&id, number, app_id)
                    }
                    _ => true,
                })
                .cloned(),
        );
        paths.extend(
            self.sessions
                .borrow()
                .iter()
                .filter(|session| app_id.is_none() || session.sender == sender)
                .map(|session| session.path.clone()),
        );
        paths.extend(
            self.prompts
                .borrow()
                .iter()
                .filter(|prompt| app_id.is_none() || prompt.sender == sender)
                .map(|prompt| prompt.path.clone()),
        );
        paths.extend(
            self.others
                .borrow()
                .iter()
                .filter(|(_, other)| app_id.is_none() || other.owner.as_deref() == Some(sender))
                .map(|(known, _)| known.clone()),
        );
        let prefix = if path == "/" {
            "/".to_owned()
        } else {
            format!("{path}/")
        };
        paths
            .iter()
            .filter_map(|known| known.strip_prefix(&prefix))
            .filter_map(|rest| rest.split('/').next())
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    fn service_call(self: &Rc<Self>, call: &Call<'_>) -> Answer {
        let sender = call.sender;
        let app_id = call.caller.sandbox_app()?;
        match call.member {
            "OpenSession" => {
                let (algorithm, input) = call.args::<(String, OwnedVariant)>()?;
                self.open_session(sender, &algorithm, &input, call.message)
            }
            "CreateCollection" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                let (properties, alias) = call.args::<(HashMap<String, OwnedVariant>, String)>()?;
                let label = text_property(&properties, &format!("{COLLECTION}.Label"));
                self.create_collection(sender, label, alias)
            }
            "SearchItems" => {
                let (mut attributes,) = call.args::<(Attributes,)>()?;
                if let Some(app_id) = app_id {
                    attributes.insert(APP_ATTRIBUTE.to_owned(), app_id.to_owned());
                }
                Ok(Return::with(self.search_all(&attributes)))
            }
            "Unlock" => {
                let (objects,) = call.args::<(Vec<OwnedObjectPath>,)>()?;
                if objects.len() > crate::format::MAX_ITEMS {
                    return Err(Refusal::new(
                        INVALID_ARGS,
                        format!(
                            "at most {} objects may be unlocked at once",
                            crate::format::MAX_ITEMS
                        ),
                    ));
                }
                let objects: Vec<String> = objects
                    .iter()
                    .map(|path| path.as_str().to_owned())
                    .filter(|path| match (app_id, self.resolve(path)) {
                        (Some(app_id), Some(Target::Item(id, number))) => {
                            self.item_owned_by(&id, number, app_id)
                        }
                        _ => true,
                    })
                    .collect();
                self.unlock(sender, objects)
            }
            "Lock" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                let (objects,) = call.args::<(Vec<OwnedObjectPath>,)>()?;
                self.lock_objects(&objects)
            }
            "LockService" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                let ids: Vec<String> = self
                    .keyrings
                    .borrow()
                    .iter()
                    .map(|keyring| keyring.id().to_owned())
                    .collect();
                for id in ids {
                    self.lock_keyring(&id);
                }
                Ok(Return::empty())
            }
            "ChangeLock" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                let (collection,) = call.args::<(OwnedObjectPath,)>()?;
                match self.resolve(collection.as_str()) {
                    Some(Target::Collection(id)) if id != SESSION_ID => {
                        let prompt = self.new_prompt(sender, Action::ChangePassword { id })?;
                        Ok(Return::with((object_path(&prompt),)))
                    }
                    _ => Err(no_such_object(collection.as_str())),
                }
            }
            "GetSecrets" => {
                let (items, session) = call.args::<(Vec<OwnedObjectPath>, OwnedObjectPath)>()?;
                self.get_secrets(sender, app_id, &items, session.as_str())
            }
            "ReadAlias" => {
                let (name,) = call.args::<(String,)>()?;
                let path = self
                    .alias(&name)
                    .map_or_else(|| "/".to_owned(), |id| collection_path(&id));
                Ok(Return::with((object_path(&path),)))
            }
            "SetAlias" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                let (name, collection) = call.args::<(String, OwnedObjectPath)>()?;
                self.set_alias_call(&name, collection.as_str())
            }
            method => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {method}"))),
        }
    }
}

pub struct Refusal {
    name: &'static str,
    message: String,
}

impl Refusal {
    pub fn new(name: &'static str, message: String) -> Self {
        Self { name, message }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

pub type Answer = Result<Return, Refusal>;

enum ReturnKind {
    Ready(Box<dyn FnOnce(message::Builder<'_>) -> zbus::Result<Message>>),
    Deferred,
}

/// What a call is answered with, made into the reply once it is sent.
pub struct Return(ReturnKind);

impl Return {
    pub fn empty() -> Self {
        Self::with(())
    }

    pub fn with<B: Serialize + DynamicType + 'static>(body: B) -> Self {
        Self(ReturnKind::Ready(Box::new(move |builder| {
            builder.build(&body)
        })))
    }

    pub fn deferred() -> Self {
        Self(ReturnKind::Deferred)
    }
}

/// Sends `answer` as the D-Bus reply to `message` unless it is deferred or expects no reply.
pub fn reply_to(outbox: &Outbox, message: &Message, answer: Answer) {
    let header = message.header();
    if header
        .primary()
        .flags()
        .contains(message::Flags::NO_REPLY_EXPECTED)
    {
        return;
    }
    let reply = match answer {
        Ok(Return(ReturnKind::Ready(build))) => build(Message::method_return(&header)),
        Ok(Return(ReturnKind::Deferred)) => return,
        Err(refusal) => Message::error(&header, refusal.name).build(&(refusal.message,)),
    };
    match reply {
        Ok(reply) => outbox.send(reply),
        Err(error) => tracing::warn!(
            "cannot answer {}.{}: {error}",
            header.interface().map_or("", |name| name.as_str()),
            header.member().map_or("", |name| name.as_str()),
        ),
    }
}

fn peer(member: &str) -> Answer {
    match member {
        "Ping" => Ok(Return::empty()),
        "GetMachineId" => meridian_loop::bus::machine_id()
            .map(|id| Return::with((id,)))
            .ok_or_else(|| Refusal::new(FAILED, "no machine id".to_owned())),
        member => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {member}"))),
    }
}

fn interface_xml(introspection: &'static str, name: &str) -> Option<&'static str> {
    let start = introspection.find(&format!("<interface name=\"{name}\">"))?;
    let length = introspection[start..].find("</interface>")? + "</interface>".len();
    Some(&introspection[start..start + length])
}

fn no_such_object(path: &str) -> Refusal {
    Refusal::new(NO_SUCH_OBJECT, format!("no object {path}"))
}

fn access_denied() -> Refusal {
    Refusal::new(
        ACCESS_DENIED,
        "sandboxed application cannot access this keyring object".to_owned(),
    )
}

#[cfg(test)]
mod tests;
