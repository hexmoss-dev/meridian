//! Meridian's control socket from the parts of its session: commands told
//! it, and events followed, how things are now coming first, read on the
//! thread's loop as they come.

use std::{
    cell::RefCell,
    ffi::OsString,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    rc::Rc,
};

use serde::de::DeserializeOwned;

const WORD: &str = "\u{1f}";
/// Maximum buffered bytes for a single control-socket line before closing the
/// stream, matching the compositor's 1 MiB line limit.
const MAX_PARTIAL: usize = 1 << 20;

/// Why Meridian gave no answer to go on.
#[derive(Debug, thiserror::Error)]
pub enum AskError {
    #[error("MERIDIAN_SOCKET is not set")]
    NoSocket,
    #[error("meridian did not answer: {0}")]
    Unanswered(#[source] std::io::Error),
    #[error("meridian's answer was not understood: {0}")]
    Misunderstood(#[source] serde_json::Error),
}

fn socket(asked: &str) -> Option<OsString> {
    let socket = std::env::var_os("MERIDIAN_SOCKET");
    if socket.is_none() {
        tracing::warn!("MERIDIAN_SOCKET is not set, so meridian cannot be asked {asked}");
    }
    socket
}

/// Tells Meridian to do what `command` says, as a line of its control
/// socket's words, off the loop.
pub fn tell(command: &str) {
    let Some(socket) = socket(command) else {
        return;
    };
    tell_at(Path::new(&socket), command);
}

fn tell_at(socket: &Path, command: &str) {
    let socket = socket.to_path_buf();
    let command = command.to_owned();
    meridian_loop::spawn(async move {
        let line = format!("{command}\n");
        let sent = meridian_loop::off_thread(move || {
            UnixStream::connect(&socket).and_then(|mut stream| stream.write_all(line.as_bytes()))
        })
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("control socket task panicked")));
        if let Err(error) = sent {
            tracing::warn!("meridian was not told {command}: {error}");
        }
    });
}

/// Asks Meridian `words`, apart by the unit separator, and waits for its
/// answer: a line of JSON.
///
/// # Errors
/// When `MERIDIAN_SOCKET` is unset, or Meridian does not answer.
pub async fn ask(words: &[&str]) -> Result<String, AskError> {
    let socket = std::env::var_os("MERIDIAN_SOCKET").ok_or(AskError::NoSocket)?;
    ask_at(Path::new(&socket), words).await
}

/// Asks Meridian `words`, apart by the unit separator, and reads its JSON
/// answer as `T`.
///
/// # Errors
/// When `MERIDIAN_SOCKET` is unset, Meridian does not answer, or its answer
/// does not read as `T`.
pub async fn ask_json<T: DeserializeOwned>(words: &[&str]) -> Result<T, AskError> {
    let socket = std::env::var_os("MERIDIAN_SOCKET").ok_or(AskError::NoSocket)?;
    ask_json_at(Path::new(&socket), words).await
}

async fn ask_at(socket: &Path, words: &[&str]) -> Result<String, AskError> {
    let socket = socket.to_path_buf();
    let line = format!("{}\n", words.join(WORD));
    meridian_loop::off_thread(move || {
        let mut stream = UnixStream::connect(&socket)?;
        stream.write_all(line.as_bytes())?;
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer)?;
        Ok(answer)
    })
    .await
    .unwrap_or_else(|_| Err(std::io::Error::other("control socket task panicked")))
    .map_err(AskError::Unanswered)
}

async fn ask_json_at<T: DeserializeOwned>(socket: &Path, words: &[&str]) -> Result<T, AskError> {
    let answer = ask_at(socket, words).await?;
    serde_json::from_str(&answer).map_err(AskError::Misunderstood)
}

/// Asks Meridian to type in the keyboard layout numbered `number`, from 1.
pub fn switch_layout(number: usize) {
    tell(&format!("keyboard-layout {number}"));
}

/// Events followed, for as long as this is kept or Meridian sends them.
pub struct Follower {
    #[expect(dead_code, reason = "held for its drop")]
    task: meridian_loop::Task,
    #[expect(dead_code, reason = "held for its drop")]
    source: Rc<RefCell<Option<meridian_loop::Source>>>,
}

/// Follows Meridian's `events`, each told to `heard` as it comes, the
/// state of each first; none when Meridian cannot be reached.
pub fn follow(events: &[&str], heard: impl Fn(&serde_json::Value) + 'static) -> Option<Follower> {
    let socket = socket(&events.join(" "))?;
    Some(follow_at(Path::new(&socket), events, heard))
}

