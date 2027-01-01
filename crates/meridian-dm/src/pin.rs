//! The PIN that unlocks a session's lock screen. mdm keeps it hashed, for
//! each person in a file only root reads, and checks it over its socket
//! for the uid the kernel says the caller runs as, never another's. After
//! [`TRIES`] wrong ones in a row only the password unlocks, until the
//! password resets the count. Setting, changing or removing it takes the
//! password, which PAM checks in a child of mdm's that ends at once.

use std::{
    collections::HashMap,
    fs,
    io::{self, BufReader, Read, Write},
    os::unix::{
        fs::OpenOptionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use meridian_files::WriteOptions;
use rustix::fs::{Mode, OFlags};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{greeter::Conversation, pam::Pam, protocol};

/// Where mdm listens for PIN requests.
pub const SOCKET: &str = "/run/meridian-dm/pin";
/// Where to find the socket instead, for tests.
pub const SOCKET_VARIABLE: &str = "MERIDIAN_DM_PIN_SOCKET";
/// Wrong PINs in a row before only the password unlocks.
pub const TRIES: u8 = 5;
/// How many digits a PIN has, at least and at most.
pub const SHORTEST: usize = 4;
pub const LONGEST: usize = 12;
const SERVICE: &str = "meridian-pin";
const PATIENCE: Duration = Duration::from_secs(5);
// How long PAM may take over a password before it is given up on.
const PAM_PATIENCE: Duration = Duration::from_secs(30);
// Caps total in-flight PIN requests across the host so socket floods cannot
// exhaust worker threads or file descriptors.
const MAX_CONCURRENT_REQUESTS: usize = 32;
// Caps concurrent in-flight PIN requests per UID so one user cannot fill all
// global worker slots and starve PIN checks for other users.
const MAX_REQUESTS_PER_UID: usize = 4;
// Consecutive wrong passwords allowed before per-UID exponential cooldowns
// engage, so interactive typos retry while brute-force attempts back off.
const PASSWORD_BACKOFF_THRESHOLD: u32 = 3;
// Base cooldown after PASSWORD_BACKOFF_THRESHOLD consecutive wrong passwords.
const INITIAL_PASSWORD_BACKOFF: Duration = Duration::from_secs(2);
// Upper bound on per-UID exponential password verification backoff.
const MAX_PASSWORD_BACKOFF: Duration = Duration::from_secs(60);
/// Argon2id's costs, as OWASP has them for passwords: a guess at a stolen
/// file costs 19 MiB and two passes.
const MEMORY_KIB: u32 = 19 * 1024;
const ITERATIONS: u32 = 2;
const LANES: u32 = 1;
const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;
// A serialized Kept record is ~250 bytes; 4 KiB leaves room for schema growth
// while bounding memory if a PIN file is corrupted or replaced.
const MAX_PIN_FILE_BYTES: u64 = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    /// Whether the caller has a PIN, how long, and how many tries are left.
    State,
    Check {
        pin: Zeroizing<String>,
    },
    /// Sets the PIN, or changes it, the count starting again.
    Set {
        password: Zeroizing<String>,
        pin: Zeroizing<String>,
    },
    Remove {
        password: Zeroizing<String>,
    },
    /// The password unlocked: the PIN may be tried again.
    Reset {
        password: Zeroizing<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The caller's PIN, how many digits it has if there is one.
    State {
        length: Option<u8>,
        left: u8,
    },
    Right,
    Wrong {
        left: u8,
    },
    /// No PIN, or no tries left: only the password unlocks.
    Spent,
    Done,
    WrongPassword,
    /// A PIN of other than 4 to 12 digits.
    Invalid,
    /// What could not be done, and why.
    Failed {
        text: String,
    },
}

fn connect_ask(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(PAM_PATIENCE + PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    Ok(stream)
}

/// Asks mdm, for whoever runs this.
///
/// # Errors
/// When mdm is not there to ask, or does not answer.
pub fn ask(request: &Request) -> io::Result<Reply> {
    let path = std::env::var_os(SOCKET_VARIABLE).map_or_else(|| PathBuf::from(SOCKET), Into::into);
    let stream = connect_ask(&path)?;
    protocol::send(&mut &stream, request)?;
    protocol::receive(&mut BufReader::new(&stream))?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "mdm did not answer"))
}

/// Whether `pin` is one a person may set.
pub fn valid(pin: &str) -> bool {
    (SHORTEST..=LONGEST).contains(&pin.len()) && pin.bytes().all(|byte| byte.is_ascii_digit())
}

/// A PIN as kept: its hash and how it was made, its length, and the wrong
/// tries since the last right one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    memory_kib: u32,
    iterations: u32,
    lanes: u32,
    salt: [u8; SALT_LEN],
    hash: [u8; HASH_LEN],
    length: u8,
    failures: u8,
}

