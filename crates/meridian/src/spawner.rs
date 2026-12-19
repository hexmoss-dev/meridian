//! What Meridian runs, started by a process of its own. The loop's realtime
//! priority comes with a limit on how long it may run without sleeping
//! (`RLIMIT_RTTIME`), which is the whole process's, which what it starts
//! inherits, and which only privileges raise again. The spawner is started
//! before the limit is set, so what it starts has none; only once it is
//! gone does Meridian start programs itself, which then have the limit.
//!
//! Meridian keeps open as many files as it may, as every app's connection
//! and every buffer it hands over is one, and the usual limit of 1024 runs
//! out with many windows open. What it runs keeps the limit the session
//! started with: some programs still wait on files with `select`, which
//! goes no further than 1024.

use std::{
    ffi::OsString,
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, Command, ExitCode, ExitStatus, Stdio},
    sync::{OnceLock, mpsc},
    thread,
    time::Duration,
};

use rustix::{
    event::{EventfdFlags, PollFd, PollFlags, eventfd},
    net::{
        AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketFlags, SocketType,
    },
    process::{Pid, PidfdFlags, Resource, Rlimit},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tracing::warn;

const FDS: usize = 8;
/// The longest a message may be.
const LONGEST: usize = 1 << 20;
/// How long starting a program may take before Meridian starts it itself.
const PATIENCE: Duration = Duration::from_secs(2);

static OPEN_FILES: OnceLock<Rlimit> = OnceLock::new();

/// Raises the limit on files Meridian may keep open as far as it goes; once
/// the spawner is started, which keeps the limit it was started with.
pub fn raise_open_files() {
    let limit = rustix::process::getrlimit(Resource::Nofile);
    if limit.current == limit.maximum {
        return;
    }
    let raised = Rlimit {
        current: limit.maximum,
        ..limit
    };
    match rustix::process::setrlimit(Resource::Nofile, raised) {
        Ok(()) => {
            OPEN_FILES.get_or_init(|| limit);
        }
        Err(error) => warn!("open files stay limited to {:?}: {error}", limit.current),
    }
}

/// A program to run, with the environment set on top of the running
/// process's own, and descriptors it is handed from 3 on, in order.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Program {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub environment: Vec<(OsString, OsString)>,
    #[serde(default)]
    pub clear_env: bool,
    #[serde(default)]
    pub null_stdio: bool,
    #[serde(skip)]
    pub fds: Vec<OwnedFd>,
}

/// A program started, which has ended once `ended` is readable.
pub struct Started {
    pub pid: u32,
    pub ended: OwnedFd,
    status: Option<mpsc::Receiver<ExitStatus>>,
}

impl Started {
    /// Waits for the program to end, and says how it did when that can be
    /// known.
    pub fn wait(&self) -> Option<ExitStatus> {
        let mut fds = [PollFd::new(&self.ended, PollFlags::IN)];
        while matches!(
            rustix::event::poll(&mut fds, None),
            Err(rustix::io::Errno::INTR)
        ) {}
        self.status.as_ref()?.recv().ok()
    }
}

#[derive(Serialize, Deserialize)]
enum Ask {
    Run(u64, Program),
    StartSession(Vec<(String, String)>),
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Started(u64, u32),
    Failed(u64, String),
}

type DispatchDone = Box<dyn FnOnce(io::Result<Started>) + Send>;

enum Job {
    Sync(Program, mpsc::Sender<io::Result<Started>>),
    Dispatch(Program, DispatchDone),
    StartSession(Vec<(String, String)>, mpsc::Sender<io::Result<()>>),
}

struct Client {
    socket: OwnedFd,
    buffer: Vec<u8>,
    lost: bool,
    asked: u64,
}

impl Client {
    fn new(socket: OwnedFd) -> Self {
        Self {
            socket,
            buffer: vec![0; LONGEST],
            lost: false,
            asked: 0,
        }
    }

    fn run(&mut self, program: &Program) -> io::Result<Started> {
        if self.lost {
            return Err(io::Error::other("the spawner was lost"));
        }
        let answer = self.ask(program);
        if answer.as_ref().is_err_and(|error| {
            !matches!(error.kind(), io::ErrorKind::Other | io::ErrorKind::TimedOut)
        }) {
            self.lost = true;
        }
        answer
    }

