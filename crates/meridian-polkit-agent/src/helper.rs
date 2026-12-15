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
};

use async_io::Async;
use futures_util::{AsyncBufReadExt, AsyncWrite as _, StreamExt, io::BufReader};
use meridian_keyring::sys::Locked;
use rustix::process::{Pid, Signal};

const SOCKET: &str = "/run/polkit/agent-helper.socket";
const HELPER_PATHS: &[&str] = &[
    "/run/wrappers/bin/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/lib/polkit-1/polkit-agent-helper-1",
];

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
            Self::Done(line.starts_with("SUCCESS"))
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
        bytes.push(match escaped {
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 0x0b,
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
                value as u8
            }
            other => other,
        });
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn locked_line(text: &str) -> Locked {
    let mut line = Locked::new(text.len() + 1);
    line[..text.len()].copy_from_slice(text.as_bytes());
    line[text.len()] = b'\n';
    line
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
        let mut command = Command::new(program);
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
        let writer = HelperWriter::new(Async::new(std::fs::File::from(output))?);
        for line in initial {
            writer.send(locked_line(line));
        }
        let mut lines = BufReader::new(Async::new(std::fs::File::from(input))?).lines();
        let over = Rc::new(Cell::new(false));
        let listening = Rc::clone(&over);
        let reader = meridian_loop::Task::start(async move {
            loop {
                let said = match lines.next().await {
                    Some(Ok(line)) => Said::parse(&line),
                    None | Some(Err(_)) => Said::Done(false),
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

    /// Answers what PAM asked.
    pub fn answer(&self, text: &str) {
        if let Some(writer) = &self.writer {
            writer.send(locked_line(text));
        }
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
                    let _ = process.wait();
                });
            }
            None => {}
        }
    }
}

