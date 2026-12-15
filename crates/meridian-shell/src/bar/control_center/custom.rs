//! Tiles the user makes, which run commands: a button runs one and closes
//! the card, a toggle one to switch on and another to switch off, and a
//! third tells whether it is on. That one runs as the card opens and
//! after each switch; it is on while it exits with 0, and the first line
//! it prints shows under the title. A toggle with none stays as it was
//! last switched.

use std::{collections::HashMap, ffi::OsStr, os::unix::process::CommandExt, time::Duration};

use futures_util::AsyncReadExt as _;
use meridian_config::groups;
use meridian_toolkit::Sender;
use rustix::process::{Pid, Signal};

use super::{Event, controls::Control};
use crate::{
    apps,
    bar::{Bars, Message},
    config,
};

const DEFAULT_ICON: &str = "utilities-terminal-symbolic";
/// How long a check has to tell, before it is stopped.
const CHECK_TIME: Duration = Duration::from_secs(2);
// Caps captured stdout per tile check because only the first trimmed line is
// displayed; reading past this limit would allow unbounded memory growth.
const MAX_CHECK_STDOUT: u64 = 8 * 1024;

#[derive(Clone)]
pub(in crate::bar) enum CustomEvent {
    Kept,
    Checked(String, Option<(bool, String)>),
    Ran(String),
}

pub(super) struct Made {
    toggle: bool,
    command: String,
    off_command: String,
    check: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Told {
    pub(super) on: bool,
    pub(super) line: String,
}

pub(super) struct Custom {
    _following: config::Following,
    controls: Vec<Control>,
    told: HashMap<String, Told>,
    checking: HashMap<String, meridian_loop::Task>,
}

fn heard(heard: CustomEvent) -> Message {
    Message::Center(Event::Custom(heard))
}

impl Custom {
    pub(super) fn new(sender: &Sender<Message>) -> Self {
        let sender = sender.clone();
        let following = config::follow::<groups::ControlCenter>(move |_| {
            sender.send(heard(CustomEvent::Kept));
        });
        let mut custom = Self {
            _following: following,
            controls: Vec::new(),
            told: HashMap::new(),
            checking: HashMap::new(),
        };
        custom.controls = Self::kept();
        custom
    }

    fn kept() -> Vec<Control> {
        config::get::<groups::ControlCenter>()
            .custom_tiles
            .into_iter()
            .map(|tile| {
                let icon = if tile.icon.is_empty() {
                    DEFAULT_ICON.to_owned()
                } else {
                    tile.icon
                };
                let made = Made {
                    toggle: tile.kind == "toggle",
                    command: tile.command,
                    off_command: tile.off_command,
                    check: tile.check,
                };
                Control::made(&tile.id, tile.title, icon, made)
            })
            .collect()
    }

    pub(super) fn controls(&self) -> impl Iterator<Item = &Control> {
        self.controls.iter()
    }

    pub(super) fn told(&self, id: &str) -> Told {
        self.told.get(id).cloned().unwrap_or_default()
    }
}

impl Bars {
    pub(super) fn custom_heard(&mut self, event: CustomEvent) {
        match event {
            CustomEvent::Kept => {
                let custom = &mut self.center.custom;
                custom.controls = Custom::kept();
                let ids: Vec<String> = custom
                    .controls
                    .iter()
                    .map(|control| control.id.clone().into_owned())
                    .collect();
                custom.told.retain(|id, _| ids.contains(id));
                custom.checking.retain(|id, _| ids.contains(id));
                for id in ids {
                    if !self.center.custom.told.contains_key(&id) {
                        self.check(&id);
                    }
                }
            }
            CustomEvent::Checked(id, told) => {
                let custom = &mut self.center.custom;
                custom.checking.remove(&id);
                if let Some((on, line)) = told {
                    custom.told.insert(id, Told { on, line });
                }
            }
            CustomEvent::Ran(id) => self.check(&id),
        }
    }

    pub(in crate::bar) fn check_made(&mut self) {
        let ids: Vec<String> = (self.center.custom.controls.iter())
            .map(|control| control.id.clone().into_owned())
            .collect();
        for id in ids {
            self.check(&id);
        }
    }

    fn check(&mut self, id: &str) {
        let custom = &mut self.center.custom;
        let Some(made) = (custom.controls.iter())
            .find(|control| control.id == id)
            .and_then(|control| control.made.as_ref())
            .filter(|made| !made.check.is_empty())
        else {
            return;
        };
        let (sender, command, id) = (self.sender.clone(), made.check.clone(), id.to_owned());
        let checked = id.clone();
        let checking = meridian_loop::Task::start(async move {
            let told = check(&command).await;
            sender.send(heard(CustomEvent::Checked(checked, told)));
        });
        custom.checking.insert(id, checking);
    }