    fn run_with_fallback(&mut self, program: Program) -> io::Result<Started> {
        match self.run(&program) {
            Ok(started) => Ok(started),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Err(error),
            Err(error) => {
                warn!(
                    "the spawner did not run {}, so Meridian does: {error}",
                    program.program.display()
                );
                program.start_inner(true)
            }
        }
    }

    fn ask(&mut self, program: &Program) -> io::Result<Started> {
        self.asked += 1;
        let run = self.asked;
        let fds: Vec<BorrowedFd> = program.fds.iter().map(AsFd::as_fd).collect();
        send(self.socket.as_fd(), &Ask::Run(run, clone_of(program)), &fds)?;
        loop {
            let (answer, mut fds) = receive::<Answer>(self.socket.as_fd(), &mut self.buffer)
                .map_err(|error| {
                    if error.kind() == io::ErrorKind::WouldBlock {
                        io::Error::new(io::ErrorKind::TimedOut, "the spawner answers late")
                    } else {
                        error
                    }
                })?
                .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
            match (answer, fds.pop()) {
                // The answer to a run asked for before, too late.
                (Answer::Started(of, _) | Answer::Failed(of, _), _) if of != run => {}
                (Answer::Started(_, pid), Some(ended)) => {
                    return Ok(Started {
                        pid,
                        ended,
                        status: None,
                    });
                }
                (Answer::Failed(_, why), _) => return Err(io::Error::other(why)),
                (Answer::Started(..), None) => {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
            }
        }
    }

    fn serve_jobs(mut self, jobs: &mpsc::Receiver<Job>) {
        while let Ok(job) = jobs.recv() {
            match job {
                Job::Sync(program, reply) => {
                    let _ = reply.send(self.run_with_fallback(program));
                }
                Job::Dispatch(program, on_done) => {
                    on_done(self.run_with_fallback(program));
                }
                Job::StartSession(exported, reply) => {
                    let result = send(self.socket.as_fd(), &Ask::StartSession(exported), &[]);
                    let _ = reply.send(result);
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Spawner {
    jobs: mpsc::Sender<Job>,
}

impl Spawner {
    /// Starts `program` (`meridian --spawner`) and returns the parent's end of
    /// its seqpacket socket together with its child handle, so an unprivileged
    /// launcher can hand the socket across `exec` and reap the child if `exec`
    /// fails.
    ///
    /// # Errors
    /// When the socket pair cannot be created or `program` cannot be spawned.
    pub fn start_fd(program: &Path) -> io::Result<(OwnedFd, Child)> {
        let (ours, theirs) = rustix::net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )?;
        rustix::net::sockopt::set_socket_timeout(
            &ours,
            rustix::net::sockopt::Timeout::Recv,
            Some(PATIENCE),
        )?;
        let child = Command::new(program)
            .arg("--spawner")
            .stdin(Stdio::from(theirs))
            .spawn()?;
        Ok((ours, child))
    }

    /// Runs `program`, which is Meridian, as the spawner.
    ///
    /// # Errors
    /// When it cannot be run.
    pub fn start(program: &Path) -> io::Result<Self> {
        let (socket, child) = Self::start_fd(program)?;
        reap_child(child, program.as_os_str().to_owned(), None);
        Self::from_socket(socket)
    }

    /// Adopts a spawner socket descriptor inherited across `exec` from the
    /// unprivileged `meridian` launcher, re-enabling `FD_CLOEXEC`.
    ///
    /// # Safety
    /// The caller must guarantee `fd` is a valid, open file descriptor
    /// exclusively owned by this call and not managed by any other handle in
    /// the current process.
    ///
    /// # Errors
    /// When `fd` is invalid, not a Unix `SOCK_SEQPACKET` socket, or its
    /// flags/timeout cannot be configured.
    #[expect(
        unsafe_code,
        reason = "adopts an inherited file descriptor passed across exec"
    )]
    pub unsafe fn from_inherited_fd(fd: i32) -> io::Result<Self> {
        if fd < 3 {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        // SAFETY: caller guarantees `fd` is a valid open descriptor exclusively
        // handed to this call; borrow first so non-spawner fds are rejected
        // without taking ownership.
        let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
        let is_unix = rustix::net::sockopt::socket_domain(borrowed)
            .is_ok_and(|domain| domain == AddressFamily::UNIX);
        let is_seqpacket = rustix::net::sockopt::socket_type(borrowed)
            .is_ok_and(|kind| kind == SocketType::SEQPACKET);
        if !is_unix || !is_seqpacket {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        // SAFETY: caller guarantees exclusive ownership of `fd`, and the check
        // above verified it is a Unix SEQPACKET socket.
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::CLOEXEC)?;
        rustix::net::sockopt::set_socket_timeout(
            &socket,
            rustix::net::sockopt::Timeout::Recv,
            Some(PATIENCE),
        )?;
        Self::from_socket(socket)
    }

    fn from_socket(socket: OwnedFd) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let client = Client::new(socket);
        thread::Builder::new()
            .name("spawner-rpc".to_owned())
            .spawn(move || client.serve_jobs(&rx))?;
        Ok(Self { jobs: tx })
    }

    fn run_sync(&self, program: Program) -> io::Result<Started> {
        let (tx, rx) = mpsc::channel();
        self.jobs
            .send(Job::Sync(program, tx))
            .map_err(|_| io::Error::other("the spawner worker stopped"))?;
        rx.recv()
            .map_err(|_| io::Error::other("the spawner worker stopped"))?
    }

    fn dispatch_async(
        &self,
        program: Program,
        on_done: impl FnOnce(io::Result<Started>) + Send + 'static,
    ) -> Result<(), (Program, DispatchDone)> {
        match self.jobs.send(Job::Dispatch(program, Box::new(on_done))) {
            Ok(()) => Ok(()),
            Err(mpsc::SendError(Job::Dispatch(program, on_done))) => Err((program, on_done)),
            Err(_) => unreachable!("only Job::Dispatch is sent here"),
        }
    }

    /// Has the spawner name the session and start the autostart programs.
    ///
    /// # Errors
    /// When the spawner cannot be told.
    pub fn start_session(&self, exported: &[(String, String)]) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.jobs
            .send(Job::StartSession(exported.to_vec(), tx))
            .map_err(|_| io::Error::other("the spawner worker stopped"))?;
        rx.recv()
            .map_err(|_| io::Error::other("the spawner worker stopped"))?
    }
}

/// Runs `program` by the spawner, or, without one or when it fails, from
/// Meridian itself. A spawner slow to answer still runs it.
///
/// # Errors
/// When the program cannot be run, or the spawner answers late.
pub fn run(spawner: Option<&Spawner>, program: Program) -> io::Result<Started> {
    if let Some(spawner) = spawner {
        return spawner.run_sync(program);
    }
    program.start_inner(true)
}

/// Starts `program` without blocking the caller on spawner RPC; invokes
/// `on_done` on the spawner worker thread once started (or directly when no
/// spawner is present).
pub fn dispatch(
    spawner: Option<&Spawner>,
    program: Program,
    on_done: impl FnOnce(io::Result<Started>) + Send + 'static,
) {
    if let Some(spawner) = spawner {
        if let Err((program, on_done)) = spawner.dispatch_async(program, on_done) {
            warn!(
                "the spawner worker stopped before running {}, so Meridian does",
                program.program.display()
            );
            on_done(program.start_inner(true));
        }
        return;
    }
    on_done(program.start_inner(true));
}

fn clone_of(program: &Program) -> Program {
    Program {
        program: program.program.clone(),
        args: program.args.clone(),
        environment: program.environment.clone(),
        clear_env: program.clear_env,
        null_stdio: program.null_stdio,
        fds: Vec::new(),
    }
}

impl Program {
    #[cfg(test)]
    fn start(self) -> io::Result<Started> {
        self.start_inner(true)
    }

    fn start_inner(self, want_status: bool) -> io::Result<Started> {
        let mut command = Command::new(&self.program);
        if self.clear_env {
            command.env_clear();
        }
        if self.null_stdio {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        command
            .args(&self.args)
            .envs(self.environment.iter().map(|(name, value)| (name, value)));
        // Above where they are to go, so that none is put over another
        // before it is moved.
        let above = i32::try_from(3 + self.fds.len()).unwrap_or(i32::MAX);
        let moved = self
            .fds
            .iter()
            .map(|fd| rustix::io::fcntl_dupfd_cloexec(fd, above))
            .collect::<Result<Vec<_>, _>>()?;
        hand_over(&mut command, &moved);
        give_open_files_back(&mut command);
        let child = command.spawn()?;
        drop(moved);
        let pid = child.id();
        // Before the child is waited for, while its pid is still its own.
        let ended = open_pidfd(pid);
        let (told, status) = if want_status {
            let (tx, rx) = mpsc::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        reap_child(child, self.program, told);
        Ok(Started {
            pid,
            ended: ended?,
            status,
        })
    }
}

fn open_pidfd(pid: u32) -> io::Result<OwnedFd> {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    Ok(rustix::process::pidfd_open(pid, PidfdFlags::empty())?)
}

struct ReapEntry {
    child: Child,
    pidfd: OwnedFd,
    name: OsString,
    status: Option<mpsc::Sender<ExitStatus>>,
}

struct Reaper {
    tx: mpsc::Sender<ReapEntry>,
    wake: OwnedFd,
}

impl Reaper {
    fn global() -> Option<&'static Self> {
        static REAPER: OnceLock<Option<Reaper>> = OnceLock::new();
        REAPER
            .get_or_init(|| match Self::start() {
                Ok(reaper) => Some(reaper),
                Err(error) => {
                    warn!("cannot start shared child reaper: {error}");
                    None
                }
            })
            .as_ref()
    }

    fn start() -> io::Result<Self> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let thread_wake = wake.try_clone()?;
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("child-reaper".to_owned())
            .spawn(move || reap_loop(&rx, &thread_wake))?;
        Ok(Self { tx, wake })
    }

    fn watch(&self, entry: ReapEntry) -> Result<(), ReapEntry> {
        self.tx.send(entry).map_err(|error| error.0)?;
        let increment = 1_u64.to_ne_bytes();
        loop {
            match rustix::io::write(&self.wake, &increment) {
                Ok(_) | Err(rustix::io::Errno::AGAIN) => return Ok(()),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => {
                    warn!("cannot wake child reaper: {error}");
                    return Ok(());
                }
            }
        }
    }
}

fn reap_child(child: Child, name: OsString, status: Option<mpsc::Sender<ExitStatus>>) {
    let pidfd = open_pidfd(child.id());
    if let (Some(reaper), Ok(pidfd)) = (Reaper::global(), pidfd) {
        let entry = ReapEntry {
            child,
            pidfd,
            name,
            status,
        };
        if let Err(entry) = reaper.watch(entry) {
            reap_fallback(entry.child, entry.name, entry.status);
        }
        return;
    }
    reap_fallback(child, name, status);
}

fn reap_fallback(mut child: Child, name: OsString, status: Option<mpsc::Sender<ExitStatus>>) {
    let wait_now = move || finish_reap(&mut child, &name, status);
    if let Err(error) = thread::Builder::new()
        .name("child-reaper-fallback".to_owned())
        .spawn(wait_now)
    {
        warn!("cannot spawn fallback reaper thread: {error}");
    }
}

fn finish_reap(child: &mut Child, name: &OsString, status: Option<mpsc::Sender<ExitStatus>>) {
    report_reap(name, child.wait(), status);
}

fn report_reap(
    name: &OsString,
    result: io::Result<ExitStatus>,
    status: Option<mpsc::Sender<ExitStatus>>,
) {
    match result {
        Ok(exit) => {
            if !exit.success() {
                warn!("{} ended: {exit}", name.display());
            }
            if let Some(told) = status {
                let _ = told.send(exit);
            }
        }
        Err(error) => warn!("{} was lost: {error}", name.display()),
    }
}

fn reap_exited_nonblocking(watched: &mut Vec<ReapEntry>) {
    watched.retain_mut(|entry| match entry.child.try_wait() {
        Ok(Some(exit)) => {
            report_reap(&entry.name, Ok(exit), entry.status.take());
            false
        }
        Ok(None) => true,
        Err(error) => {
            report_reap(&entry.name, Err(error), entry.status.take());
            false
        }
    });
}

/// Backoff after a non-`EINTR` `poll` error so the reaper thread never
/// busy-spins while still reaping children that exit.
const REAPER_ERROR_BACKOFF: Duration = Duration::from_millis(50);

fn reap_loop(rx: &mpsc::Receiver<ReapEntry>, wake: &OwnedFd) {
    let mut watched: Vec<ReapEntry> = Vec::new();
    loop {
        if !drain_new(rx, &mut watched) && watched.is_empty() {
            return;
        }
        let (signaled, exited) = match poll_reap(wake, &watched) {
            Ok(ready) => ready,
            Err(error) => {
                warn!("child reaper poll failed: {error}");
                reap_exited_nonblocking(&mut watched);
                thread::sleep(REAPER_ERROR_BACKOFF);
                continue;
            }
        };
        if signaled {
            drain_eventfd(wake);
            drain_new(rx, &mut watched);
        }
        for index in exited.into_iter().rev() {
            let mut entry = watched.swap_remove(index);
            finish_reap(&mut entry.child, &entry.name, entry.status);
        }
    }
}

fn drain_new(rx: &mpsc::Receiver<ReapEntry>, watched: &mut Vec<ReapEntry>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(entry) => watched.push(entry),
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => return false,
        }
    }
}