impl Kept {
    fn new(pin: &str) -> Option<Self> {
        let mut salt = [0; SALT_LEN];
        getrandom::fill(&mut salt).ok()?;
        let mut kept = Self {
            memory_kib: MEMORY_KIB,
            iterations: ITERATIONS,
            lanes: LANES,
            salt,
            hash: [0; HASH_LEN],
            length: u8::try_from(pin.len()).ok()?,
            failures: 0,
        };
        kept.hash = *kept.hashed(pin)?;
        Some(kept)
    }

    fn hashed(&self, pin: &str) -> Option<Zeroizing<[u8; HASH_LEN]>> {
        let params =
            argon2::Params::new(self.memory_kib, self.iterations, self.lanes, Some(HASH_LEN))
                .ok()?;
        let argon =
            argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut hash = Zeroizing::new([0; HASH_LEN]);
        argon
            .hash_password_into(pin.as_bytes(), &self.salt, &mut *hash)
            .ok()?;
        Some(hash)
    }

    fn matches(&self, pin: &str) -> bool {
        self.hashed(pin).is_some_and(|hash| {
            hash.iter()
                .zip(&self.hash)
                .fold(0, |differs, (a, b)| differs | (a ^ b))
                == 0
        })
    }

    fn left(&self) -> u8 {
        TRIES.saturating_sub(self.failures)
    }
}

#[derive(Debug, Default)]
struct PasswordThrottle {
    failures: u32,
    retry_after: Option<Instant>,
}

impl PasswordThrottle {
    fn blocked(&self, now: Instant) -> bool {
        self.retry_after.is_some_and(|until| now < until)
    }

    fn record_failure(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        if self.failures < PASSWORD_BACKOFF_THRESHOLD {
            return;
        }
        let shift = (self.failures - PASSWORD_BACKOFF_THRESHOLD).min(6);
        let delay = INITIAL_PASSWORD_BACKOFF
            .saturating_mul(1_u32 << shift)
            .min(MAX_PASSWORD_BACKOFF);
        self.retry_after = Some(now + delay);
    }

    fn record_success(&mut self) {
        self.failures = 0;
        self.retry_after = None;
    }
}

struct PasswordCheck<'a, F, C> {
    uid: u32,
    user: &'a str,
    password: &'a str,
    password_right: F,
    now: C,
}

fn verify_password_locked(
    throttle: &mut PasswordThrottle,
    check: &PasswordCheck<'_, impl Fn(&str, &str) -> bool, impl Fn() -> Instant>,
) -> Result<(), Reply> {
    if throttle.blocked((check.now)()) {
        return Err(Reply::Failed {
            text: "too many wrong passwords; try again later".to_owned(),
        });
    }
    if (check.password_right)(check.user, check.password) {
        throttle.record_success();
        Ok(())
    } else {
        throttle.record_failure((check.now)());
        Err(Reply::WrongPassword)
    }
}

/// Everyone's PINs, a file each by uid.
#[derive(Debug, Clone)]
pub struct Pins {
    directory: PathBuf,
    locks: Arc<Mutex<HashMap<u32, Arc<Mutex<u8>>>>>,
    password_locks: Arc<Mutex<HashMap<u32, Arc<Mutex<PasswordThrottle>>>>>,
}

