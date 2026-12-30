//! Each login in a process of its own, `mdm --worker`: PAM's modules see
//! it as the process logging in, so the session they register is the
//! worker's and not mdm's, and its session is the worker's child. mdm
//! passes it the answers of the login screen, then the session to start,
//! then the word to start it once the login screen has gone.

mod tty;

use std::{
    ffi::{CStr, CString},
    io::{self, BufReader, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, ExitCode, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Pid, Signal, kill_process};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use self::tty::{SessionTty, claim_controlling_tty, prepare_tty};
use crate::{
    greeter::{Conversation, Login, LoginError},
    pam::{Pam, PamError},
    protocol::{self, LOGIN_VT_VARIABLE, Reply},
    sessions::Desktop,
    users,
};

/// Where a session's programs are looked for, before its login shell's
/// profile says otherwise.
const PATH: &str = "/usr/local/bin:/usr/bin";
// Grace period for PAM modules to release hardware on EOF or SIGTERM before SIGKILL.
const CANCEL_GRACE: Duration = Duration::from_millis(200);
// Grace period for an active session worker to stop its child and run pam_close_session.
const SESSION_STOP_GRACE: Duration = Duration::from_secs(2);
// Bounds `getpwnam_r` ERANGE growth on systems with unusually long passwd records.
const MAX_PASSWD_BUFFER: usize = 256 * 1024;
// Marks descriptors close-on-exec so Rust's pre_exec error pipe stays open until exec.
const CLOSE_RANGE_CLOEXEC: libc::c_uint = 1 << 2;
// Matches Linux NGROUPS_MAX so a misbehaving NSS backend cannot loop
// getgrouplist unboundedly.
const MAX_GROUPS: libc::c_int = 65_536;

static WORKER_STOP: AtomicBool = AtomicBool::new(false);
static WORKER_STOP_FD: AtomicI32 = AtomicI32::new(-1);

#[expect(
    unsafe_code,
    reason = "writes 8 bytes to a non-blocking eventfd in an async-signal-safe SIGTERM handler while preserving errno"
)]
extern "C" fn handle_worker_stop(_: libc::c_int) {
    WORKER_STOP.store(true, Ordering::Release);
    let fd = WORKER_STOP_FD.load(Ordering::Acquire);
    if fd >= 0 {
        let one = 1_u64.to_ne_bytes();
        // SAFETY: `__errno_location` and `write(2)` are async-signal-safe on Linux,
        // and `fd` is a valid non-blocking eventfd.
        unsafe {
            let errno_ptr = libc::__errno_location();
            let saved_errno = *errno_ptr;
            let _ = libc::write(fd, one.as_ptr().cast(), one.len());
            *errno_ptr = saved_errno;
        }
    }
}

struct StopGuard(Option<OwnedFd>);

impl Drop for StopGuard {
    #[expect(
        unsafe_code,
        reason = "restores default SIGTERM disposition before closing the stop eventfd"
    )]
    fn drop(&mut self) {
        // SAFETY: restoring SIG_DFL ensures the handler cannot fire after the fd closes.
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
        }
        WORKER_STOP_FD.store(-1, Ordering::Release);
        drop(self.0.take());
    }
}

#[expect(
    unsafe_code,
    reason = "installs an async-signal-safe SIGTERM handler backed by an eventfd"
)]
fn install_stop_handler() -> StopGuard {
    WORKER_STOP.store(false, Ordering::Release);
    // SAFETY: `eventfd` has no memory preconditions; CLOEXEC prevents child inheritance.
    let raw_fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    let owned = if raw_fd >= 0 {
        WORKER_STOP_FD.store(raw_fd, Ordering::Release);
        // SAFETY: `raw_fd` is a newly created owned descriptor.
        Some(unsafe { OwnedFd::from_raw_fd(raw_fd) })
    } else {
        WORKER_STOP_FD.store(-1, Ordering::Release);
        None
    };
    // SAFETY: `handle_worker_stop` only uses an AtomicBool, AtomicI32, and `write(2)`.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handle_worker_stop as *const () as usize;
        libc::sigemptyset(&raw mut action.sa_mask);
        action.sa_flags = 0;
        libc::sigaction(libc::SIGTERM, &raw const action, std::ptr::null_mut());
    }
    StopGuard(owned)
}

