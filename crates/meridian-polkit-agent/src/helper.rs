//! A conversation with polkit's helper, which runs PAM as root for one user
//! and one request, and tells polkitd itself when the user proved who they
//! are.
//!
//! The helper is reached through the socket polkitd's systemd unit listens
//! on, or else run as the setuid program. Either way it is sent the user's
//! name, the request's cookie and then the answers to what PAM asks, a line
//! each, and it sends back PAM's prompts and messages, escaped a line each,
//! until SUCCESS or FAILURE.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    pin::Pin,
    process::{Child, Command, Stdio},
    rc::Rc,
    task::{Poll, Waker},
    time::{Duration, Instant},
};

use async_io::Async;
use futures_util::{AsyncBufRead, AsyncBufReadExt, AsyncWrite as _, io::BufReader};
use meridian_keyring::sys::Locked;
use rustix::process::{Pid, Signal};

const SOCKET: &str = "/run/polkit/agent-helper.socket";
// Polkit helper protocol lines carry short PAM prompts or status words; 8 KiB
// bounds stdout buffering against unbounded output.
const MAX_HELPER_LINE_BYTES: usize = 8192;
const HELPER_PATHS: &[&str] = &[
    "/run/wrappers/bin/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/lib/polkit-1/polkit-agent-helper-1",
];
// Bounds how long a worker thread polls for a canceled setuid helper to exit
// so stuck PAM modules cannot permanently occupy off-thread pool workers.
const HELPER_REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// What the helper tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// PAM asks something, to be shown as typed when `echo`.
    Prompt {
        text: String,
        echo: bool,
    },
    Error(String),
    Info(String),
    /// The helper is done, the user authenticated or not.
    Done(bool),
}

impl Said {
    fn parse(line: &str) -> Self {
        let line = unescape(line);
        let rest = |prefix: &str| line.strip_prefix(prefix).map(str::to_owned);
        if let Some(text) = rest("PAM_PROMPT_ECHO_OFF ") {
            Self::Prompt { text, echo: false }
        } else if let Some(text) = rest("PAM_PROMPT_ECHO_ON ") {
            Self::Prompt { text, echo: true }
        } else if let Some(text) = rest("PAM_ERROR_MSG ") {
            Self::Error(text)
        } else if let Some(text) = rest("PAM_TEXT_INFO ") {
            Self::Info(text)
        } else {
            Self::Done(line.trim_end() == "SUCCESS")
        }
    }
}

fn unescape(line: &str) -> String {
    let mut bytes = Vec::with_capacity(line.len());
    let mut rest = line.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let Some((&escaped, after)) = rest.split_first() else {
            break;
        };
        rest = after;
        match escaped {
            b'b' => bytes.push(0x08),
            b'f' => bytes.push(0x0c),
            b'n' => bytes.push(b'\n'),
            b'r' => bytes.push(b'\r'),
            b't' => bytes.push(b'\t'),
            b'v' => bytes.push(0x0b),
            b'0'..=b'7' => {
                let mut value = u32::from(escaped - b'0');
                for _ in 0..2 {
                    match rest.split_first() {
                        Some((&digit @ b'0'..=b'7', after)) => {
                            value = value * 8 + u32::from(digit - b'0');
                            rest = after;
                        }
                        _ => break,
                    }
                }
                if let Ok(byte) = u8::try_from(value) {
                    bytes.push(byte);
                } else {
                    bytes.extend_from_slice("\u{FFFD}".as_bytes());
                }
            }
            other => bytes.push(other),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn has_line_control(text: &str) -> bool {
    text.bytes().any(|byte| matches!(byte, b'\n' | b'\r' | 0))
}

fn validate_user(user: &str) -> io::Result<()> {
    if user.is_empty() || user.starts_with('-') || has_line_control(user) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid polkit helper user",
        ));
    }
    Ok(())
}

fn validate_cookie(cookie: &str) -> io::Result<()> {
    if cookie.is_empty() || has_line_control(cookie) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid polkit helper cookie",
        ));
    }
    Ok(())
}

fn try_locked_line(text: &str) -> io::Result<Locked> {
    if has_line_control(text) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "helper line contains control bytes",
        ));
    }
    let mut line = Locked::new(text.len() + 1);
    line[..text.len()].copy_from_slice(text.as_bytes());
    line[text.len()] = b'\n';
    Ok(line)
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return String::from_utf8(buf)
                .map(Some)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        }
        if let Some(newline) = available.iter().position(|&byte| byte == b'\n') {
            if buf.len().saturating_add(newline) > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "helper line exceeds limit",
                ));
            }
            buf.extend_from_slice(&available[..newline]);
            reader.consume_unpin(newline + 1);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return String::from_utf8(buf)
                .map(Some)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        }
        let chunk_len = available.len();
        if buf.len().saturating_add(chunk_len) > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "helper line exceeds limit",
            ));
        }
        buf.extend_from_slice(available);
        reader.consume_unpin(chunk_len);
    }
}

