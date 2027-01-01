//! Shell commands and preferred apps run in the session.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    os::unix::{ffi::OsStrExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::ExitStatus,
};

use meridian_desktop::{DesktopEntry, terminal};

use super::State;
use crate::{
    cursor::{LaunchEvent, LaunchId},
    session,
    spawner::{self, Program, Started},
};

type LaunchTracker = (LaunchId, calloop::channel::Sender<LaunchEvent>);

const CONFIG_DIRS_DEFAULT: &str = "/etc/xdg";

const FALLBACK_TERMINAL_ENTRIES: [&str; 8] = [
    "org.hexmoss.Caret.desktop",
    "org.gnome.Ptyxis.desktop",
    "org.gnome.Console.desktop",
    "foot.desktop",
    "Alacritty.desktop",
    "kitty.desktop",
    "org.kde.konsole.desktop",
    "xterm.desktop",
];

const FALLBACK_TERMINAL_PROGRAMS: [&str; 8] = [
    "caret",
    "ptyxis",
    "kgx",
    "foot",
    "alacritty",
    "kitty",
    "konsole",
    "xterm",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TerminalLaunch {
    Env {
        id: String,
    },
    Commands {
        id: String,
        description: Option<String>,
        commands: Vec<Vec<String>>,
    },
    DbusActivate {
        app_id: String,
    },
}

impl State {
    pub(crate) fn program_name(command: &str) -> &str {
        command
            .split_whitespace()
            .next()
            .and_then(|program| program.rsplit('/').next())
            .filter(|name| !name.is_empty())
            .unwrap_or("command")
    }

    /// Runs a shell command in the session, reaped once it ends.
    pub fn spawn(&self, command: &str) {
        self.dispatch_command(command, |_| {});
    }

    fn start_launch_tracker(&mut self, app_id: Option<String>) -> Option<LaunchTracker> {
        if self.locked() {
            return None;
        }
        let tx = self.runtime.startup_cursor.events_sender()?;
        let launch = self.begin_spawner_launch(app_id, std::time::Instant::now());
        Some((launch, tx))
    }

    /// Runs a shell command that starts an app in a scope of its own under
    /// `app.slice`, pre-exec via `systemd-run --user --scope` when user
    /// systemd is running and no custom test bus overrides the session bus.
    pub fn spawn_app(&mut self, command: &str, id: &str) {
        let tracker = self.start_launch_tracker(Some(id.to_owned()));
        dispatch_scoped(
            self.runtime.spawner.as_ref(),
            self.environment.clone(),
            "/bin/sh".into(),
            vec!["-c".into(), command.into()],
            id,
            None,
            tracker,
        );
    }

    /// Resolves and starts the preferred terminal emulator off the compositor
    /// loop without requiring `xdg-terminal-exec`.
    pub fn spawn_terminal(&mut self) {
        let spawner = self.runtime.spawner.clone();
        let environment = self.environment.clone();
        let tracker = self.start_launch_tracker(None);
        let launch_id = tracker.as_ref().map(|(id, _)| *id);
        if let Err(error) = std::thread::Builder::new()
            .name("terminal-launch".to_owned())
            .spawn(move || launch_terminal_tracked(spawner.as_ref(), &environment, tracker))
        {
            tracing::warn!("cannot start terminal launcher thread: {error}");
            if let Some(id) = launch_id {
                self.complete_startup_launch_by_id(id, std::time::Instant::now());
            }
        }
    }

    /// Runs a shell command in the session, and quits once it ends, or at
    /// once when it cannot run.
    pub fn spawn_to_end(&self, command: &str) {
        let (ended, heard) = calloop::channel::channel::<Result<Option<ExitStatus>, ()>>();
        let inserted = self.loop_handle.insert_source(heard, |event, (), state| {
            match event {
                calloop::channel::Event::Msg(Err(())) => state.startup_status.set(127),
                calloop::channel::Event::Msg(Ok(Some(status))) => {
                    state.startup_status.set(status_byte(status));
                }
                calloop::channel::Event::Msg(Ok(None)) | calloop::channel::Event::Closed => {}
            }
            state.stop();
        });
        if inserted.is_err() {
            tracing::warn!("cannot follow {command}: quitting");
            self.stop();
            return;
        }
        let label = command.to_owned();
        self.dispatch_command(command, move |started| {
            let Some(started) = started else {
                // As a shell says of a command it cannot run.
                let _ = ended.send(Err(()));
                return;
            };
            let wait_ended = ended.clone();
            if let Err(error) = std::thread::Builder::new()
                .name("startup-wait".to_owned())
                .spawn(move || {
                    let _ = wait_ended.send(Ok(started.wait()));
                })
            {
                tracing::warn!("cannot follow {label}: {error}");
                let _ = ended.send(Ok(None));
            }
        });
    }

    pub(crate) fn startup_status(&self) -> u8 {
        self.startup_status.get()
    }

    fn dispatch_command(
        &self,
        command: &str,
        on_done: impl FnOnce(Option<Started>) + Send + 'static,
    ) {
        dispatch_program(
            self.runtime.spawner.as_ref(),
            self.environment.clone(),
            "/bin/sh".into(),
            vec!["-c".into(), command.into()],
            command,
            on_done,
        );
    }
}

fn dispatch_program(
    spawner: Option<&spawner::Spawner>,
    environment: Vec<(OsString, OsString)>,
    program: OsString,
    args: Vec<OsString>,
    label: &str,
    on_done: impl FnOnce(Option<Started>) + Send + 'static,
) {
    let job = Program {
        program,
        args,
        environment,
        ..Program::default()
    };
    let label = label.to_owned();
    spawner::dispatch(spawner, job, move |result| {
        let started = result
            .inspect_err(|error| tracing::warn!("could not run {label}: {error}"))
            .ok();
        on_done(started);
    });
}

fn report_launch_named(tracker: Option<&LaunchTracker>, app_id: &str) {
    if let Some((id, tx)) = tracker {
        let _ = tx.send(LaunchEvent::Named {
            id: *id,
            app_id: app_id.to_owned(),
        });
    }
}

fn report_launch_started(tracker: Option<LaunchTracker>, started: Option<Started>) {
    let Some((id, tx)) = tracker else {
        return;
    };
    let event = match started {
        Some(started) => LaunchEvent::Started {
            id,
            ended: started.ended,
        },
        None => LaunchEvent::Failed { id },
    };
    let _ = tx.send(event);
}

fn dispatch_scoped(
    spawner: Option<&spawner::Spawner>,
    environment: Vec<(OsString, OsString)>,
    program: OsString,
    args: Vec<OsString>,
    id: &str,
    description: Option<&str>,
    tracker: Option<LaunchTracker>,
) {
    let custom_bus = session::bus_address(&environment, session::BusType::Session);
    if custom_bus.is_none() {
        let prefix = format!("app-meridian-{}", meridian_desktop::system::unit_escape(id));
        if let Some((systemd_run, mut scoped_args)) =
            meridian_desktop::system::scope_prefix(&prefix, "app.slice", description)
        {
            scoped_args.push(program);
            scoped_args.extend(args);
            dispatch_program(
                spawner,
                environment,
                systemd_run.into(),
                scoped_args,
                id,
                move |started| report_launch_started(tracker, started),
            );
            return;
        }
    }
    let scope_id = id.to_owned();
    dispatch_program(spawner, environment, program, args, id, move |started| {
        let Some(started) = started else {
            report_launch_started(tracker, None);
            return;
        };
        let pid = started.pid;
        report_launch_started(tracker, Some(started));
        let label = scope_id.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("app-scope".to_owned())
            .spawn(move || {
                if let Some(bus) = session::bus(custom_bus.as_deref()) {
                    session::put_in_scope(&bus, &scope_id, pid);
                }
            })
        {
            tracing::warn!("cannot place {label} in scope: {error}");
        }
    });
}

fn status_byte(status: ExitStatus) -> u8 {
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal));
    code.map_or(1, |code| u8::try_from(code & 0xff).unwrap_or(1))
}