#[expect(
    unsafe_code,
    reason = "opens a race-free pidfd and polls it alongside the SIGTERM eventfd"
)]
fn wait_child_or_stop(raw_pid: u32) -> io::Result<()> {
    let stop_fd = WORKER_STOP_FD.load(Ordering::Acquire);
    if stop_fd >= 0 {
        // SAFETY: `SYS_pidfd_open` is safe for any pid and sets O_CLOEXEC automatically.
        let raw_pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, raw_pid, 0_u32) };
        if let Ok(pidfd_raw) = libc::c_int::try_from(raw_pidfd)
            && pidfd_raw >= 0
        {
            // SAFETY: `pidfd_raw` is a newly opened owned descriptor.
            let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd_raw) };
            let mut fds = [
                libc::pollfd {
                    fd: pidfd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: stop_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: `fds` points to 2 valid `pollfd` entries.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if rc >= 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                return Ok(());
            }
            return Err(error);
        }
    }
    wait_child_waitid(raw_pid)
}

#[expect(
    unsafe_code,
    reason = "fallback waitid(WNOWAIT) when pidfd_open is unavailable"
)]
fn wait_child_waitid(raw_pid: u32) -> io::Result<()> {
    // SAFETY: `waitid` writes into zeroed `siginfo_t` for valid child `raw_pid`.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let rc = libc::waitid(
            libc::P_PID,
            raw_pid,
            &raw mut info,
            libc::WEXITED | libc::WNOWAIT,
        );
        if rc == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if matches!(error.raw_os_error(), Some(libc::EINTR | libc::ECHILD)) {
            return Ok(());
        }
        Err(error)
    }
}

fn wait_for_session(child: &mut Child) -> io::Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if WORKER_STOP.load(Ordering::Acquire) {
            let _ = kill_process(Pid::from_child(child), Signal::TERM);
            if let Some(status) = wait_for_exit(child, SESSION_STOP_GRACE)? {
                return Ok(status);
            }
            let _ = child.kill();
            return child.wait();
        }
        wait_child_or_stop(child.id())?;
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WorkerReply {
    Prompt { text: String, secret: bool },
    Message { text: String, error: bool },
    Authenticated,
    AuthenticatedAs { user: String },
    Refused { text: String },
    Started,
    Failed { text: String },
}

