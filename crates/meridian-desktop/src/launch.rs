//! Starting an app from its desktop entry: its command line, in a
//! terminal when it asks for one, or over D-Bus when it is activatable,
//! the activation token handed to it either way.

use std::{
    collections::HashMap,
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
};

use rustix::{
    event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll},
    process::{Pid, PidfdFlags, pidfd_open},
};
use zbus::zvariant::Value;

use crate::{Action, DesktopEntry, Target, defaults::Associations, mime::Database, terminal};

const APPLICATION: &str = "org.freedesktop.Application";

/// How an app is started.
#[derive(Default)]
pub struct Launch<'a> {
    /// The token the app takes to come forward, from the compositor.
    pub token: Option<String>,
    /// Variables set, or taken away for none, beside the launcher's own.
    pub environment: Vec<(String, Option<String>)>,
    /// The terminal an app that asks for one runs in.
    pub terminal: Option<&'a DesktopEntry>,
    /// The session bus, to start an app D-Bus activates; without it such
    /// an app is run by its command line, when it has one.
    pub bus: Option<&'a zbus::Connection>,
    /// Start the process inside a systemd scope under `app.slice` pre-exec via
    /// `systemd-run --user --scope` when a user systemd manager is available.
    pub scope: bool,
    /// Extra arguments appended to each expanded `Exec=` command.
    pub extra_args: Vec<String>,
}