fn follow_at(
    socket: &Path,
    events: &[&str],
    heard: impl Fn(&serde_json::Value) + 'static,
) -> Follower {
    let socket = socket.to_path_buf();
    let label = format!("{events:?}");
    let mut words = vec!["event", "--state"];
    words.extend_from_slice(events);
    let request = format!("{}\n", words.join(WORD));
    let source: Rc<RefCell<Option<meridian_loop::Source>>> = Rc::default();
    let slot = Rc::clone(&source);
    let task = meridian_loop::Task::start(async move {
        let connected = meridian_loop::off_thread(move || {
            let mut stream = UnixStream::connect(&socket)?;
            stream.write_all(request.as_bytes())?;
            stream.set_nonblocking(true)?;
            Ok::<_, std::io::Error>(stream)
        })
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("control socket task panicked")));
        let mut stream = match connected {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!("cannot follow meridian's {label}: {error}");
                return;
            }
        };
        let fd = match stream.try_clone() {
            Ok(clone) => clone.into(),
            Err(error) => {
                tracing::warn!("cannot follow meridian's {label}: {error}");
                return;
            }
        };
        let mut lines = Lines::default();
        match meridian_loop::readable(fd, move || read_events(&mut stream, &mut lines, &heard)) {
            Ok(installed) => {
                *slot.borrow_mut() = Some(installed);
            }
            Err(error) => {
                tracing::warn!("cannot follow meridian's {label}: {error}");
            }
        }
    });
    Follower { task, source }
}

fn read_events(
    stream: &mut UnixStream,
    lines: &mut Lines,
    heard: &impl Fn(&serde_json::Value),
) -> bool {
    let mut chunk = [0; 4096];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) => return false,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::WouldBlock => return true,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => {
                tracing::warn!("cannot read meridian's events: {error}");
                return false;
            }
        };
        let ready = match lines.push(&chunk[..read]) {
            Ok(ready) => ready,
            Err(LineError::Rejected(reason)) => {
                tracing::warn!("meridian refused event subscription: {reason}");
                return false;
            }
            Err(LineError::TooLong) => {
                tracing::warn!("meridian event line exceeded {MAX_PARTIAL} bytes; closing");
                return false;
            }
        };
        for line in ready {
            match serde_json::from_slice(&line) {
                Ok(told) => heard(&told),
                Err(error) => tracing::warn!("meridian told what is not JSON: {error}"),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LineError {
    Rejected(String),
    TooLong,
}

#[derive(Debug, Default)]
struct Lines {
    partial: Vec<u8>,
    answered: bool,
}

impl Lines {
    fn push(&mut self, mut bytes: &[u8]) -> Result<Vec<Vec<u8>>, LineError> {
        let mut lines = Vec::new();
        while !bytes.is_empty() {
            if let Some(end) = bytes.iter().position(|&byte| byte == b'\n') {
                if self.partial.len().saturating_add(end) > MAX_PARTIAL {
                    self.partial.clear();
                    return Err(LineError::TooLong);
                }
                let mut line = std::mem::take(&mut self.partial);
                line.extend_from_slice(&bytes[..end]);
                bytes = &bytes[end + 1..];
                if std::mem::replace(&mut self.answered, true) {
                    lines.push(line);
                } else {
                    check_ok(&line)?;
                }
            } else {
                if self.partial.len().saturating_add(bytes.len()) > MAX_PARTIAL {
                    self.partial.clear();
                    return Err(LineError::TooLong);
                }
                self.partial.extend_from_slice(bytes);
                break;
            }
        }
        Ok(lines)
    }
}

fn check_ok(line: &[u8]) -> Result<(), LineError> {
    let parsed: serde_json::Value =
        serde_json::from_slice(line).map_err(|error| LineError::Rejected(error.to_string()))?;
    if parsed["ok"].as_bool() == Some(true) {
        return Ok(());
    }
    let reason = parsed["error"]
        .as_str()
        .map_or_else(|| parsed.to_string(), str::to_owned);
    Err(LineError::Rejected(reason))
}

/// The keyboard layouts Meridian types in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layouts {
    pub names: Vec<String>,
    pub short: Vec<String>,
    /// The one in use, counted from 1.
    pub active: usize,
}

impl Layouts {
    /// As a `keyboard-layout` event tells them.
    pub fn told(told: &serde_json::Value) -> Self {
        let strings = |key: &str| -> Vec<String> {
            told[key]
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            names: strings("layouts"),
            short: strings("short"),
            active: told["active"]
                .as_u64()
                .and_then(|active| usize::try_from(active).ok())
                .unwrap_or(1),
        }
    }
}

/// The on-screen keys: whether they are up, whether there are any to bring
/// up, the display and height they take from the bottom of, and whether,
/// pulled in from a side edge, they show floating until gone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keys {
    pub shown: bool,
    pub available: bool,
    pub output: Option<String>,
    pub height: i32,
    pub floating: bool,
    pub placed: Option<(i32, i32)>,
}

