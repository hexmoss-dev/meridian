use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    pin::pin,
    rc::{Rc, Weak},
    time::{Duration, Instant, SystemTime},
};

use futures_util::{AsyncReadExt, AsyncWriteExt};
use meridian_applets::{folders, program::Manifest};
use serde_json::{Value, json};

use super::{Program, cut, edited, fit, journal::ErrorLog, notice, scope::Scope, session};

/// How long it waits to start the program again after each end in a row.
const BACKOFF: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(5)];
const ENDS_TO_BREAK: usize = 3;
const BROKEN_WITHIN: Duration = Duration::from_mins(1);
/// How long a broken one waits to be tried again the first time, as what
/// it needs may not have been there yet, and each time after.
const FIRST_RETRY: Duration = Duration::from_mins(5);
const RETRY: Duration = Duration::from_mins(30);
/// The longest line read from a program; one longer is passed over.
const LONGEST_LINE: usize = 1 << 20;
const LOGGED_BAD_LINES: usize = 3;
const SHOWN_CHARS: usize = 200;
const CHUNK: usize = 64 * 1024;
/// How many lines wait to be written to a program that reads none, beside
/// its newest settings and the newest value of each slider, which take
/// the place of those before them.
const MAX_WAITING: usize = 64;
/// Per-process rate limit on applet-originated desktop notifications.
const MAX_NOTICES_PER_WINDOW: usize = 5;
const NOTICE_WINDOW: Duration = Duration::from_secs(10);

thread_local! {
    static SHARED: RefCell<HashMap<PathBuf, Weak<Process>>> = RefCell::default();
    pub(super) static PROCESSES: RefCell<Vec<Weak<Process>>> = RefCell::default();
}

pub(super) struct Process {
    pub(super) manifest: Manifest,
    pub(super) name: String,
    pub(super) instances: RefCell<Vec<Weak<Program>>>,
    pub(super) process: RefCell<Option<Running>>,
    scope: RefCell<Option<Scope>>,
    pub(super) queue: RefCell<Waiting>,
    pub(super) writing: Cell<bool>,
    ends: RefCell<Vec<Instant>>,
    /// When it last started, and how many times it was left broken since
    /// it last ran a while.
    pub(super) started: Cell<Option<Instant>>,
    breaks: Cell<u32>,
    error: RefCell<String>,
    error_log: ErrorLog,
    /// How many lines it wrote that are no JSON objects since it started.
    bad_lines: Cell<usize>,
    /// Whether what it showed was cut since it started.
    cut: Cell<bool>,
    restart: RefCell<Option<meridian_loop::Source>>,
    notice_times: RefCell<VecDeque<Instant>>,
    notice_throttled: Cell<bool>,
    pub(super) held: Cell<bool>,
    pub(super) saved: Cell<Option<SystemTime>>,
}

impl Process {
    pub(super) fn of(manifest: Manifest, instance: &str) -> (Rc<Self>, bool) {
        if !manifest.shared {
            return (Self::new(manifest, instance.to_owned()), true);
        }
        let folder = manifest.folder.clone();
        // One running from a manifest edited since goes once its last
        // instance is started again from the new one.
        if let Some(process) = SHARED
            .with_borrow(|shared| shared.get(&folder).and_then(Weak::upgrade))
            .filter(|process| process.manifest == manifest)
        {
            return (process, false);
        }
        let name = manifest.id.clone();
        let process = Self::new(manifest, name);
        SHARED.with_borrow_mut(|shared| {
            shared.retain(|_, process| process.strong_count() > 0);
            shared.insert(folder, Rc::downgrade(&process));
        });
        (process, true)
    }

    pub(super) fn new(manifest: Manifest, name: String) -> Rc<Self> {
        let process = Rc::new(Self {
            manifest,
            name,
            instances: RefCell::default(),
            process: RefCell::default(),
            scope: RefCell::default(),
            queue: RefCell::default(),
            writing: Cell::new(false),
            ends: RefCell::default(),
            started: Cell::new(None),
            breaks: Cell::new(0),
            error: RefCell::default(),
            error_log: ErrorLog::default(),
            bad_lines: Cell::new(0),
            cut: Cell::new(false),
            restart: RefCell::default(),
            notice_times: RefCell::default(),
            notice_throttled: Cell::new(false),
            held: Cell::new(false),
            saved: Cell::new(None),
        });
        PROCESSES.with_borrow_mut(|processes| {
            processes.retain(|process| process.strong_count() > 0);
            processes.push(Rc::downgrade(&process));
        });
        process
    }