impl WorkerReply {
    fn into_reply(self) -> Reply {
        match self {
            Self::Prompt { text, secret } => Reply::Prompt { text, secret },
            Self::Message { text, error } => Reply::Message { text, error },
            Self::Authenticated | Self::AuthenticatedAs { .. } => Reply::Authenticated,
            Self::Refused { text } => Reply::Refused { text },
            Self::Started => Reply::Started,
            Self::Failed { text } => Reply::Failed { text },
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum WorkError {
    #[error(transparent)]
    Pam(#[from] PamError),
    #[error("{user} was refused: {source}")]
    Refused {
        user: String,
        #[source]
        source: PamError,
    },
    #[error("no session was asked for")]
    NoSession,
    #[error("no user {0}")]
    NoUser(String),
    #[error("the session was never let go")]
    NotLetGo,
    #[error("cannot start {command}: {source}")]
    Start {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error("lost {command}: {source}")]
    Lost {
        command: String,
        #[source]
        source: io::Error,
    },
}

/// What mdm tells a worker.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The answer to the question asked, none when the login is given up.
    Answer { text: Option<String> },
    /// The session to open, running `command` through the user's login
    /// shell, once let go.
    Start {
        command: String,
        environment: Vec<(String, String)>,
    },
    /// Open it and run it.
    Go,
}

/// Who a worker logs in, and where.
#[derive(Debug, Clone)]
pub struct Seat {
    /// The PAM service.
    pub service: String,
    /// The logind session class: greeter or user.
    pub class: String,
    /// The virtual terminal the session is on, none for none.
    pub vt: Option<u32>,
}

impl Seat {
    fn arguments(&self, user: &str) -> Vec<String> {
        let mut arguments = vec![
            "--worker".to_owned(),
            self.service.clone(),
            user.to_owned(),
            self.class.clone(),
        ];
        arguments.extend(self.vt.map(|vt| vt.to_string()));
        arguments
    }
}

/// Runs a worker as `arguments` say: the service, the user, the class and
/// maybe the terminal. Its orders come on stdin, its replies go to stdout.
pub fn run(arguments: &[String]) -> ExitCode {
    let _stop_guard = install_stop_handler();
    let [service, user, class, rest @ ..] = arguments else {
        tracing::error!("a worker takes a service, a user, a class and maybe a terminal");
        return ExitCode::FAILURE;
    };
    let seat = Seat {
        service: service.clone(),
        class: class.clone(),
        vt: rest.first().and_then(|vt| vt.parse().ok()),
    };
    match work(&seat, user) {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            tracing::warn!("the session of {user} ended: {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn work(seat: &Seat, user: &str) -> Result<ExitStatus, WorkError> {
    let mut pam = Pam::start(&seat.service, user, Box::new(Parent))?;
    if let Some(vt) = seat.vt {
        pam.set_tty(&format!("tty{vt}"))?;
        pam.set_env("XDG_VTNR", &vt.to_string())?;
    }
    pam.set_env("XDG_SEAT", "seat0")?;
    pam.set_env("XDG_SESSION_TYPE", "wayland")?;
    pam.set_env("XDG_SESSION_CLASS", &seat.class)?;
    if let Err(source) = pam.authenticate() {
        let text = greeter_text(&source);
        report(&WorkerReply::Refused { text });
        return Err(WorkError::Refused {
            user: user.to_owned(),
            source,
        });
    }
    let resolved = pam.user().unwrap_or_else(|| user.to_owned());
    report(&WorkerReply::AuthenticatedAs {
        user: resolved.clone(),
    });
    let Some(Order::Start {
        command,
        environment,
    }) = order()
    else {
        return Err(WorkError::NoSession);
    };
    let user = pam.user().unwrap_or(resolved);
    let account = match prepare(&mut pam, &user, &environment) {
        Ok(account) => {
            report(&WorkerReply::Started);
            account
        }
        Err(error) => {
            report(&WorkerReply::Failed {
                text: error.to_string(),
            });
            return Err(error);
        }
    };
    // The session opens only once mdm lets it go, the login screen told it
    // started.
    let Some(Order::Go) = order() else {
        return Err(WorkError::NotLetGo);
    };
    run_authenticated_session(
        pam,
        || {
            let Some(vt) = seat.vt else {
                return Ok(None);
            };
            let prepared =
                prepare_tty(vt, account.uid, account.gid).map_err(|source| WorkError::Start {
                    command: command.clone(),
                    source,
                })?;
            Ok(Some((prepared.tty, prepared.restore)))
        },
        |session_pam| session_pam.open_session().map_err(WorkError::Pam),
        |session_pam, tty| {
            let mut session =
                spawn(&account, &command, session_pam.environment(), tty).map_err(|source| {
                    WorkError::Start {
                        command: command.clone(),
                        source,
                    }
                })?;
            wait_for_session(&mut session).map_err(|source| WorkError::Lost {
                command: command.clone(),
                source,
            })
        },
    )
}

fn run_authenticated_session<P, R>(
    session_pam: P,
    prepare_tty: impl FnOnce() -> Result<Option<(SessionTty, R)>, WorkError>,
    open_session: impl FnOnce(&mut P) -> Result<(), WorkError>,
    run_child: impl FnOnce(&P, Option<SessionTty>) -> Result<ExitStatus, WorkError>,
) -> Result<ExitStatus, WorkError> {
    // Declared before `pam` so `pam_close_session` relabels the TTY back to
    // `tty_device_t` before `restore_tty_path` restores ownership and mode.
    let mut tty_restore: Option<R> = None;
    let mut pam = session_pam;
    let tty = match prepare_tty()? {
        Some((tty, restore)) => {
            tty_restore = Some(restore);
            Some(tty)
        }
        None => None,
    };
    open_session(&mut pam)?;
    let status = run_child(&pam, tty)?;
    drop(pam);
    drop(tty_restore);
    Ok(status)
}

fn prepare(
    pam: &mut Pam,
    user: &str,
    environment: &[(String, String)],
) -> Result<Account, WorkError> {
    let account = Account::named(user).ok_or_else(|| WorkError::NoUser(user.to_owned()))?;
    for (name, value) in [
        ("HOME", account.home.as_str()),
        ("USER", user),
        ("LOGNAME", user),
        ("SHELL", account.shell.as_str()),
        ("PATH", PATH),
    ] {
        pam.set_env(name, value)?;
    }
    for (name, value) in environment {
        pam.set_env(name, value)?;
    }
    Ok(account)
}

#[expect(
    unsafe_code,
    reason = "marks inherited non-stdio file descriptors close-on-exec between fork and exec"
)]
fn close_extra_fds() -> io::Result<()> {
    // SAFETY: `SYS_close_range` with `CLOSE_RANGE_CLOEXEC` is async-signal-safe and
    // marks all descriptors >= 3 close-on-exec without closing Rust's exec pipe early.
    let rc = unsafe { libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, CLOSE_RANGE_CLOEXEC) };
    if rc == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL)) {
        return Err(error);
    }
    // SAFETY: `sysconf(_SC_OPEN_MAX)` is async-signal-safe.
    let open_max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let limit = if open_max > 3 {
        libc::c_int::try_from(open_max.min(65_536)).unwrap_or(65_536)
    } else {
        1024
    };
    for fd in 3..limit {
        // SAFETY: setting `FD_CLOEXEC` is async-signal-safe and ignores closed slots.
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "registers a pre_exec hook to prevent non-stdio descriptor inheritance"
)]
fn configure_shell(
    account: &Account,
    command: &str,
    environment: Vec<(String, String)>,
    tty: Option<SessionTty>,
) -> io::Result<(Command, Option<CString>)> {
    let mut shell = if users::is_login_shell(&account.shell) {
        let mut shell = Command::new(&account.shell);
        shell.arg("-l");
        shell
    } else {
        Command::new("/bin/sh")
    };
    shell
        .arg("-c")
        .arg(format!("exec {command}"))
        .env_clear()
        .envs(environment);
    let tty_path = if let Some(tty) = tty {
        shell.stdin(Stdio::from(tty.terminal));
        tty.path
    } else {
        shell.stdin(Stdio::null());
        None
    };
    // Standard output is the worker's to mdm; what the session prints goes
    // to the log with its errors.
    shell.stdout(Stdio::from(io::stderr().as_fd().try_clone_to_owned()?));
    // SAFETY: `close_extra_fds` invokes only async-signal-safe syscalls.
    unsafe {
        shell.pre_exec(close_extra_fds);
    }
    Ok((shell, tty_path))
}