/// A process started for an app.
#[derive(Debug)]
pub struct Launched {
    pub pid: u32,
    /// Readable once the process has ended; none when it ended before it
    /// could be opened.
    pub pidfd: Option<OwnedFd>,
    /// Whether the process was already placed in a systemd scope pre-exec.
    pub scoped: bool,
    /// The systemd scope unit name when placed in a scope pre-exec.
    pub scope_unit: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} has no command line to run")]
    NoCommand(String),
    #[error("{0} asks for a terminal, and there is none")]
    NoTerminal(String),
    #[error("{0} did not start: {1}")]
    Spawn(String, #[source] std::io::Error),
    #[error("{0} was not activated: {1}")]
    Bus(String, #[source] Box<zbus::Error>),
    #[error("nothing opens {0}")]
    NoApp(String),
}

/// Starts `app` on `targets`: the processes started, none when D-Bus
/// started it.
///
/// # Errors
/// When it has no way to be started, or starting it failed.
pub async fn launch(
    app: &DesktopEntry,
    targets: &[Target],
    launch: &Launch<'_>,
) -> Result<Vec<Launched>, Error> {
    if app.dbus_activatable()
        && (launch.extra_args.is_empty() || app.exec().is_none())
        && let Some(bus) = launch.bus
    {
        let data = platform_data(launch.token.as_deref());
        let reply = if targets.is_empty() {
            call(bus, app, "Activate", &(data,)).await
        } else {
            let uris: Vec<String> = targets.iter().map(Target::uri).collect();
            call(bus, app, "Open", &(uris, data)).await
        };
        return reply.map(|()| Vec::new());
    }
    let commands = app
        .commands(targets)
        .ok_or_else(|| Error::NoCommand(app.id().to_owned()))?;
    commands
        .into_iter()
        .map(|mut command| {
            command.extend(launch.extra_args.iter().cloned());
            run(app, command, launch)
        })
        .collect()
}

/// Asks `app` to do `action`, one its desktop entry offers.
///
/// # Errors
/// As [`launch`].
pub async fn launch_action(
    app: &DesktopEntry,
    action: &Action,
    launch: &Launch<'_>,
) -> Result<Vec<Launched>, Error> {
    if app.dbus_activatable()
        && let Some(bus) = launch.bus
    {
        let data = platform_data(launch.token.as_deref());
        let body = (action.id.as_str(), Vec::<Value<'_>>::new(), data);
        return call(bus, app, "ActivateAction", &body)
            .await
            .map(|()| Vec::new());
    }
    let commands = app
        .action_commands(action)
        .ok_or_else(|| Error::NoCommand(format!("{} {}", app.id(), action.id)))?;
    commands
        .into_iter()
        .map(|command| run(app, command, launch))
        .collect()
}

fn platform_data(token: Option<&str>) -> HashMap<&'static str, Value<'_>> {
    token
        .map(|token| {
            HashMap::from([
                ("activation-token", Value::from(token)),
                ("desktop-startup-id", Value::from(token)),
            ])
        })
        .unwrap_or_default()
}

async fn call<B>(
    bus: &zbus::Connection,
    app: &DesktopEntry,
    method: &str,
    body: &B,
) -> Result<(), Error>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let name = app.app_id();
    bus.call_method(
        Some(name),
        object_path(name).as_str(),
        Some(APPLICATION),
        method,
        body,
    )
    .await
    .map(drop)
    .map_err(|error| Error::Bus(app.id().to_owned(), Box::new(error)))
}

/// The object an activatable app is at: its id with `.` as `/` and `-`
/// as `_`.
pub fn object_path(app_id: &str) -> String {
    format!("/{}", app_id.replace('.', "/").replace('-', "_"))
}

fn env_overrides_systemd(environment: &[(String, Option<String>)]) -> bool {
    environment
        .iter()
        .any(|(name, _)| name == "DBUS_SESSION_BUS_ADDRESS" || name == "XDG_RUNTIME_DIR")
}

fn scope_unit_from_prefix(prefix: &[std::ffi::OsString]) -> Option<String> {
    prefix
        .iter()
        .find_map(|arg| arg.to_str()?.strip_prefix("--unit=").map(str::to_owned))
}

fn build_command(
    app: &DesktopEntry,
    program: &str,
    arguments: &[String],
    launch: &Launch<'_>,
) -> (Command, Option<String>) {
    let scoped_prefix = if launch.scope && !env_overrides_systemd(&launch.environment) {
        let prefix = format!("app-meridian-{}", crate::system::unit_escape(app.app_id()));
        crate::system::scope_prefix(&prefix, "app.slice", Some(&app.name()))
    } else {
        None
    };
    let scope_unit = scoped_prefix
        .as_ref()
        .and_then(|(_, prefix)| scope_unit_from_prefix(prefix));
    let mut process = if let Some((systemd_run, prefix)) = scoped_prefix {
        let mut command = Command::new(systemd_run);
        command.args(prefix).arg(program).args(arguments);
        command
    } else {
        let mut command = Command::new(program);
        command.args(arguments);
        command
    };
    process
        .stdin(Stdio::null())
        // A group of its own, so a signal to the launcher's group does not
        // reach every app it started.
        .process_group(0);
    if let Some(folder) = app.working_folder().filter(|folder| folder.is_dir()) {
        process.current_dir(folder);
    }
    for (name, value) in &launch.environment {
        match value {
            Some(value) => process.env(name, value),
            None => process.env_remove(name),
        };
    }
    if let Some(token) = &launch.token {
        process
            .env("XDG_ACTIVATION_TOKEN", token)
            .env("DESKTOP_STARTUP_ID", token);
    }
    (process, scope_unit)
}

struct PendingChild {
    child: Child,
    pidfd: Option<OwnedFd>,
}

struct Reaper {
    incoming: Arc<Mutex<Vec<PendingChild>>>,
    wake: OwnedFd,
}

impl Reaper {
    fn start() -> io::Result<Self> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let wake_thread = wake.try_clone()?;
        let incoming = Arc::new(Mutex::new(Vec::new()));
        let incoming_thread = Arc::clone(&incoming);
        std::thread::Builder::new()
            .name("launched-reaper".to_owned())
            .spawn(move || reap_loop(&incoming_thread, &wake_thread))?;
        Ok(Self { incoming, wake })
    }

    fn watch(&self, child: Child, pidfd: Option<OwnedFd>) {
        self.incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(PendingChild { child, pidfd });
        if let Err(error) = rustix::io::write(&self.wake, &1u64.to_ne_bytes())
            && error != rustix::io::Errno::AGAIN
        {
            tracing::warn!("launched-reaper wake write failed: {error}");
        }
    }
}

static REAPER: Mutex<Option<Reaper>> = Mutex::new(None);

fn reap_in_background(child: Child, pidfd: Option<OwnedFd>) -> io::Result<()> {
    let mut slot = REAPER.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.is_none() {
        *slot = Some(Reaper::start()?);
    }
    if let Some(reaper) = slot.as_ref() {
        reaper.watch(child, pidfd);
    }
    Ok(())
}

fn drain_exited(children: &mut Vec<PendingChild>) {
    children.retain_mut(|pending| matches!(pending.child.try_wait(), Ok(None)));
}