fn env_var(environment: &[(OsString, OsString)], name: &str) -> Option<OsString> {
    environment
        .iter()
        .rev()
        .find(|(set, _)| set == name)
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var_os(name))
}

fn absolute_path(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

fn split_absolute_dirs(value: Option<OsString>, fallback: &str) -> Vec<PathBuf> {
    let parse = |bytes: &[u8]| -> Vec<PathBuf> {
        bytes
            .split(|&byte| byte == b':')
            .map(|folder| PathBuf::from(OsStr::from_bytes(folder)))
            .filter(|folder| folder.is_absolute())
            .collect()
    };
    match value.map(|raw| parse(raw.as_bytes())) {
        Some(dirs) if !dirs.is_empty() => dirs,
        _ => parse(fallback.as_bytes()),
    }
}

fn config_folders_in(variable: &impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let home = absolute_path(variable("HOME")).unwrap_or_else(|| PathBuf::from("/"));
    let config_home =
        absolute_path(variable("XDG_CONFIG_HOME")).unwrap_or_else(|| home.join(".config"));
    let mut folders = vec![config_home];
    for folder in split_absolute_dirs(variable("XDG_CONFIG_DIRS"), CONFIG_DIRS_DEFAULT) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

fn desktops_in(variable: &impl Fn(&str) -> Option<OsString>) -> Vec<String> {
    let parsed: Vec<String> = variable("XDG_CURRENT_DESKTOP")
        .map(|raw| {
            raw.to_string_lossy()
                .split(':')
                .filter(|desktop| !desktop.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if parsed.is_empty() {
        vec!["Meridian".to_owned()]
    } else {
        parsed
    }
}

fn terminal_lists_in(
    config_folders: &[PathBuf],
    data_folders: &[PathBuf],
    desktops: &[String],
) -> Vec<PathBuf> {
    let names: Vec<String> = desktops
        .iter()
        .map(|desktop| format!("{}-xdg-terminals.list", desktop.to_lowercase()))
        .chain(["xdg-terminals.list".to_owned()])
        .collect();
    config_folders
        .iter()
        .cloned()
        .chain(
            data_folders
                .iter()
                .map(|folder| folder.join("xdg-terminal-exec")),
        )
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .collect()
}

fn find_program_in(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let runnable = |candidate: &Path| {
        rustix::fs::access(candidate, rustix::fs::Access::EXEC_OK).is_ok() && candidate.is_file()
    };
    if program.contains('/') {
        let candidate = PathBuf::from(program);
        return runnable(&candidate).then_some(candidate);
    }
    path.map(std::env::split_paths)?
        .map(|folder| folder.join(program))
        .find(|candidate| runnable(candidate))
}

fn entry_is_runnable_in(entry: &DesktopEntry, path: Option<&OsStr>) -> bool {
    let try_exec_ok = entry
        .string("TryExec")
        .filter(|program| !program.is_empty())
        .is_none_or(|program| find_program_in(&program, path).is_some());
    if !try_exec_ok {
        return false;
    }
    if let Some(commands) = entry.commands(&[]) {
        return commands.iter().all(|command| {
            command
                .first()
                .is_some_and(|program| find_program_in(program, path).is_some())
        });
    }
    entry.dbus_activatable() && entry.exec().is_none()
}

pub(crate) fn resolve_terminal(environment: &[(OsString, OsString)]) -> Option<TerminalLaunch> {
    resolve_terminal_with(|name| env_var(environment, name))
}

fn resolve_terminal_with(variable: impl Fn(&str) -> Option<OsString>) -> Option<TerminalLaunch> {
    if let Some(raw) = variable("TERMINAL") {
        let text = raw.to_string_lossy();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(TerminalLaunch::Env {
                id: State::program_name(trimmed).to_owned(),
            });
        }
    }
    let path = variable("PATH");
    let config_folders = config_folders_in(&variable);
    let data_folders = meridian_dirs::data_folders_in(&variable);
    let desktops = desktops_in(&variable);
    let lists = terminal_lists_in(&config_folders, &data_folders, &desktops);
    let app_folders: Vec<PathBuf> = data_folders
        .iter()
        .map(|folder| folder.join("applications"))
        .collect();
    let installed: Vec<DesktopEntry> = meridian_desktop::apps::all_in(&app_folders)
        .into_iter()
        .filter(|entry| entry_is_runnable_in(entry, path.as_deref()))
        .collect();
    let chosen = terminal::preferred_in(&lists, &installed, &FALLBACK_TERMINAL_ENTRIES);
    if let Some(entry) = chosen {
        if let Some(commands) = entry.commands(&[]) {
            return Some(TerminalLaunch::Commands {
                id: entry.app_id().to_owned(),
                description: Some(entry.name()),
                commands,
            });
        }
        if entry.dbus_activatable() {
            return Some(TerminalLaunch::DbusActivate {
                app_id: entry.app_id().to_owned(),
            });
        }
    }
    FALLBACK_TERMINAL_PROGRAMS.iter().find_map(|program| {
        let found = find_program_in(program, path.as_deref())?;
        Some(TerminalLaunch::Commands {
            id: (*program).to_owned(),
            description: None,
            commands: vec![vec![found.to_string_lossy().into_owned()]],
        })
    })
}

#[cfg(test)]
pub(crate) fn launch_terminal(
    spawner: Option<&spawner::Spawner>,
    environment: &[(OsString, OsString)],
) {
    launch_terminal_tracked(spawner, environment, None);
}

fn launch_terminal_tracked(
    spawner: Option<&spawner::Spawner>,
    environment: &[(OsString, OsString)],
    mut tracker: Option<LaunchTracker>,
) {
    let Some(plan) = resolve_terminal(environment) else {
        tracing::warn!("no terminal emulator found");
        report_launch_started(tracker, None);
        return;
    };
    match plan {
        TerminalLaunch::Env { id } => {
            report_launch_named(tracker.as_ref(), &id);
            dispatch_scoped(
                spawner,
                environment.to_vec(),
                "/bin/sh".into(),
                vec!["-c".into(), "exec $TERMINAL".into()],
                &id,
                None,
                tracker,
            );
        }
        TerminalLaunch::Commands {
            id,
            description,
            commands,
        } => {
            report_launch_named(tracker.as_ref(), &id);
            for command in commands {
                let Some((program, arguments)) = command.split_first() else {
                    continue;
                };
                let args = arguments.iter().map(OsString::from).collect();
                dispatch_scoped(
                    spawner,
                    environment.to_vec(),
                    OsString::from(program),
                    args,
                    &id,
                    description.as_deref(),
                    tracker.take(),
                );
            }
            if tracker.is_some() {
                report_launch_started(tracker, None);
            }
        }
        TerminalLaunch::DbusActivate { app_id } => {
            report_launch_named(tracker.as_ref(), &app_id);
            if !activate_dbus_terminal(environment, &app_id) {
                report_launch_started(tracker, None);
            }
        }
    }
}

fn activate_dbus_terminal(environment: &[(OsString, OsString)], app_id: &str) -> bool {
    let address = session::bus_address(environment, session::BusType::Session);
    let Some(bus) = session::bus(address.as_deref()) else {
        tracing::warn!("no session bus to activate {app_id}");
        return false;
    };
    let path = meridian_desktop::launch::object_path(app_id);
    let data = HashMap::<&str, zbus::Variant<'_>>::new();
    if let Err(error) = zbus::block_on(bus.call_method(
        Some(app_id),
        path.as_str(),
        Some("org.freedesktop.Application"),
        "Activate",
        &(data,),
    )) {
        tracing::warn!("cannot activate {app_id}: {error}");
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