    pub(super) fn made_pressed(&mut self, id: &str) {
        let custom = &mut self.center.custom;
        let Some(made) = (custom.controls.iter())
            .find(|control| control.id == id)
            .and_then(|control| control.made.as_ref())
        else {
            return;
        };
        if !made.toggle {
            run(&made.command, || ());
            self.menu_closed();
            return;
        }
        let told = custom.told.entry(id.to_owned()).or_default();
        told.on = !told.on;
        let command = if told.on || made.off_command.is_empty() {
            &made.command
        } else {
            &made.off_command
        };
        let (sender, id) = (self.sender.clone(), id.to_owned());
        run(command, move || sender.send(heard(CustomEvent::Ran(id))));
    }
}

struct ProcessGroupGuard {
    child: async_process::Child,
    finished: bool,
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if !self.finished
            && let Ok(pid) = i32::try_from(self.child.id())
            && let Some(pgid) = Pid::from_raw(pid)
        {
            let _ = rustix::process::kill_process_group(pgid, Signal::KILL);
        }
    }
}

async fn check(command: &str) -> Option<(bool, String)> {
    check_within(command, CHECK_TIME).await
}

async fn check_within(command: &str, timeout: Duration) -> Option<(bool, String)> {
    let mut std_command = std::process::Command::new("sh");
    std_command
        .args([OsStr::new("-c"), OsStr::new(command)])
        .process_group(0);
    let mut guard = ProcessGroupGuard {
        child: async_process::Command::from(std_command)
            .stdout(async_process::Stdio::piped())
            .stderr(async_process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .inspect_err(|error| tracing::warn!("cannot run {command:?}: {error}"))
            .ok()?,
        finished: false,
    };
    let stdout = guard.child.stdout.take();
    let run = async {
        let read_stdout = async {
            let mut bytes = Vec::new();
            if let Some(stdout) = stdout {
                let _ = stdout.take(MAX_CHECK_STDOUT).read_to_end(&mut bytes).await;
            }
            bytes
        };
        let (status, bytes) = futures_util::future::join(guard.child.status(), read_stdout).await;
        status.map(|status| (status, bytes))
    };
    match meridian_loop::within(timeout, run).await {
        Some(Ok((status, bytes))) => {
            guard.finished = true;
            let line = String::from_utf8_lossy(&bytes)
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            Some((status.success(), line))
        }
        Some(Err(error)) => {
            tracing::warn!("cannot hear from {command:?}: {error}");
            None
        }
        None => {
            tracing::warn!("{command:?} took too long to tell, stopped");
            None
        }
    }
}

fn run(command: &str, ended: impl FnOnce() + 'static) {
    let (mut builder, scoped) =
        apps::scoped_command("sh", "app-meridian-control-center-tile", "app.slice", None);
    let started = builder
        .args([OsStr::new("-c"), OsStr::new(command)])
        .spawn();
    let mut process = match started {
        Ok(process) => process,
        Err(error) => {
            tracing::warn!("cannot run {command:?}: {error}");
            return;
        }
    };
    if !scoped {
        meridian_loop::spawn(apps::put_in_scope(
            "control-center-tile".to_owned(),
            process.id(),
        ));
    }
    meridian_loop::spawn(async move {
        let _ = process.status().await;
        ended();
    });
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell,
        rc::Rc,
        time::{Duration, Instant},
    };

    use super::check_within;

    fn process_running(pid: i32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some((_, rest)) = stat.rsplit_once(") ") else {
            return false;
        };
        !matches!(rest.as_bytes().first(), Some(b'Z' | b'X' | b'x'))
    }

    #[test]
    fn timed_out_custom_check_kills_grandchild_process_group() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("child.pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());

        let mut running = meridian_loop::Loop::new().expect("event loop");
        let done = Rc::new(Cell::new(false));
        let mark_done = Rc::clone(&done);
        meridian_loop::spawn(async move {
            let result = check_within(&script, Duration::from_millis(250)).await;
            assert!(result.is_none());
            mark_done.set(true);
        });
        running.turn_until(|| done.get());

        let pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("grandchild pid written")
            .trim()
            .parse()
            .expect("numeric pid");
        let deadline = Instant::now() + Duration::from_millis(500);
        while process_running(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let alive = process_running(pid);
        if alive && let Some(raw) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process(raw, rustix::process::Signal::KILL);
        }
        assert!(
            !alive,
            "timed-out custom check left grandchild {pid} running"
        );
    }

    #[test]
    fn custom_check_caps_stdout_and_returns_first_line() {
        let mut running = meridian_loop::Loop::new().expect("event loop");
        let got = Rc::new(std::cell::RefCell::new(None));
        let store = Rc::clone(&got);
        meridian_loop::spawn(async move {
            let outcome = check_within(
                "printf 'ready\\n'; head -c 262144 /dev/zero | tr '\\0' 'x'",
                Duration::from_secs(2),
            )
            .await;
            *store.borrow_mut() = Some(outcome);
        });
        running.turn_until(|| got.borrow().is_some());
        let outcome = got.borrow().clone().expect("completed");
        assert_eq!(outcome.map(|(_, line)| line), Some("ready".to_owned()));
    }
}