    pub(super) fn instances(&self) -> Vec<Rc<Program>> {
        self.instances
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect()
    }

    pub(super) fn spawn(self: &Rc<Self>) {
        if self
            .instances()
            .iter()
            .any(|program| !program.secrets_read.get())
        {
            self.held.set(true);
            return;
        }
        let scope = Scope::new();
        let command = scope.as_ref().map_or_else(
            || vec![self.manifest.exec.clone().into_os_string()],
            |scope| scope.command(&self.name, &self.manifest.exec),
        );
        let mut launcher = async_process::Command::new(&command[0]);
        launcher
            .args(&command[1..])
            .current_dir(&self.manifest.folder)
            .stdin(async_process::Stdio::piped())
            .stdout(async_process::Stdio::piped())
            .stderr(async_process::Stdio::piped())
            .kill_on_drop(true);
        if !self.manifest.shared
            && let Some(program) = self.instances().first()
        {
            launcher.env("MERIDIAN_APPLET_INSTANCE", &program.instance);
            launcher.env("MERIDIAN_APPLET_PLACE", program.place);
        }
        match folders::make(&self.name) {
            Ok(made) => {
                for (variable, folder) in folders::VARIABLES.iter().zip(made) {
                    launcher.env(variable, folder);
                }
            }
            Err(error) => tracing::warn!("no folders of its own for {}: {error}", self.name),
        }
        let mut process = match launcher.spawn() {
            Ok(process) => process,
            Err(error) => {
                self.error.replace(error.to_string());
                self.ended();
                return;
            }
        };
        self.queue.borrow_mut().clear();
        self.writing.set(false);
        self.bad_lines.set(0);
        self.cut.set(false);
        self.started.set(Some(Instant::now()));
        self.saved.set(edited::saved(&self.manifest));
        self.read_lines(&mut process);
        let input = Rc::new(RefCell::new(process.stdin.take()));
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let (weak, waited) = (Rc::downgrade(self), Rc::clone(&input));
        meridian_loop::spawn(async move {
            let ended = {
                let ended = async {
                    let _ = process.status().await;
                    true
                };
                let stopped = async {
                    let _ = stopped.recv().await;
                    false
                };
                futures_util::future::select(pin!(ended), pin!(stopped))
                    .await
                    .factor_first()
                    .0
            };
            // Stopped, it is killed as it is dropped here.
            drop(process);
            if ended
                && let Some(running) = weak.upgrade()
                && running.is_current_input(&waited)
            {
                running.process.replace(None);
                running.scope.replace(None);
                running.ended();
            }
        });
        self.process.replace(Some(Running { _stop: stop, input }));
        self.scope.replace(scope);
        if self.manifest.protocol >= 2 {
            self.send(&json!({
                "event": "hello",
                "protocol": meridian_applets::program::PROTOCOL,
                "features": meridian_applets::program::FEATURES,
            }));
        }
        for program in self.instances() {
            program.introduce();
        }
        if self.manifest.protocol >= 2 {
            for event in session::as_it_is(tell_all) {
                self.send(&event);
            }
        }
    }

    fn read_lines(self: &Rc<Self>, process: &mut async_process::Child) {
        if let Some(stdout) = process.stdout.take() {
            let (mut lines, weak) = (Lines::new(stdout, &self.name), Rc::downgrade(self));
            meridian_loop::spawn(async move {
                while let Some(line) = lines.next().await {
                    let Some(running) = weak.upgrade() else {
                        break;
                    };
                    running.take_in(&line);
                }
            });
        }
        if let Some(stderr) = process.stderr.take() {
            let (mut lines, weak) = (Lines::new(stderr, &self.name), Rc::downgrade(self));
            meridian_loop::spawn(async move {
                while let Some(line) = lines.next().await {
                    let Some(running) = weak.upgrade() else {
                        break;
                    };
                    if !line.trim().is_empty() {
                        running.error_log.log(&running.name, line.trim_end());
                        running
                            .error
                            .replace(cut(line.trim(), SHOWN_CHARS).to_owned());
                    }
                }
            });
        }
    }