impl Pins {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            locks: Arc::default(),
            password_locks: Arc::default(),
        }
    }

    fn uid_lock(&self, uid: u32) -> Arc<Mutex<u8>> {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(locks.entry(uid).or_default())
    }

    fn password_lock(&self, uid: u32) -> Arc<Mutex<PasswordThrottle>> {
        let mut locks = self
            .password_locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(locks.entry(uid).or_default())
    }

    fn path(&self, uid: u32) -> PathBuf {
        self.directory.join(uid.to_string())
    }

    fn read(&self, uid: u32) -> Option<Kept> {
        let path = self.path(uid);
        // O_NONBLOCK avoids blocking on a FIFO and O_NOFOLLOW refuses symlinks.
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(&path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() {
            tracing::warn!("the PIN of {uid} is not a regular file");
            return None;
        }
        if metadata.len() > MAX_PIN_FILE_BYTES {
            tracing::warn!("the PIN of {uid} exceeds {MAX_PIN_FILE_BYTES} bytes");
            return None;
        }
        let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
        file.take(MAX_PIN_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PIN_FILE_BYTES {
            tracing::warn!("the PIN of {uid} exceeds {MAX_PIN_FILE_BYTES} bytes");
            return None;
        }
        serde_json::from_slice(&bytes)
            .inspect_err(|error| tracing::warn!("the PIN of {uid} cannot be read: {error}"))
            .ok()
    }

    fn write(&self, uid: u32, kept: &Kept) -> io::Result<()> {
        match rustix::fs::open(
            &self.directory,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
            Mode::empty(),
        ) {
            Ok(dir_fd) => {
                let stat = rustix::fs::fstat(&dir_fd)?;
                if (stat.st_mode & 0o077) != 0 {
                    rustix::fs::fchmod(&dir_fd, Mode::from_raw_mode(0o700))?;
                }
            }
            Err(rustix::io::Errno::NOENT) => {}
            Err(error) => return Err(io::Error::from(error)),
        }
        let bytes = serde_json::to_vec(kept)?;
        meridian_files::write_whole(&self.path(uid), &bytes, WriteOptions::PRIVATE_SYNCED)
    }

    fn remove(&self, uid: u32) -> io::Result<()> {
        match fs::remove_file(self.path(uid)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn check_pin(&self, uid: u32, pin: &str, lock: &Mutex<u8>) -> Reply {
        self.check_pin_with(uid, pin, lock, |kept| self.write(uid, kept))
    }

    fn check_pin_with(
        &self,
        uid: u32,
        pin: &str,
        lock: &Mutex<u8>,
        mut write: impl FnMut(&Kept) -> io::Result<()>,
    ) -> Reply {
        let mut floor = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut kept) = self.read(uid) else {
            return Reply::Spent;
        };
        kept.failures = kept.failures.max(*floor);
        if kept.left() == 0 {
            return Reply::Spent;
        }
        // Persist the incremented attempt count before verifying the PIN so a
        // full or read-only filesystem cannot serve as an oracle.
        kept.failures = kept.failures.saturating_add(1);
        *floor = (*floor).max(kept.failures);
        if let Err(error) = write(&kept) {
            return Reply::Failed {
                text: error.to_string(),
            };
        }
        if kept.matches(pin) {
            kept.failures = 0;
            *floor = 0;
            if let Err(error) = write(&kept) {
                tracing::warn!("could not reset PIN failure count for {uid}: {error}");
            }
            return Reply::Right;
        }
        match kept.left() {
            0 => Reply::Spent,
            left => Reply::Wrong { left },
        }
    }

    fn has_pin(&self, uid: u32, lock: &Mutex<u8>) -> bool {
        let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.read(uid).is_some()
    }

    fn set_pin(
        &self,
        check: &PasswordCheck<'_, impl Fn(&str, &str) -> bool, impl Fn() -> Instant>,
        pin: &str,
    ) -> Reply {
        if !valid(pin) {
            return Reply::Invalid;
        }
        let pw_lock = self.password_lock(check.uid);
        let mut throttle = pw_lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(reply) = verify_password_locked(&mut throttle, check) {
            return reply;
        }
        let Some(kept) = Kept::new(pin) else {
            return Reply::Failed {
                text: "the PIN could not be hashed".to_owned(),
            };
        };
        let lock = self.uid_lock(check.uid);
        let mut floor = lock.lock().unwrap_or_else(PoisonError::into_inner);
        match self.write(check.uid, &kept) {
            Ok(()) => {
                *floor = 0;
                Reply::Done
            }
            Err(error) => Reply::Failed {
                text: error.to_string(),
            },
        }
    }

    fn remove_pin(
        &self,
        check: &PasswordCheck<'_, impl Fn(&str, &str) -> bool, impl Fn() -> Instant>,
    ) -> Reply {
        let pw_lock = self.password_lock(check.uid);
        let mut throttle = pw_lock.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = self.uid_lock(check.uid);
        if !self.has_pin(check.uid, &lock) {
            return Reply::Done;
        }
        if let Err(reply) = verify_password_locked(&mut throttle, check) {
            return reply;
        }
        let mut floor = lock.lock().unwrap_or_else(PoisonError::into_inner);
        match self.remove(check.uid) {
            Ok(()) => {
                *floor = 0;
                Reply::Done
            }
            Err(error) => Reply::Failed {
                text: error.to_string(),
            },
        }
    }

    fn reset_pin(
        &self,
        check: &PasswordCheck<'_, impl Fn(&str, &str) -> bool, impl Fn() -> Instant>,
    ) -> Reply {
        let pw_lock = self.password_lock(check.uid);
        let mut throttle = pw_lock.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = self.uid_lock(check.uid);
        if !self.has_pin(check.uid, &lock) {
            return Reply::Done;
        }
        if let Err(reply) = verify_password_locked(&mut throttle, check) {
            return reply;
        }
        let mut floor = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut kept) = self.read(check.uid) else {
            *floor = 0;
            return Reply::Done;
        };
        kept.failures = 0;
        match self.write(check.uid, &kept) {
            Ok(()) => {
                *floor = 0;
                Reply::Done
            }
            Err(error) => Reply::Failed {
                text: error.to_string(),
            },
        }
    }

    /// Answers `request` from `uid`, who is `user`; `password_right` checks
    /// a password of theirs.
    pub fn answer(
        &self,
        uid: u32,
        user: &str,
        request: Request,
        password_right: impl Fn(&str, &str) -> bool,
    ) -> Reply {
        self.answer_with_clock(uid, user, request, password_right, Instant::now)
    }

    fn answer_with_clock(
        &self,
        uid: u32,
        user: &str,
        request: Request,
        password_right: impl Fn(&str, &str) -> bool,
        now: impl Fn() -> Instant,
    ) -> Reply {
        match request {
            Request::State => {
                let lock = self.uid_lock(uid);
                let floor = lock.lock().unwrap_or_else(PoisonError::into_inner);
                let kept = self.read(uid).map(|mut kept| {
                    kept.failures = kept.failures.max(*floor);
                    kept
                });
                Reply::State {
                    length: kept.as_ref().map(|kept| kept.length),
                    left: kept.as_ref().map_or(0, Kept::left),
                }
            }
            Request::Check { pin } => {
                let lock = self.uid_lock(uid);
                self.check_pin(uid, &pin, &lock)
            }
            Request::Set { password, pin } => self.set_pin(
                &PasswordCheck {
                    uid,
                    user,
                    password: &password,
                    password_right,
                    now,
                },
                &pin,
            ),
            Request::Remove { password } => self.remove_pin(&PasswordCheck {
                uid,
                user,
                password: &password,
                password_right,
                now,
            }),
            Request::Reset { password } => self.reset_pin(&PasswordCheck {
                uid,
                user,
                password: &password,
                password_right,
                now,
            }),
        }
    }
}

#[derive(Default)]
struct Slots {
    total: usize,
    per_uid: HashMap<u32, usize>,
}

impl Slots {
    fn acquire(slots: &Arc<Mutex<Self>>, uid: u32) -> Option<SlotGuard> {
        let mut state = slots.lock().unwrap_or_else(PoisonError::into_inner);
        let active = state.per_uid.get(&uid).copied().unwrap_or(0);
        if state.total >= MAX_CONCURRENT_REQUESTS || active >= MAX_REQUESTS_PER_UID {
            return None;
        }
        state.total += 1;
        *state.per_uid.entry(uid).or_default() += 1;
        Some(SlotGuard {
            slots: Arc::clone(slots),
            uid,
        })
    }
}

struct SlotGuard {
    slots: Arc<Mutex<Slots>>,
    uid: u32,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut state = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        state.total = state.total.saturating_sub(1);
        if let Some(count) = state.per_uid.get_mut(&self.uid) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.per_uid.remove(&self.uid);
            }
        }
    }
}