fn connect() -> Option<UnixStream> {
    if !Path::new(SOCKET).exists() {
        return None;
    }
    UnixStream::connect(SOCKET)
        .inspect_err(|error| {
            tracing::warn!("cannot reach polkit's helper at {SOCKET}, running it instead: {error}");
        })
        .ok()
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
mod tests {
    use super::*;

    #[test]
    fn prompts_and_messages_are_told_apart() {
        assert_eq!(
            Said::parse("PAM_PROMPT_ECHO_OFF Password: "),
            Said::Prompt {
                text: "Password: ".into(),
                echo: false
            }
        );
        assert_eq!(
            Said::parse("PAM_PROMPT_ECHO_ON Login:"),
            Said::Prompt {
                text: "Login:".into(),
                echo: true
            }
        );
        assert_eq!(
            Said::parse("PAM_ERROR_MSG Account locked"),
            Said::Error("Account locked".into())
        );
        assert_eq!(
            Said::parse("PAM_TEXT_INFO Touch the key"),
            Said::Info("Touch the key".into())
        );
        assert_eq!(Said::parse("SUCCESS"), Said::Done(true));
        assert_eq!(Said::parse("FAILURE"), Said::Done(false));
    }

    #[test]
    fn a_helper_run_is_answered_until_it_is_done() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("a folder");
        let program = folder.path().join("helper");
        std::fs::write(
            &program,
            "#!/bin/sh\nread cookie\necho 'PAM_PROMPT_ECHO_OFF Password\\072'\nread answer\n\
             [ \"$answer\" = \"$1 $cookie\" ] && echo SUCCESS || echo FAILURE\n",
        )
        .expect("the stand-in helper");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in runs");
        let mut running = meridian_loop::Loop::new().expect("a loop");
        let heard = Rc::new(RefCell::new(Vec::new()));
        let told = Rc::clone(&heard);
        let helper = Helper::run(&program, "someone", "c00k1e", move |said| {
            told.borrow_mut().push(said);
        })
        .expect("the helper runs");
        running.turn_until(|| !heard.borrow().is_empty());
        helper.answer("someone c00k1e");
        running.turn_until(|| heard.borrow().len() == 2);
        assert_eq!(
            *heard.borrow(),
            [
                Said::Prompt {
                    text: "Password:".into(),
                    echo: false
                },
                Said::Done(true)
            ]
        );
    }

    #[test]
    fn a_helper_let_go_of_ends_though_the_loop_takes_the_signals() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("a folder");
        let program = folder.path().join("helper");
        let pid_file = folder.path().join("pid");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n",
                pid_file.display()
            ),
        )
        .expect("the stand-in helper");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in runs");
        let _running = meridian_loop::Loop::new().expect("a loop");
        meridian_loop::quit_on_termination().expect("the signals taken");
        let helper = Helper::run(&program, "someone", "c00k1e", |_| {}).expect("the helper runs");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let pid = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|pid| pid.trim().parse::<u32>().ok())
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the helper did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        drop(helper);
        let running = Path::new("/proc").join(pid.to_string());
        while running.exists() {
            assert!(std::time::Instant::now() < deadline, "the helper goes on");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn escapes_are_undone() {
        assert_eq!(
            unescape(r#"a\tb\\c\ncaf\303\251\"d\""#),
            "a\tb\\c\ncafé\"d\""
        );
        assert_eq!(unescape(r"trailing\"), "trailing");
    }

    #[test]
    fn helper_path_prefers_override_then_existing_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing");
        let existing = dir.path().join("polkit-agent-helper-1");
        std::fs::write(&existing, b"").expect("file");
        let missing_s = missing.to_str().expect("utf8");
        let existing_s = existing.to_str().expect("utf8");

        assert_eq!(
            resolve_helper(Some("/custom/helper"), &[missing_s, existing_s]),
            PathBuf::from("/custom/helper")
        );
        assert_eq!(resolve_helper(None, &[missing_s, existing_s]), existing);
        assert_eq!(resolve_helper(Some(""), &[missing_s]), missing);
    }

    #[test]
    fn socket_helper_delivers_queued_answers_over_nonblocking_socket() {
        use std::{
            io::{BufRead, BufReader},
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            thread,
        };

        let mut running = meridian_loop::Loop::new().expect("a loop");
        let (client, server) = UnixStream::pair().expect("socket pair");
        let helper =
            Helper::from_socket(client, "alice", "c00k1e", |_| {}).expect("socket helper starts");

        let count = 128usize;
        let payload = "p".repeat(4096);
        for index in 0..count {
            helper.answer(&format!("{index}:{payload}"));
        }

        let seen = Arc::new(AtomicUsize::new(0));
        let reader_seen = Arc::clone(&seen);
        let reader = thread::spawn(move || {
            let mut lines = BufReader::new(server).lines();
            assert_eq!(lines.next().expect("user").expect("utf8"), "alice");
            assert_eq!(lines.next().expect("cookie").expect("utf8"), "c00k1e");
            let mut received = 0usize;
            while received < count {
                let line = lines
                    .next()
                    .expect("expected answer line")
                    .expect("valid utf8");
                assert_eq!(line, format!("{received}:{payload}"));
                received += 1;
                reader_seen.store(received, Ordering::Release);
            }
            received
        });

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let timed_out = Rc::new(Cell::new(false));
        let mark_timeout = Rc::clone(&timed_out);
        let _timer = meridian_loop::after(std::time::Duration::from_secs(2), move || {
            mark_timeout.set(true);
        });
        running.turn_until(|| {
            seen.load(Ordering::Acquire) == count
                || timed_out.get()
                || std::time::Instant::now() >= deadline
        });
        drop(helper);
        assert_eq!(
            seen.load(Ordering::Acquire),
            count,
            "all queued answers must be delivered over a non-blocking socket"
        );
        assert_eq!(reader.join().expect("reader finished"), count);
    }

    #[test]
    fn dropping_helper_closes_stdin_so_term_ignoring_child_exits() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().expect("a folder");
        let program = folder.path().join("helper");
        let pid_file = folder.path().join("pid");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\ntrap '' TERM\necho $$ > '{}'\n\
                 IFS= read -r _ || exit 0\n\
                 echo 'PAM_PROMPT_ECHO_OFF Password\\072'\n\
                 IFS= read -r _ || exit 0\n",
                pid_file.display()
            ),
        )
        .expect("stand-in helper");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("executable");

        let mut running = meridian_loop::Loop::new().expect("a loop");
        let prompted = Rc::new(Cell::new(false));
        let mark_prompted = Rc::clone(&prompted);
        let helper = Helper::run(&program, "someone", "c00k1e", move |said| {
            if matches!(said, Said::Prompt { .. }) {
                mark_prompted.set(true);
            }
        })
        .expect("helper runs");
        running.turn_until(|| prompted.get());
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("pid written")
            .trim()
            .parse()
            .expect("numeric pid");
        drop(helper);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let proc_dir = Path::new("/proc").join(pid.to_string());
        while proc_dir.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "term-ignoring helper did not exit after stdin closed"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