struct HelperWriter {
    output: Rc<RefCell<Option<Async<std::fs::File>>>>,
    queue: Rc<RefCell<VecDeque<Locked>>>,
    wake: Rc<Cell<Option<Waker>>>,
    closed: Rc<Cell<bool>>,
    _task: meridian_loop::Task,
}

impl HelperWriter {
    fn new(output: Async<std::fs::File>) -> Self {
        let output = Rc::new(RefCell::new(Some(output)));
        let queue = Rc::new(RefCell::new(VecDeque::<Locked>::new()));
        let wake = Rc::new(Cell::new(None::<Waker>));
        let closed = Rc::new(Cell::new(false));
        let task = meridian_loop::Task::start(drain_helper_writes(
            Rc::clone(&output),
            Rc::clone(&queue),
            Rc::clone(&wake),
            Rc::clone(&closed),
        ));
        Self {
            output,
            queue,
            wake,
            closed,
            _task: task,
        }
    }

    fn send(&self, bytes: Locked) {
        if self.closed.get() {
            return;
        }
        self.queue.borrow_mut().push_back(bytes);
        if let Some(waker) = self.wake.take() {
            waker.wake();
        }
    }
}

async fn drain_helper_writes(
    output: Rc<RefCell<Option<Async<std::fs::File>>>>,
    queue: Rc<RefCell<VecDeque<Locked>>>,
    wake: Rc<Cell<Option<Waker>>>,
    closed: Rc<Cell<bool>>,
) {
    loop {
        let next = std::future::poll_fn(|cx| {
            if let Some(chunk) = queue.borrow_mut().pop_front() {
                Poll::Ready(Some(chunk))
            } else if closed.get() {
                Poll::Ready(None)
            } else {
                wake.set(Some(cx.waker().clone()));
                Poll::Pending
            }
        })
        .await;
        let Some(chunk) = next else {
            return;
        };
        if let Err(error) = write_all_async(&output, &chunk).await {
            if !closed.get() {
                tracing::warn!("could not answer polkit's helper: {error}");
            }
            closed.set(true);
            queue.borrow_mut().clear();
            return;
        }
    }
}

async fn write_all_async(
    output: &Rc<RefCell<Option<Async<std::fs::File>>>>,
    bytes: &[u8],
) -> io::Result<()> {
    let mut written = 0;
    while written < bytes.len() {
        let count = std::future::poll_fn(|cx| {
            let mut slot = output.borrow_mut();
            let Some(file) = slot.as_mut() else {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "helper output closed",
                )));
            };
            Pin::new(file).poll_write(cx, &bytes[written..])
        })
        .await?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write helper answer",
            ));
        }
        written += count;
    }
    Ok(())
}

impl Drop for HelperWriter {
    fn drop(&mut self) {
        self.closed.set(true);
        // Drop the file descriptor immediately so stdin EOF does not wait for
        // the aborted writer future to be polled.
        self.output.borrow_mut().take();
        if let Some(waker) = self.wake.take() {
            waker.wake();
        }
        self.queue.borrow_mut().clear();
    }
}

/// A running helper. Dropping it ends the conversation.
pub struct Helper {
    writer: Option<HelperWriter>,
    reader: Option<meridian_loop::Task>,
    far_end: Option<FarEnd>,
    over: Rc<Cell<bool>>,
}

enum FarEnd {
    Socket(UnixStream),
    Process(Child),
}

impl Helper {
    /// Starts authenticating `user` for the request with `cookie`, calling
    /// `heard` with what the helper says until it is done.
    pub fn start(user: &str, cookie: &str, heard: impl Fn(Said) + 'static) -> io::Result<Self> {
        validate_user(user)?;
        validate_cookie(cookie)?;
        if let Some(connection) = connect() {
            Self::from_socket(connection, user, cookie, heard)
        } else {
            let program = helper_program();
            Self::run(&program, user, cookie, heard)
        }
    }

    fn from_socket(
        connection: UnixStream,
        user: &str,
        cookie: &str,
        heard: impl Fn(Said) + 'static,
    ) -> io::Result<Self> {
        validate_user(user)?;
        validate_cookie(cookie)?;
        let output = connection.try_clone()?;
        let input = connection.try_clone()?;
        Self::converse(
            output.into(),
            input.into(),
            FarEnd::Socket(connection),
            &[user, cookie],
            heard,
        )
    }