fn reject(stream: &UnixStream, text: String) {
    // Non-blocking write prevents an unreading peer from stalling accept.
    let _ = stream.set_nonblocking(true);
    let _ = protocol::send(&mut &*stream, &Reply::Failed { text });
}

/// Answers the PIN requests that come to `listener` concurrently with per-UID
/// and total bounds, for as long as it listens. `person` names the uid of
/// someone who may have a PIN, none for anyone else.
pub fn serve(
    listener: &UnixListener,
    pins: &Pins,
    person: impl Fn(u32) -> Option<String> + Sync,
    password_right: impl Fn(&str, &str) -> bool + Sync,
) {
    serve_with_gate(
        listener,
        pins,
        |_, pid| !meridian_desktop::access::sandboxed(pid),
        person,
        password_right,
    );
}

fn serve_with_gate(
    listener: &UnixListener,
    pins: &Pins,
    peer_allowed: impl Fn(u32, u32) -> bool + Sync,
    person: impl Fn(u32) -> Option<String> + Sync,
    password_right: impl Fn(&str, &str) -> bool + Sync,
) {
    let slots = Arc::new(Mutex::new(Slots::default()));
    thread::scope(|scope| {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                continue;
            };
            let Ok((uid, pid)) = peer_credentials(&stream) else {
                continue;
            };
            if !peer_allowed(uid, pid) {
                reject(&stream, "sandboxed callers may not use PINs".to_owned());
                continue;
            }
            let Some(guard) = Slots::acquire(&slots, uid) else {
                reject(&stream, "too many concurrent PIN requests".to_owned());
                continue;
            };
            let lookup_person = &person;
            let check_password = &password_right;
            let spawned = thread::Builder::new()
                .name("pin-request".to_owned())
                .spawn_scoped(scope, move || {
                    let _slot = guard;
                    let Some(user) = lookup_person(uid) else {
                        reject(&stream, format!("{uid} is no one who logs in here"));
                        return;
                    };
                    if let Err(error) = answer_one(&stream, pins, uid, &user, check_password) {
                        tracing::debug!("a PIN request went unanswered: {error}");
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!("cannot spawn PIN request worker: {error}");
            }
        }
    });
}