fn drain_eventfd(wake: &OwnedFd) {
    let mut buf = [0_u8; 8];
    while matches!(
        rustix::io::read(wake, &mut buf),
        Err(rustix::io::Errno::INTR)
    ) {}
}

fn poll_reap(wake: &OwnedFd, watched: &[ReapEntry]) -> io::Result<(bool, Vec<usize>)> {
    let mut fds = Vec::with_capacity(1 + watched.len());
    fds.push(PollFd::new(wake, PollFlags::IN));
    for entry in watched {
        fds.push(PollFd::new(&entry.pidfd, PollFlags::IN));
    }
    loop {
        match rustix::event::poll(&mut fds, None) {
            Ok(_) => break,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let signaled = !fds[0].revents().is_empty();
    let exited = fds[1..]
        .iter()
        .enumerate()
        .filter_map(|(index, fd)| (!fd.revents().is_empty()).then_some(index))
        .collect();
    Ok((signaled, exited))
}

#[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
fn give_open_files_back(command: &mut Command) {
    let Some(&limit) = OPEN_FILES.get() else {
        return;
    };
    // SAFETY: only setrlimit runs between fork and exec, a system call that
    // is safe there.
    unsafe {
        command.pre_exec(move || {
            rustix::process::setrlimit(Resource::Nofile, limit).map_err(io::Error::from)
        });
    }
}

#[expect(unsafe_code, reason = "pre_exec runs between fork and exec")]
fn hand_over(command: &mut Command, moved: &[OwnedFd]) {
    if moved.is_empty() {
        return;
    }
    let mut raw: Vec<i32> = moved.iter().map(AsRawFd::as_raw_fd).collect();
    let above = i32::try_from(raw.len()).map_or(i32::MAX, |count| 3 + count);
    // SAFETY: only fcntl and dup2 run between fork and exec, which are safe
    // there, on descriptors `moved` keeps open through the spawn; nothing
    // is allocated.
    unsafe {
        command.pre_exec(move || {
            // Copied above every place first, so that no descriptor is
            // overwritten before it is moved, and none already in its place
            // keeps its close-on-exec flag. The copies close on exec.
            for fd in &mut raw {
                *fd = libc::fcntl(*fd, libc::F_DUPFD_CLOEXEC, above);
                if *fd < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for (to, &fd) in (3..).zip(&raw) {
                if libc::dup2(fd, to) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// Being the spawner, on the socket Meridian hands it as standard input,
/// until Meridian ends.
pub fn serve() -> ExitCode {
    let socket = match set_up() {
        Ok(socket) => socket,
        Err(error) => {
            warn!("the spawner cannot start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut buffer = vec![0; LONGEST];
    loop {
        match receive::<Ask>(socket.as_fd(), &mut buffer) {
            Ok(None) => return ExitCode::SUCCESS,
            Ok(Some((Ask::Run(run, mut program), fds))) => {
                program.fds = fds;
                let sent = match program.start_inner(false) {
                    Ok(started) => send(
                        socket.as_fd(),
                        &Answer::Started(run, started.pid),
                        &[started.ended.as_fd()],
                    ),
                    Err(error) => {
                        send(socket.as_fd(), &Answer::Failed(run, error.to_string()), &[])
                    }
                };
                if let Err(error) = sent {
                    warn!("the spawner cannot answer: {error}");
                }
            }
            Ok(Some((Ask::StartSession(exported), _))) => {
                thread::spawn(move || crate::session::begin(&exported));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                warn!("the spawner stops: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
}

#[expect(unsafe_code, reason = "standard input is replaced under the process")]
fn set_up() -> io::Result<OwnedFd> {
    let socket = rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdin(), 3)?;
    let nothing = std::fs::File::open("/dev/null")?;
    // SAFETY: standard input is this process's to replace.
    let mut stdin = unsafe { rustix::stdio::take_stdin() };
    rustix::io::dup2(&nothing, &mut stdin)?;
    std::mem::forget(stdin);
    Ok(socket)
}

fn send(socket: BorrowedFd, message: &impl Serialize, fds: &[BorrowedFd]) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FDS))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !fds.is_empty() && !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(io::Error::other(format!(
            "{} descriptors to hand",
            fds.len()
        )));
    }
    rustix::net::sendmsg(
        socket,
        &[IoSlice::new(&bytes)],
        &mut control,
        SendFlags::empty(),
    )?;
    Ok(())
}

fn receive<T: DeserializeOwned>(
    socket: BorrowedFd,
    buffer: &mut Vec<u8>,
) -> io::Result<Option<(T, Vec<OwnedFd>)>> {
    if buffer.len() < LONGEST {
        buffer.resize(LONGEST, 0);
    }
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FDS))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let received = rustix::net::recvmsg(
        socket,
        &mut [IoSliceMut::new(buffer)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let fds: Vec<OwnedFd> = control
        .drain()
        .flat_map(|message| match message {
            RecvAncillaryMessage::ScmRights(fds) => fds.collect(),
            _ => Vec::new(),
        })
        .collect();
    if received.bytes == 0 {
        return Ok(None);
    }
    if received.flags.contains(ReturnFlags::TRUNC) {
        return Err(io::Error::other("a message too long"));
    }
    let message = serde_json::from_slice(&buffer[..received.bytes])?;
    Ok(Some((message, fds)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(unsafe_code, reason = "tests unsafe inherited fd validation")]
    fn inherited_spawner_rejects_stdio_descriptors() {
        // SAFETY: stdio descriptors are rejected before borrowing or adopting.
        unsafe {
            assert!(Spawner::from_inherited_fd(0).is_err());
            assert!(Spawner::from_inherited_fd(2).is_err());
        }
    }

    #[test]
    #[expect(unsafe_code, reason = "tests unsafe inherited fd validation")]
    fn inherited_spawner_rejects_stream_socket() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let raw = std::os::fd::IntoRawFd::into_raw_fd(a);
        // SAFETY: `raw` is exclusively owned here after `into_raw_fd`.
        let result = unsafe { Spawner::from_inherited_fd(raw) };
        let err = result.is_err();
        if err {
            // SAFETY: `from_inherited_fd` rejected `raw` without adopting it.
            let _ = unsafe { OwnedFd::from_raw_fd(raw) };
        }
        assert!(err);
    }

    fn threads_named(expected: &str) -> usize {
        std::fs::read_dir("/proc/self/task")
            .expect("proc task dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                std::fs::read_to_string(entry.path().join("comm"))
                    .is_ok_and(|name| name.trim() == expected)
            })
            .count()
    }

    #[test]
    fn starting_many_children_reuses_a_single_reaper_thread() {
        let started: Vec<Started> = (0..10)
            .map(|index| {
                Program {
                    program: "/bin/sh".into(),
                    args: vec![
                        "-c".into(),
                        if index % 2 == 0 {
                            "sleep 0.1; exit 0".into()
                        } else {
                            "sleep 0.1; exit 7".into()
                        },
                    ],
                    ..Program::default()
                }
                .start()
                .expect("child started")
            })
            .collect();
        assert_eq!(threads_named("child-reaper"), 1);
        assert_eq!(threads_named("child-reaper-fallback"), 0);
        for (index, child) in started.iter().enumerate() {
            let status = child.wait().expect("reaped status");
            let expected = if index % 2 == 0 { 0 } else { 7 };
            assert_eq!(status.code(), Some(expected));
        }
    }

    #[test]
    fn receive_reuses_caller_buffer_without_reallocating() {
        let (left, right) = rustix::net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )
        .expect("socketpair");
        let mut buffer = vec![0; LONGEST];
        let ptr_before = buffer.as_ptr();
        let cap_before = buffer.capacity();
        for seq in 1_u64..=3 {
            send(left.as_fd(), &Answer::Started(seq, 42), &[]).expect("sent");
            let (answer, _) = receive::<Answer>(right.as_fd(), &mut buffer)
                .expect("received")
                .expect("message");
            assert!(matches!(answer, Answer::Started(got, 42) if got == seq));
            assert_eq!(buffer.as_ptr(), ptr_before);
            assert_eq!(buffer.capacity(), cap_before);
        }
    }
}