fn poll_children(wake: &OwnedFd, children: &[PendingChild]) {
    let mut pollfds = Vec::with_capacity(children.len() + 1);
    pollfds.push(PollFd::new(wake, PollFlags::IN));
    let mut all_have_pidfd = true;
    for pending in children {
        if let Some(fd) = pending.pidfd.as_ref() {
            pollfds.push(PollFd::new(fd, PollFlags::IN));
        } else {
            all_have_pidfd = false;
        }
    }
    let fallback = (!all_have_pidfd).then_some(Timespec {
        tv_sec: 0,
        tv_nsec: 250_000_000,
    });
    match poll(&mut pollfds, fallback.as_ref()) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(error) => {
            tracing::warn!("launched-reaper poll failed: {error}");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    if !pollfds[0].revents().is_empty() {
        let mut drained = [0u8; 8];
        if let Err(error) = rustix::io::read(wake, &mut drained)
            && error != rustix::io::Errno::AGAIN
        {
            tracing::warn!("launched-reaper wake read failed: {error}");
        }
    }
}

fn reap_loop(incoming: &Mutex<Vec<PendingChild>>, wake: &OwnedFd) {
    let mut children = Vec::new();
    loop {
        {
            let mut queued = incoming.lock().unwrap_or_else(PoisonError::into_inner);
            children.append(&mut queued);
        }
        drain_exited(&mut children);
        poll_children(wake, &children);
    }
}

/// Runs `command` as `app`, as [`launch`] runs its command lines: for
/// one put together of its command line and more.
///
/// # Errors
/// When it asks for a terminal and has none, or did not start.
pub fn run(
    app: &DesktopEntry,
    command: Vec<String>,
    launch: &Launch<'_>,
) -> Result<Launched, Error> {
    let command = if app.terminal() {
        let terminal = launch
            .terminal
            .ok_or_else(|| Error::NoTerminal(app.id().to_owned()))?;
        terminal::wrap(terminal, &command)
            .ok_or_else(|| Error::NoCommand(terminal.id().to_owned()))?
    } else {
        command
    };
    let Some((program, arguments)) = command.split_first() else {
        return Err(Error::NoCommand(app.id().to_owned()));
    };
    let (mut process, scope_unit) = build_command(app, program, arguments, launch);
    let scoped = scope_unit.is_some();
    let child = process
        .spawn()
        .map_err(|error| Error::Spawn(app.id().to_owned(), error))?;
    let pid = child.id();
    let pidfd =
        Pid::from_raw(pid.cast_signed()).and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok());
    let reaper_pidfd = pidfd
        .as_ref()
        .and_then(|fd| fd.as_fd().try_clone_to_owned().ok());
    if let Err(error) = reap_in_background(child, reaper_pidfd) {
        tracing::warn!("{} is not waited for: {error}", app.id());
    }
    Ok(Launched {
        pid,
        pidfd,
        scoped,
        scope_unit,
    })
}

/// The app that opens `target` by default, as the session's lists and the
/// installed apps say.
///
/// # Errors
/// When no app opens it.
pub fn opener(target: &Target) -> Result<DesktopEntry, Error> {
    opener_in(
        target,
        &crate::apps::all(),
        &Associations::load(),
        &Database::load(),
    )
    .cloned()
}

/// [`opener`] among `apps`, by `associations` and `types`.
///
/// # Errors
/// When no app opens it.
pub fn opener_in<'a>(
    target: &Target,
    apps: &'a [DesktopEntry],
    associations: &Associations,
    types: &Database,
) -> Result<&'a DesktopEntry, Error> {
    let kind = kind_of(target, types);
    associations
        .default_for(&kind, apps, types)
        .ok_or_else(|| Error::NoApp(format!("{}, a {kind}", target.uri())))
}