    fn take_in(&self, line: &str) {
        match serde_json::from_str::<Value>(line) {
            Ok(Value::Object(mut update)) => {
                if fit(&mut update) && !self.cut.replace(true) {
                    tracing::warn!(
                        "applet {} shows more than the shell takes; the rest is cut",
                        self.name
                    );
                }
                let named = update.remove("instance").filter(|_| self.manifest.shared);
                let meant_for = |program: &Program| {
                    named
                        .as_ref()
                        .is_none_or(|named| named.as_str() == Some(program.instance.as_str()))
                };
                // Posted once, for all the instances it is meant for.
                if let Some(Value::Object(notice)) = update.remove("notify")
                    && let Some(program) = self
                        .instances()
                        .into_iter()
                        .find(|program| meant_for(program))
                {
                    if allow_notice(&mut self.notice_times.borrow_mut(), Instant::now()) {
                        self.notice_throttled.set(false);
                        notice::post(&program, &notice);
                    } else if !self.notice_throttled.replace(true) {
                        tracing::warn!(
                            "applet {} sent too many notifications; throttling",
                            self.name
                        );
                    }
                }
                for program in self.instances() {
                    if meant_for(&program) && program.state.borrow_mut().merge(&update) {
                        program.notify_soon();
                    }
                }
            }
            Ok(_) => self.bad_line("a line that is no object", line),
            Err(error) => self.bad_line(&error.to_string(), line),
        }
    }

    fn bad_line(&self, why: &str, line: &str) {
        let count = self.bad_lines.get() + 1;
        self.bad_lines.set(count);
        if count <= LOGGED_BAD_LINES {
            let shown = cut(line, SHOWN_CHARS);
            tracing::warn!("applet {}: {why}: {shown}", self.name);
        } else if count == LOGGED_BAD_LINES + 1 {
            tracing::warn!(
                "applet {}: more lines that are no JSON objects, not logged",
                self.name
            );
        }
    }

    fn show_broken(&self, broken: Option<&str>) {
        for program in self.instances() {
            program.state.borrow_mut().broken = broken.map(str::to_owned);
            program.notify();
        }
    }

    fn ended(self: &Rc<Self>) {
        let now = Instant::now();
        if self
            .started
            .get()
            .is_some_and(|started| now.duration_since(started) >= BROKEN_WITHIN)
        {
            self.breaks.set(0);
        }
        let ends = {
            let mut ends = self.ends.borrow_mut();
            ends.retain(|end| now.duration_since(*end) < BROKEN_WITHIN);
            ends.push(now);
            ends.len()
        };
        if ends >= ENDS_TO_BREAK {
            let error = self.error.borrow().clone();
            tracing::warn!("applet {} keeps ending, the last error: {error}", self.name);
            self.show_broken(Some(&error));
            let breaks = self.breaks.get();
            self.breaks.set(breaks + 1);
            self.start_after(if breaks == 0 { FIRST_RETRY } else { RETRY });
            return;
        }
        self.start_after(BACKOFF[(ends - 1).min(BACKOFF.len() - 1)]);
    }

    fn start_after(self: &Rc<Self>, wait: Duration) {
        let weak = Rc::downgrade(self);
        let restart = meridian_loop::after(wait, move || {
            if let Some(process) = weak.upgrade() {
                process.restart.replace(None);
                process.show_broken(None);
                process.spawn();
            }
        });
        self.restart.replace(Some(restart));
    }

    pub(super) fn restart(self: &Rc<Self>) {
        self.restart.take();
        self.ends.borrow_mut().clear();
        self.breaks.set(0);
        self.process.take();
        self.scope.replace(None);
        self.show_broken(None);
        self.spawn();
    }

    fn is_current_input(&self, input: &Rc<RefCell<Option<async_process::ChildStdin>>>) -> bool {
        self.process
            .borrow()
            .as_ref()
            .is_some_and(|now| Rc::ptr_eq(&now.input, input))
    }

    pub(super) fn send(self: &Rc<Self>, event: &Value) {
        let Some(input) = (self.process.borrow().as_ref()).map(|running| Rc::clone(&running.input))
        else {
            return;
        };
        if !self.queue.borrow_mut().push(event) {
            tracing::warn!(
                "applet {} reads nothing it is told; what it is told is left out",
                self.name
            );
        }
        if self.writing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            loop {
                let Some(process) = weak.upgrade() else {
                    return;
                };
                if !process.is_current_input(&input) {
                    return;
                }
                let Some(line) = process.queue.borrow_mut().pop() else {
                    process.writing.set(false);
                    return;
                };
                drop(process);
                // Out of its cell while it is written to, and back after.
                let Some(mut stdin) = input.take() else {
                    return;
                };
                let written = stdin.write_all(line.as_bytes()).await;
                input.replace(Some(stdin));
                if written.is_err() {
                    if let Some(process) = weak.upgrade()
                        && process.is_current_input(&input)
                    {
                        process.writing.set(false);
                    }
                    return;
                }
            }
        });
    }
}