impl Keys {
    /// As an `on-screen-keyboard` event tells them.
    pub fn told(told: &serde_json::Value) -> Self {
        let placed = told["placed"].as_array().and_then(|pair| {
            let left = i32::try_from(pair.first()?.as_i64()?).ok()?;
            let bottom = i32::try_from(pair.get(1)?.as_i64()?).ok()?;
            Some((left, bottom))
        });
        Self {
            shown: told["shown"].as_bool().unwrap_or(false),
            available: told["available"].as_bool().unwrap_or(false),
            output: told["output"].as_str().map(str::to_owned),
            height: told["height"]
                .as_i64()
                .and_then(|height| i32::try_from(height).ok())
                .unwrap_or(0),
            floating: told["floating"].as_bool().unwrap_or(false),
            placed,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
        rc::Rc,
    };

    use super::*;

    #[test]
    fn lines_cut_across_reads_come_whole_after_the_answer() {
        let mut lines = Lines::default();
        assert_eq!(lines.push(b"{\"ok\":true}\n{\"a\""), Ok(Vec::new()));
        assert_eq!(
            lines.push(b":1}\n{}\n{"),
            Ok(vec![b"{\"a\":1}".to_vec(), b"{}".to_vec()])
        );
    }

    #[test]
    fn lines_rejects_error_response_and_caps_partial_buffer() {
        let mut rejected = Lines::default();
        assert_eq!(
            rejected.push(b"{\"ok\":false,\"error\":\"no events bogus\"}\n"),
            Err(LineError::Rejected("no events bogus".to_owned()))
        );

        let mut capped = Lines::default();
        assert_eq!(capped.push(b"{\"ok\":true}\n"), Ok(Vec::new()));
        let oversized = vec![b'a'; MAX_PARTIAL + 1];
        assert_eq!(capped.push(&oversized), Err(LineError::TooLong));
        assert_eq!(capped.partial, b"");
    }

    #[test]
    fn events_followed_are_told_as_they_come_and_the_request_says_which() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("socket");
        let listener = UnixListener::bind(&path).expect("a socket");
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("followed");
            let mut reader = BufReader::new(stream.try_clone().expect("a clone"));
            let mut request = String::new();
            reader.read_line(&mut request).expect("a request");
            let mut stream = stream;
            stream
                .write_all(b"{\"ok\":true}\n{\"event\":\"keyboard-layout\",\"layouts\":[\"English (US)\"],\"short\":[\"en\"],\"active\":1}\n")
                .expect("an event");
            request
        });
        let heard: Rc<RefCell<Vec<Layouts>>> = Rc::default();
        let kept = Rc::clone(&heard);
        let mut running = meridian_loop::Loop::new().expect("a loop");
        let _follower = follow_at(&path, &["keyboard-layout"], move |told| {
            kept.borrow_mut().push(Layouts::told(told));
        });
        running.turn_until(|| !heard.borrow().is_empty());
        assert_eq!(
            server.join().expect("the server"),
            "event\u{1f}--state\u{1f}keyboard-layout\n"
        );
        assert_eq!(
            *heard.borrow(),
            [Layouts {
                names: vec!["English (US)".to_owned()],
                short: vec!["en".to_owned()],
                active: 1,
            }]
        );
    }

    #[test]
    fn ask_joins_words_and_reads_json_answers() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("socket");
        let listener = UnixListener::bind(&path).expect("a socket");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("asked");
            let mut request = String::new();
            BufReader::new(stream.try_clone().expect("a clone"))
                .read_line(&mut request)
                .expect("a request");
            stream
                .write_all(b"{\"ok\":true,\"value\":7}\n")
                .expect("an answer");
            request
        });
        let mut running = meridian_loop::Loop::new().expect("a loop");
        let answer: Rc<RefCell<Option<Result<serde_json::Value, AskError>>>> = Rc::default();
        let kept = Rc::clone(&answer);
        let socket = path.clone();
        meridian_loop::spawn(async move {
            kept.replace(Some(ask_json_at(&socket, &["get", "two words"]).await));
        });
        running.turn_until(|| answer.borrow().is_some());
        assert_eq!(server.join().expect("the server"), "get\u{1f}two words\n");
        let value = answer.take().expect("answered").expect("valid json");
        assert_eq!(value["value"], 7);

        let missing = directory.path().join("missing");
        let failed: Rc<RefCell<Option<Result<String, AskError>>>> = Rc::default();
        let kept = Rc::clone(&failed);
        meridian_loop::spawn(async move {
            kept.replace(Some(ask_at(&missing, &["ping"]).await));
        });
        running.turn_until(|| failed.borrow().is_some());
        assert!(matches!(
            failed.take().expect("answered"),
            Err(AskError::Unanswered(_))
        ));
    }

    #[test]
    fn tell_sends_a_line_off_the_loop() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("socket");
        let listener = UnixListener::bind(&path).expect("a socket");
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("told");
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).expect("a line");
            line
        });
        let mut running = meridian_loop::Loop::new().expect("a loop");
        tell_at(&path, "overview off");
        let mut line = None;
        running.turn_until(|| {
            if server.is_finished() {
                true
            } else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                false
            }
        });
        line.replace(server.join().expect("the server"));
        assert_eq!(line.as_deref(), Some("overview off\n"));
    }

    #[test]
    fn keys_event_parses_optional_placed_coordinates() {
        let with_placed = serde_json::json!({
            "shown": true,
            "available": true,
            "height": 0,
            "floating": true,
            "placed": [120, 48]
        });
        assert_eq!(Keys::told(&with_placed).placed, Some((120, 48)));

        let without_placed = serde_json::json!({
            "shown": false,
            "available": true,
            "height": 0,
            "floating": false
        });
        assert_eq!(Keys::told(&without_placed).placed, None);
    }
}