/// The type a target is opened as: the scheme of an address other than a
/// file's, else the file's type.
pub fn kind_of(target: &Target, types: &Database) -> String {
    if let Some(path) = target.local_path() {
        return types.guess_file(&path);
    }
    let uri = target.uri();
    let scheme = uri
        .split_once(':')
        .map_or(uri.as_str(), |(scheme, _)| scheme);
    format!("x-scheme-handler/{}", scheme.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_opens_by_its_scheme_and_a_file_by_its_type() {
        let types = Database::load_from(&[]);
        let kind = |target| kind_of(&target, &types);
        assert_eq!(
            kind(Target::Uri("HTTPS://example.org/a:b".to_owned())),
            "x-scheme-handler/https"
        );
        assert_eq!(
            kind(Target::Uri("mailto:a@example.org".to_owned())),
            "x-scheme-handler/mailto"
        );
        assert_eq!(kind(Target::Uri("file:///".to_owned())), "inode/directory");
        assert_eq!(object_path("org.example.Bus-App"), "/org/example/Bus_App");
    }

    #[test]
    fn env_overrides_systemd_blocks_runtime_dir_and_bus_changes() {
        assert!(env_overrides_systemd(&[(
            "XDG_RUNTIME_DIR".to_owned(),
            Some("/tmp/isolated".to_owned()),
        )]));
        assert!(env_overrides_systemd(&[(
            "XDG_RUNTIME_DIR".to_owned(),
            None,
        )]));
        assert!(env_overrides_systemd(&[(
            "DBUS_SESSION_BUS_ADDRESS".to_owned(),
            Some("unix:path=/tmp/bus".to_owned()),
        )]));
        assert!(!env_overrides_systemd(&[
            ("WAYLAND_DISPLAY".to_owned(), Some("wayland-1".to_owned())),
            ("WATCHDOG_USEC".to_owned(), None),
        ]));
    }

    #[test]
    fn shared_reaper_reaps_children_without_thread_per_child() {
        let key_file = crate::KeyFile::parse(
            "[Desktop Entry]\nType=Application\nName=Reaper\nExec=/bin/sh -c true\n",
        );
        let app = DesktopEntry::of(
            "org.example.Reaper",
            std::path::Path::new("/tmp/org.example.Reaper.desktop"),
            key_file,
        )
        .expect("desktop entry");
        let launch = Launch::default();

        // Warm the single shared reaper thread once.
        let warmup = run(
            &app,
            vec!["/bin/sh".into(), "-c".into(), "true".into()],
            &launch,
        )
        .expect("warmup launch");
        if let Some(fd) = warmup.pidfd.as_ref() {
            let mut fds = [PollFd::new(fd, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: 5,
                tv_nsec: 0,
            };
            poll(&mut fds, Some(&timeout)).expect("warmup pidfd poll");
        }

        let count_reaper_threads = || -> usize {
            std::fs::read_dir("/proc/self/task")
                .expect("read /proc/self/task")
                .filter_map(Result::ok)
                .filter(|entry| {
                    std::fs::read_to_string(entry.path().join("comm"))
                        .is_ok_and(|comm| comm.trim() == "launched-reaper")
                })
                .count()
        };
        let ready_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while count_reaper_threads() == 0 && std::time::Instant::now() < ready_deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(count_reaper_threads(), 1);

        let launched: Vec<Launched> = (0..4)
            .map(|_| {
                run(
                    &app,
                    vec!["/bin/sh".into(), "-c".into(), "sleep 0.05".into()],
                    &launch,
                )
                .expect("child launch")
            })
            .collect();
        assert_eq!(
            count_reaper_threads(),
            1,
            "launching multiple children must share one reaper thread"
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for child in &launched {
            let pid = Pid::from_raw(child.pid.cast_signed()).expect("valid pid");
            while rustix::process::test_kill_process(pid).is_ok() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "child {} was not reaped in time",
                    child.pid
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn extra_args_append_to_exec_and_bypass_dbus_activation() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("record.sh");
        let output = dir.path().join("args.txt");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
                output.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let app = DesktopEntry::of(
            "org.example.BusApp.desktop",
            &dir.path().join("org.example.BusApp.desktop"),
            crate::KeyFile::parse(&format!(
                "[Desktop Entry]\nType=Application\nName=BusApp\nDBusActivatable=true\nExec={} --base %U\n",
                script.display()
            )),
        )
        .unwrap();
        let launching = Launch {
            extra_args: vec!["--tray".to_owned(), "with space".to_owned()],
            ..Launch::default()
        };
        let started = zbus::block_on(launch(&app, &[], &launching)).unwrap();
        assert_eq!(started.len(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !output.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let recorded = std::fs::read_to_string(&output).unwrap();
        assert_eq!(recorded, "--base\n--tray\nwith space\n");
    }
}