    fn run(
        program: &Path,
        user: &str,
        cookie: &str,
        heard: impl Fn(Said) + 'static,
    ) -> io::Result<Self> {
        validate_user(user)?;
        validate_cookie(cookie)?;
        let mut command = Command::new(program);
        for var in meridian_watchdog::VARIABLES {
            command.env_remove(var);
        }
        command
            .arg(user)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // The loop takes SIGTERM and SIGINT through a mask the helper
        // would otherwise inherit, and then could not be ended.
        meridian_loop::unblock_signals(&mut command);
        let mut process = command.spawn()?;
        let input = process.stdout.take().expect("asked for a pipe");
        let output = process.stdin.take().expect("asked for a pipe");
        Self::converse(
            output.into(),
            input.into(),
            FarEnd::Process(process),
            &[cookie],
            heard,
        )
    }

    fn converse(
        output: OwnedFd,
        input: OwnedFd,
        far_end: FarEnd,
        initial: &[&str],
        heard: impl Fn(Said) + 'static,
    ) -> io::Result<Self> {
        let mut encoded = Vec::with_capacity(initial.len());
        for line in initial {
            encoded.push(try_locked_line(line)?);
        }
        let writer = HelperWriter::new(Async::new(std::fs::File::from(output))?);
        for line in encoded {
            writer.send(line);
        }
        let mut lines = BufReader::new(Async::new(std::fs::File::from(input))?);
        let over = Rc::new(Cell::new(false));
        let listening = Rc::clone(&over);
        let reader = meridian_loop::Task::start(async move {
            loop {
                let said = match read_bounded_line(&mut lines, MAX_HELPER_LINE_BYTES).await {
                    Ok(Some(line)) => Said::parse(&line),
                    Ok(None) | Err(_) => Said::Done(false),
                };
                if listening.get() {
                    return;
                }
                let done = matches!(said, Said::Done(_));
                listening.set(done);
                heard(said);
                if done {
                    return;
                }
            }
        });
        Ok(Self {
            writer: Some(writer),
            reader: Some(reader),
            far_end: Some(far_end),
            over,
        })
    }

    /// Answers what PAM asked, returning `false` when `text` contains line
    /// control bytes or the helper writer is gone.
    pub fn answer(&self, text: &str) -> bool {
        let Ok(line) = try_locked_line(text) else {
            return false;
        };
        let Some(writer) = &self.writer else {
            return false;
        };
        writer.send(line);
        true
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.over.set(true);
        // Close stdin and stdout before signaling or waiting so a setuid
        // helper that refuses SIGTERM with EPERM exits on stdin EOF.
        self.writer.take();
        self.reader.take();
        match self.far_end.take() {
            Some(FarEnd::Socket(connection)) => {
                let _ = connection.shutdown(std::net::Shutdown::Both);
            }
            Some(FarEnd::Process(mut process)) => {
                // Not waited for yet, its id is still its own.
                if let Some(pid) = Pid::from_raw(process.id().cast_signed()) {
                    let _ = rustix::process::kill_process(pid, Signal::TERM);
                }
                meridian_loop::spawn_off_thread(move || {
                    let deadline = Instant::now() + HELPER_REAP_TIMEOUT;
                    loop {
                        match process.try_wait() {
                            Ok(Some(_)) | Err(_) => return,
                            Ok(None) if Instant::now() >= deadline => {
                                tracing::debug!(
                                    "polkit helper did not exit within {HELPER_REAP_TIMEOUT:?}"
                                );
                                return;
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                        }
                    }
                });
            }
            None => {}
        }
    }
}

fn is_root_peer_uid(uid: u32) -> bool {
    uid == 0
}

fn connect() -> Option<UnixStream> {
    if !Path::new(SOCKET).exists() {
        return None;
    }
    let stream = UnixStream::connect(SOCKET)
        .inspect_err(|error| {
            tracing::warn!("cannot reach polkit's helper at {SOCKET}, running it instead: {error}");
        })
        .ok()?;
    let cred = match rustix::net::sockopt::socket_peercred(&stream) {
        Ok(cred) => cred,
        Err(error) => {
            tracing::warn!(
                "cannot verify polkit helper peer at {SOCKET}, running helper instead: {error}"
            );
            return None;
        }
    };
    if !is_root_peer_uid(cred.uid.as_raw()) {
        tracing::warn!(
            "polkit helper socket at {SOCKET} has non-root peer uid {}, running helper instead",
            cred.uid.as_raw()
        );
        return None;
    }
    Some(stream)
}

fn helper_program() -> PathBuf {
    resolve_helper(option_env!("MERIDIAN_POLKIT_AGENT_HELPER"), HELPER_PATHS)
}

fn resolve_helper(configured: Option<&str>, fallbacks: &[&str]) -> PathBuf {
    if let Some(path) = configured.filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    fallbacks
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .or_else(|| fallbacks.last().map(Path::new))
        .unwrap_or_else(|| Path::new("/usr/lib/polkit-1/polkit-agent-helper-1"))
        .to_path_buf()
}

#[cfg(test)]
mod tests;