fn answer_one(
    stream: &UnixStream,
    pins: &Pins,
    uid: u32,
    user: &str,
    password_right: impl Fn(&str, &str) -> bool,
) -> io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let Some(request) = protocol::receive(&mut BufReader::new(stream))? else {
        return Ok(());
    };
    let reply = pins.answer(uid, user, request, password_right);
    protocol::send(&mut &*stream, &reply)
}

fn peer_credentials(stream: &UnixStream) -> io::Result<(u32, u32)> {
    let credentials = rustix::net::sockopt::socket_peercred(stream)?;
    let pid = credentials.pid.as_raw_nonzero().get().cast_unsigned();
    Ok((credentials.uid.as_raw(), pid))
}

/// Whether `password` is `user`'s, asked of `program --verify`, which PAM
/// may take a while over and which is given up on after the PAM timeout.
pub fn password_right(program: &Path, user: &str, password: &str) -> bool {
    let child = Command::new(program)
        .arg("--verify")
        .arg(user)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            tracing::warn!("cannot check a password: {error}");
            return false;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.as_bytes());
    }
    let until = Instant::now() + PAM_PATIENCE;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// `mdm --verify USER`: whether the password on standard input is USER's,
/// as PAM's meridian-pin service checks it, told by the exit status.
pub fn verify(arguments: &[String]) -> ExitCode {
    let [user] = arguments else {
        return ExitCode::FAILURE;
    };
    let mut password = Zeroizing::new(String::new());
    if io::stdin()
        .take(u64::try_from(protocol::MAX_LINE_BYTES).unwrap_or(u64::MAX))
        .read_to_string(&mut password)
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    let checked = Pam::start(SERVICE, user, Box::new(Answering(Some(password))))
        .and_then(|mut pam| pam.verify());
    match checked {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::info!("the password of {user} was refused: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Answering(Option<Zeroizing<String>>);

impl Conversation for Answering {
    fn ask(&mut self, _: &str, secret: bool) -> Option<Zeroizing<String>> {
        secret.then(|| self.0.take()).flatten()
    }

    fn tell(&mut self, text: &str, _: bool) {
        tracing::info!("{text}");
    }
}

#[cfg(test)]
mod tests;