#[expect(
    unsafe_code,
    reason = "the worker drops its privileges between fork and exec"
)]
fn spawn(
    account: &Account,
    command: &str,
    environment: Vec<(String, String)>,
    tty: Option<SessionTty>,
) -> io::Result<Child> {
    let (mut shell, tty_path) = configure_shell(account, command, environment, tty)?;
    let (uid, gid, groups) = (account.uid, account.gid, account.groups.clone());
    let home = CString::new(account.home.as_str()).ok();
    // SAFETY: only calls that are safe between fork and exec.
    unsafe {
        shell.pre_exec(move || {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if let Some(tty_path) = tty_path.as_deref() {
                claim_controlling_tty(tty_path)?;
            }
            if libc::setgroups(groups.len(), groups.as_ptr()) < 0
                || libc::setgid(gid) < 0
                || libc::setuid(uid) < 0
            {
                return Err(io::Error::last_os_error());
            }
            // Entered as the user, whose home root may not enter (one on a
            // network share kept from root), or the top folder where the
            // user cannot either.
            let at_home = home
                .as_ref()
                .is_some_and(|home| libc::chdir(home.as_ptr()) == 0);
            if !at_home && libc::chdir(c"/".as_ptr()) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    shell.spawn()
}

struct Account {
    uid: libc::uid_t,
    gid: libc::gid_t,
    groups: Vec<libc::gid_t>,
    home: String,
    shell: String,
}

#[expect(
    unsafe_code,
    reason = "converts validated non-null passwd C string pointers"
)]
unsafe fn passwd_strings(
    pw_dir: *const libc::c_char,
    pw_shell: *const libc::c_char,
) -> Option<(String, String)> {
    if pw_dir.is_null() || pw_shell.is_null() {
        return None;
    }
    // SAFETY: caller guarantees non-null pointers point to NUL-terminated strings.
    let home = unsafe { CStr::from_ptr(pw_dir) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: caller guarantees non-null pointers point to NUL-terminated strings.
    let shell = unsafe { CStr::from_ptr(pw_shell) }
        .to_string_lossy()
        .into_owned();
    Some((home, shell))
}

impl Account {
    #[expect(unsafe_code, reason = "the account comes from getpwnam_r")]
    fn named(name: &str) -> Option<Self> {
        let name = CString::new(name).ok()?;
        let mut size = 16 * 1024;
        loop {
            // SAFETY: a passwd of nulls and zeros is valid, and filled below.
            let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
            let mut found: *mut libc::passwd = std::ptr::null_mut();
            let mut buffer = vec![0 as libc::c_char; size];
            // SAFETY: the entry points into the buffer, both kept until read.
            let result = unsafe {
                libc::getpwnam_r(
                    name.as_ptr(),
                    &raw mut entry,
                    buffer.as_mut_ptr(),
                    buffer.len(),
                    &raw mut found,
                )
            };
            if result == libc::ERANGE && size < MAX_PASSWD_BUFFER {
                size = size.saturating_mul(2).min(MAX_PASSWD_BUFFER);
                continue;
            }
            if result != 0 || found.is_null() {
                return None;
            }
            // SAFETY: getpwnam_r succeeded and filled valid NUL-terminated strings or nulls.
            let (home, shell) = unsafe { passwd_strings(entry.pw_dir, entry.pw_shell) }?;
            return Some(Self {
                uid: entry.pw_uid,
                gid: entry.pw_gid,
                groups: groups(&name, entry.pw_gid),
                home,
                shell,
            });
        }
    }
}

#[expect(unsafe_code, reason = "the groups come from getgrouplist")]
fn groups(name: &CStr, gid: libc::gid_t) -> Vec<libc::gid_t> {
    let mut count: libc::c_int = 64;
    loop {
        let mut groups = vec![0; usize::try_from(count).unwrap_or_default()];
        let wanted = count;
        // SAFETY: `groups` holds `count` ids, and `count` says how many
        // there are.
        let result =
            unsafe { libc::getgrouplist(name.as_ptr(), gid, groups.as_mut_ptr(), &raw mut count) };
        if result >= 0 {
            groups.truncate(usize::try_from(count).unwrap_or_default());
            return groups;
        }
        if count <= wanted || count > MAX_GROUPS {
            return vec![gid];
        }
    }
}

struct Parent;

impl Conversation for Parent {
    fn ask(&mut self, text: &str, secret: bool) -> Option<Zeroizing<String>> {
        report(&WorkerReply::Prompt {
            text: text.to_owned(),
            secret,
        });
        match order()? {
            Order::Answer { text } => text.map(Zeroizing::new),
            _ => None,
        }
    }

    fn tell(&mut self, text: &str, error: bool) {
        report(&WorkerReply::Message {
            text: text.to_owned(),
            error,
        });
    }
}

fn report(reply: &WorkerReply) {
    let _ = protocol::send(&mut io::stdout().lock(), reply);
}

fn order() -> Option<Order> {
    protocol::receive(&mut io::stdin().lock()).ok().flatten()
}

struct Worker {
    child: Arc<Mutex<Child>>,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn spawn(program: &Path, seat: &Seat, user: &str) -> Result<Self, LoginError> {
        let mut child = Command::new(program)
            .args(seat.arguments(user))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(LoginError::Worker)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(LoginError::Pipes);
        };
        Ok(Self {
            child: Arc::new(Mutex::new(child)),
            input: Some(input),
            output: BufReader::new(output),
        })
    }

    fn order(&mut self, order: &Order) -> Result<(), LoginError> {
        let input = self.input.as_mut().ok_or(LoginError::Ended)?;
        protocol::send(input, order)
            .and_then(|()| input.flush())
            .map_err(LoginError::Lost)
    }

    fn hear(&mut self) -> Result<WorkerReply, LoginError> {
        match protocol::receive(&mut self.output) {
            Ok(Some(reply)) => Ok(reply),
            Ok(None) => Err(LoginError::Ended),
            Err(error) => Err(LoginError::Lost(error)),
        }
    }
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn terminate_child(child: &Mutex<Child>, grace: Duration) {
    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    let _ = kill_process(Pid::from_child(&child), Signal::TERM);
    if matches!(wait_for_exit(&mut child, grace), Ok(Some(_))) {
        return;
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.input.take());
        let exited = {
            let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            matches!(wait_for_exit(&mut child, CANCEL_GRACE), Ok(Some(_)))
        };
        if !exited {
            terminate_child(&self.child, CANCEL_GRACE);
        }
    }
}

/// A login in a worker started from `program`, which is mdm.
pub struct WorkerLogin {
    program: PathBuf,
    seat: Seat,
    login_vt: Option<u32>,
    worker: Option<Worker>,
    authenticated_user: Option<String>,
}

impl WorkerLogin {
    pub fn new(program: &Path, seat: Seat) -> Self {
        Self {
            program: program.to_owned(),
            seat,
            login_vt: None,
            worker: None,
            authenticated_user: None,
        }
    }

    /// Tells the sessions it starts that the login screen is on `vt`.
    #[must_use]
    pub fn with_login_screen_on(mut self, vt: u32) -> Self {
        self.login_vt = Some(vt);
        self
    }

    /// The account name resolved by PAM for the authenticated worker, if any.
    pub fn authenticated_user(&self) -> Option<&str> {
        self.authenticated_user.as_deref()
    }

    /// Opens the session of the user authenticated, to run `command` with
    /// `environment` once let go.
    ///
    /// # Errors
    /// Why it was not opened.
    pub fn open(
        &mut self,
        command: &str,
        environment: Vec<(String, String)>,
    ) -> Result<Session, LoginError> {
        let mut worker = self.worker.take().ok_or(LoginError::NoOneLoggedIn)?;
        self.authenticated_user = None;
        worker.order(&Order::Start {
            command: command.to_owned(),
            environment,
        })?;
        match worker.hear()? {
            WorkerReply::Started => Ok(Session {
                worker,
                vt: self.seat.vt,
            }),
            WorkerReply::Failed { text } => Err(LoginError::Refused(text)),
            other => Err(LoginError::Unexpected(other.into_reply())),
        }
    }
}

impl Login for WorkerLogin {
    type Session = Session;

    fn authenticate(
        &mut self,
        user: &str,
        conversation: &mut dyn Conversation,
    ) -> Result<(), LoginError> {
        self.worker = None;
        self.authenticated_user = None;
        let mut worker = Worker::spawn(&self.program, &self.seat, user)?;
        let cancel_child = Arc::clone(&worker.child);
        conversation.on_cancel(Box::new(move || {
            terminate_child(&cancel_child, CANCEL_GRACE);
        }));
        loop {
            match worker.hear()? {
                WorkerReply::Prompt { text, secret } => {
                    let answer = conversation.ask(&text, secret);
                    let text = answer.as_ref().map(|answer| answer.as_str().to_owned());
                    let mut order = Order::Answer { text };
                    let sent = worker.order(&order);
                    if let Order::Answer { text: Some(text) } = &mut order {
                        zeroize::Zeroize::zeroize(text);
                    }
                    sent?;
                }
                WorkerReply::Message { text, error } => conversation.tell(&text, error),
                WorkerReply::Authenticated => {
                    self.authenticated_user = Some(user.to_owned());
                    self.worker = Some(worker);
                    return Ok(());
                }
                WorkerReply::AuthenticatedAs { user: resolved } => {
                    self.authenticated_user = Some(resolved);
                    self.worker = Some(worker);
                    return Ok(());
                }
                WorkerReply::Refused { text } | WorkerReply::Failed { text } => {
                    return Err(LoginError::Refused(text));
                }
                other @ WorkerReply::Started => {
                    return Err(LoginError::Unexpected(other.into_reply()));
                }
            }
        }
    }

    fn start(&mut self, desktop: &Desktop) -> Result<Session, LoginError> {
        let mut environment = vec![
            ("XDG_SESSION_DESKTOP".to_owned(), desktop.id.clone()),
            ("DESKTOP_SESSION".to_owned(), desktop.id.clone()),
        ];
        if let Some(names) = &desktop.desktop_names {
            let names: Vec<&str> = names.split(';').filter(|name| !name.is_empty()).collect();
            environment.push(("XDG_CURRENT_DESKTOP".to_owned(), names.join(":")));
        }
        if let Some(vt) = self.login_vt {
            environment.push((LOGIN_VT_VARIABLE.to_owned(), vt.to_string()));
        }
        self.open(&desktop.exec, environment)
    }
}

/// A session opened, waiting to be let go.
pub struct Session {
    worker: Worker,
    vt: Option<u32>,
}

impl Session {
    /// The terminal it is on, if any.
    pub fn vt(&self) -> Option<u32> {
        self.vt
    }

    /// Starts what runs in the session.
    ///
    /// # Errors
    /// When the worker has gone.
    pub fn go(&mut self) -> Result<(), LoginError> {
        self.worker.order(&Order::Go)
    }

    /// Whether the session has ended.
    pub fn ended(&mut self) -> bool {
        !matches!(
            self.worker
                .child
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .try_wait(),
            Ok(None)
        )
    }

    /// Terminates the worker with `SIGTERM`, falling back to `SIGKILL`.
    pub fn terminate(&mut self) {
        drop(self.worker.input.take());
        terminate_child(&self.worker.child, SESSION_STOP_GRACE);
    }

    /// Waits for the session to end, which closes it.
    ///
    /// # Errors
    /// When the worker cannot be waited for.
    pub fn wait(self) -> io::Result<ExitStatus> {
        self.worker
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .wait()
    }

    /// Waits up to `timeout` for the session to end, then terminates it with
    /// `SIGTERM` and `SIGKILL`.
    ///
    /// # Errors
    /// When the worker cannot be waited for.
    pub fn wait_timeout(mut self, timeout: Duration) -> io::Result<ExitStatus> {
        drop(self.worker.input.take());
        let mut child = self
            .worker
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(status) = wait_for_exit(&mut child, timeout)? {
            return Ok(status);
        }
        let _ = kill_process(Pid::from_child(&child), Signal::TERM);
        if let Some(status) = wait_for_exit(&mut child, SESSION_STOP_GRACE)? {
            return Ok(status);
        }
        let _ = child.kill();
        child.wait()
    }
}

fn greeter_text(source: &PamError) -> String {
    match source {
        PamError::Unknown(_) => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