fn tell_all(event: &Value) {
    let processes: Vec<Rc<Process>> =
        PROCESSES.with_borrow(|processes| processes.iter().filter_map(Weak::upgrade).collect());
    for process in processes {
        if process.manifest.protocol >= 2 {
            process.send(event);
        }
    }
}

pub(super) struct Running {
    pub(super) _stop: async_channel::Sender<()>,
    pub(super) input: Rc<RefCell<Option<async_process::ChildStdin>>>,
}

#[derive(Default)]
pub(super) struct Waiting {
    pub(super) lines: VecDeque<(Option<String>, String)>,
    /// Whether one was left out since it started.
    full: bool,
}

impl Waiting {
    pub(super) fn push(&mut self, event: &Value) -> bool {
        let stands_in = stands_in(event);
        if stands_in.is_some() {
            self.lines.retain(|(waiting, _)| *waiting != stands_in);
        } else if self.lines.len() >= MAX_WAITING {
            return std::mem::replace(&mut self.full, true);
        }
        self.lines.push_back((stands_in, format!("{event}\n")));
        true
    }

    pub(super) fn pop(&mut self) -> Option<String> {
        self.lines.pop_front().map(|(_, line)| line)
    }

    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.full = false;
    }
}

/// What `event` tells all of, so that a later one makes it stale: the
/// settings of an instance, or the value of one of its sliders.
fn stands_in(event: &Value) -> Option<String> {
    match event["event"].as_str()? {
        "settings" => Some(format!("settings {}", event["instance"])),
        "card" if event.get("value").is_some() => {
            Some(format!("value {} {}", event["instance"], event["id"]))
        }
        _ => None,
    }
}

/// The lines a program writes, not held up by bytes that are no UTF-8,
/// each read up to [`LONGEST_LINE`]: one longer is passed over, so that a
/// program writing without end cannot fill the shell's memory.
struct Lines<R> {
    stream: R,
    instance: String,
    read: Vec<u8>,
    searched: usize,
    skipping: bool,
}

impl<R: futures_util::AsyncRead + Unpin> Lines<R> {
    fn new(stream: R, instance: &str) -> Self {
        Self {
            stream,
            instance: instance.to_owned(),
            read: Vec::new(),
            searched: 0,
            skipping: false,
        }
    }

    async fn next(&mut self) -> Option<String> {
        loop {
            let unsearched = &self.read[self.searched..];
            if let Some(end) = unsearched.iter().position(|&byte| byte == b'\n') {
                let end = self.searched + end;
                self.searched = 0;
                let line: Vec<u8> = self.read.drain(..=end).collect();
                if std::mem::take(&mut self.skipping) {
                    continue;
                }
                return Some(String::from_utf8_lossy(&line[..end]).into_owned());
            }
            if self.read.len() > LONGEST_LINE {
                if !self.skipping {
                    tracing::warn!(
                        "applet {}: passing over a line longer than {LONGEST_LINE} bytes",
                        self.instance
                    );
                }
                self.read.clear();
                self.skipping = true;
            }
            self.searched = self.read.len();
            // What is read is often there at once, a thread having read it
            // ahead: the loop runs what waits, drawing first, before more,
            // so that a program writing without a pause cannot keep the
            // shell from drawing; its pipe fills and holds it back instead.
            meridian_loop::yield_now().await;
            let mut chunk = vec![0; CHUNK];
            let read = self.stream.read(&mut chunk).await.ok()?;
            let chunk = &chunk[..read];
            if chunk.is_empty() {
                let last = std::mem::take(&mut self.read);
                return (!last.is_empty() && !self.skipping)
                    .then(|| String::from_utf8_lossy(&last).into_owned());
            }
            self.read.extend_from_slice(chunk);
        }
    }
}

pub(super) fn allow_notice(recent: &mut VecDeque<Instant>, now: Instant) -> bool {
    while let Some(&front) = recent.front() {
        if now.saturating_duration_since(front) >= NOTICE_WINDOW {
            recent.pop_front();
        } else {
            break;
        }
    }
    if recent.len() >= MAX_NOTICES_PER_WINDOW {
        return false;
    }
    recent.push_back(now);
    true
}
