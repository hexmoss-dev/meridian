use std::{
    cell::Cell,
    collections::BTreeMap,
    io::{self, Read as _},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use meridian_locale::tr;

use crate::{
    agent::{self, Identity},
    crypto::Sealed,
    keyring::{Attributes, Draft},
    service::{Answer, Call, Daemon, LOGIN_ID, Other, Refusal, Return, reply_to},
    sys::Locked,
};

use super::proxy::exchange;

/// The schema of the passphrases kept in the login keyring.
pub const SCHEMA: &str = "org.hexmoss.meridian.keyring.SshKey";
/// What Settings shows of the ssh keys, on the daemon's connection.
pub const KEYRING_PATH: &str = "/org/hexmoss/meridian/Keyring";
pub const KEYRING: &str = "org.hexmoss.meridian.Keyring1";
const KEYRING_XML: &str = r#"<interface name="org.hexmoss.meridian.Keyring1">
  <method name="SshKeys"><arg type="a(ssb)" name="keys" direction="out"/></method>
  <method name="LockSshKey"><arg type="s" name="path" direction="in"/></method>
  <signal name="SshKeysChanged"/>
</interface>"#;

const MAX_KEYS: usize = 64;
pub(super) const MAX_PUBLIC_KEY: u64 = 16 * 1024;
/// Caps concurrent off-thread `Keyring1` SSH D-Bus tasks so repeated calls
/// cannot exhaust worker threads or file descriptors.
pub(super) const MAX_CONCURRENT_SSH_CALLS: usize = 8;

/// A key in `~/.ssh`: its private file, and what its `.pub` says.
#[derive(Debug, Clone)]
pub struct Key {
    pub path: PathBuf,
    pub identity: Identity,
}

impl Key {
    /// What the user knows it by: its comment, or else its file's name.
    pub fn name(&self) -> String {
        std::str::from_utf8(&self.identity.comment)
            .ok()
            .filter(|comment| !comment.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                self.path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default()
    }
}

fn read_public_key(path: &Path) -> Option<String> {
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::NOFOLLOW,
        rustix::fs::Mode::empty(),
    )
    .ok()?;
    let file = std::fs::File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_PUBLIC_KEY {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_PUBLIC_KEY + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_PUBLIC_KEY {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Every key in `directory` with a `.pub` beside it.
pub fn keys(directory: &Path) -> Vec<Key> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut keys: Vec<Key> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let public = entry.path();
            let private = PathBuf::from(public.to_str()?.strip_suffix(".pub")?);
            if !private.is_file() {
                return None;
            }
            let text = read_public_key(&public)?;
            Some(Key {
                identity: agent::parse_public_key(&text)?,
                path: private,
            })
        })
        .take(MAX_KEYS)
        .collect();
    keys.sort_by(|one, other| one.path.cmp(&other.path));
    keys
}

/// The keys the agent holds, asked over a connection of its own.
pub fn held(socket: &Path) -> Option<Vec<Identity>> {
    let mut agent = UnixStream::connect(socket).ok()?;
    agent.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    agent.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    let answer = exchange(&mut agent, &[agent::REQUEST_IDENTITIES]).ok()?;
    agent::parse_identities(&answer)
}

pub(super) fn key_to_load(agent_socket: &Path, keys_dir: &Path, blob: &[u8]) -> Option<Key> {
    if held(agent_socket).is_some_and(|held| held.iter().any(|key| key.blob == blob)) {
        return None;
    }
    keys(keys_dir)
        .into_iter()
        .find(|key| key.identity.blob == blob)
}

fn list_keys(keys_dir: &Path, agent: &Path) -> Vec<(String, String, bool)> {
    let held = held(agent).unwrap_or_default();
    keys(keys_dir)
        .into_iter()
        .map(|key| {
            let loaded = held
                .iter()
                .any(|identity| identity.blob == key.identity.blob);
            (key.path.to_string_lossy().into_owned(), key.name(), loaded)
        })
        .collect()
}

pub(super) struct SshCallGuard(Rc<Cell<usize>>);

impl SshCallGuard {
    pub(super) fn acquire(active: &Rc<Cell<usize>>) -> Option<Self> {
        let current = active.get();
        if current >= MAX_CONCURRENT_SSH_CALLS {
            return None;
        }
        active.set(current + 1);
        Some(Self(Rc::clone(active)))
    }
}

impl Drop for SshCallGuard {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

fn spawn_lock_ssh_key(
    keys: PathBuf,
    agent: PathBuf,
    outbox: meridian_loop::bus::Outbox,
    message: zbus::Message,
    path: String,
    guard: SshCallGuard,
) {
    meridian_loop::spawn(async move {
        let _guard = guard;
        let answer =
            match meridian_loop::off_thread(move || lock_key(&keys, &agent, Some(&path))).await {
                Ok(Ok(())) => {
                    outbox.signal(KEYRING_PATH, KEYRING, "SshKeysChanged", &());
                    Ok(Return::empty())
                }
                Ok(Err(error)) => Err(Refusal::new(
                    "org.freedesktop.DBus.Error.Failed",
                    error.to_string(),
                )),
                Err(_) => Err(Refusal::new(
                    "org.freedesktop.DBus.Error.Failed",
                    "could not lock ssh key".to_owned(),
                )),
            };
        reply_to(&outbox, &message, answer);
    });
}

fn spawn_list_ssh_keys(
    keys: PathBuf,
    agent: PathBuf,
    outbox: meridian_loop::bus::Outbox,
    message: zbus::Message,
    guard: SshCallGuard,
) {
    meridian_loop::spawn(async move {
        let _guard = guard;
        let answer = match meridian_loop::off_thread(move || list_keys(&keys, &agent)).await {
            Ok(listed) => Ok(Return::with((listed,))),
            Err(_) => Err(Refusal::new(
                "org.freedesktop.DBus.Error.Failed",
                "could not list ssh keys".to_owned(),
            )),
        };
        reply_to(&outbox, &message, answer);
    });
}

pub(super) fn export_keys(daemon: &Daemon, keys: &Path, agent: &Path) {
    let (keys, agent, outbox) = (keys.to_owned(), agent.to_owned(), daemon.outbox.clone());
    let active = Rc::new(Cell::new(0usize));
    let answer = move |call: &Call<'_>| -> Answer {
        if !call.caller.is_session() {
            return Err(Refusal::new(
                crate::service::ACCESS_DENIED,
                "sandboxed applications cannot access org.hexmoss.meridian.Keyring1".to_owned(),
            ));
        }
        match call.member {
            "LockSshKey" => {
                let (path,) = call.args::<(String,)>()?;
                let Some(guard) = SshCallGuard::acquire(&active) else {
                    return Err(Refusal::new(
                        "org.freedesktop.DBus.Error.LimitsExceeded",
                        format!("at most {MAX_CONCURRENT_SSH_CALLS} SSH key requests may run"),
                    ));
                };
                spawn_lock_ssh_key(
                    keys.clone(),
                    agent.clone(),
                    outbox.clone(),
                    call.message.clone(),
                    path,
                    guard,
                );
                Ok(Return::deferred())
            }
            "SshKeys" => {
                let Some(guard) = SshCallGuard::acquire(&active) else {
                    return Err(Refusal::new(
                        "org.freedesktop.DBus.Error.LimitsExceeded",
                        format!("at most {MAX_CONCURRENT_SSH_CALLS} SSH key requests may run"),
                    ));
                };
                spawn_list_ssh_keys(
                    keys.clone(),
                    agent.clone(),
                    outbox.clone(),
                    call.message.clone(),
                    guard,
                );
                Ok(Return::deferred())
            }
            member => Err(Refusal::new(
                "org.freedesktop.DBus.Error.UnknownMethod",
                format!("no method {member}"),
            )),
        }
    };
    daemon.put_object(
        KEYRING_PATH,
        Other {
            interface: KEYRING,
            introspection: KEYRING_XML,
            answer: Rc::new(answer),
            owner: None,
            on_owner_lost: None,
        },
    );
}

fn attributes_of(key: &Key) -> Attributes {
    BTreeMap::from([
        ("xdg:schema".to_owned(), SCHEMA.to_owned()),
        (
            "fingerprint".to_owned(),
            agent::fingerprint(&key.identity.blob),
        ),
    ])
}

pub(super) fn kept_passphrase(daemon: &Daemon, key: &Key) -> Option<Locked> {
    let attributes = attributes_of(key);
    daemon
        .with_keyring(LOGIN_ID, |keyring| {
            if keyring.is_locked() {
                return None;
            }
            let id = *keyring.search(&attributes).first()?;
            Some(keyring.item(id)?.secret.reveal())
        })
        .flatten()
}

pub(super) fn keep_passphrase(daemon: &Rc<Daemon>, key: &Key, passphrase: &[u8]) {
    let draft = Draft {
        label: tr!("ssh-key-name", name = &key.name()),
        attributes: attributes_of(key),
        content_type: "text/plain".to_owned(),
        secret: Sealed::new(passphrase),
    };
    if let Err(error) = daemon.put_item(LOGIN_ID, draft, true) {
        tracing::warn!(
            "cannot keep the passphrase of {}: {error}",
            key.path.display()
        );
    }
}

#[derive(Debug, thiserror::Error)]
enum LockKeyError {
    #[error("LockSshKey takes the key's path")]
    NoPath,
    #[error("no key at {0}")]
    NoKey(String),
    #[error(transparent)]
    Agent(#[from] io::Error),
    #[error("the agent did not answer for {0}")]
    NoAnswer(String),
}

/// Has the agent at `agent` let go of the key at `path` in `keys`, so that
/// it is asked for again on its next use.
fn lock_key(keys: &Path, agent: &Path, path: Option<&str>) -> Result<(), LockKeyError> {
    let path = path.ok_or(LockKeyError::NoPath)?;
    let key = self::keys(keys)
        .into_iter()
        .find(|key| key.path.as_os_str() == path)
        .ok_or_else(|| LockKeyError::NoKey(path.to_owned()))?;
    let Ok(mut stream) = UnixStream::connect(agent) else {
        // No agent, nothing unlocked.
        return Ok(());
    };
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let answer = exchange(&mut stream, &agent::remove_identity(&key.identity.blob))?;
    // A key the agent does not hold is locked already.
    match answer.first() {
        Some(&agent::SUCCESS | &agent::FAILURE) => Ok(()),
        _ => Err(LockKeyError::NoAnswer(path.to_owned())),
    }
}
