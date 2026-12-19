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
    session,
    spawner::{self, Program, Started},
};

const CONFIG_DIRS_DEFAULT: &str = "/etc/xdg";

const FALLBACK_TERMINAL_ENTRIES: [&str; 8] = [
    "io.github.meridian_de.caret.desktop",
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

    /// Runs a shell command that starts an app in a scope of its own under
    /// `app.slice`, pre-exec via `systemd-run --user --scope` when user
    /// systemd is running and no custom test bus overrides the session bus.
    pub fn spawn_app(&self, command: &str, id: &str) {
        dispatch_scoped(
            self.spawner.as_ref(),
            self.environment.clone(),
            "/bin/sh".into(),
            vec!["-c".into(), command.into()],
            id,
            None,
        );
    }

    /// Resolves and starts the preferred terminal emulator off the compositor
    /// loop without requiring `xdg-terminal-exec`.
    pub fn spawn_terminal(&self) {
        let spawner = self.spawner.clone();
        let environment = self.environment.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("terminal-launch".to_owned())
            .spawn(move || launch_terminal(spawner.as_ref(), &environment))
        {
            tracing::warn!("cannot start terminal launcher thread: {error}");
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
            self.spawner.as_ref(),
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

fn dispatch_scoped(
    spawner: Option<&spawner::Spawner>,
    environment: Vec<(OsString, OsString)>,
    program: OsString,
    args: Vec<OsString>,
    id: &str,
    description: Option<&str>,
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
                |_| {},
            );
            return;
        }
    }
    let scope_id = id.to_owned();
    dispatch_program(spawner, environment, program, args, id, move |started| {
        let Some(started) = started else {
            return;
        };
        let label = scope_id.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("app-scope".to_owned())
            .spawn(move || {
                if let Some(bus) = session::bus(custom_bus.as_deref()) {
                    session::put_in_scope(&bus, &scope_id, started.pid);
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

pub(crate) fn launch_terminal(
    spawner: Option<&spawner::Spawner>,
    environment: &[(OsString, OsString)],
) {
    let Some(plan) = resolve_terminal(environment) else {
        tracing::warn!("no terminal emulator found");
        return;
    };
    match plan {
        TerminalLaunch::Env { id } => {
            dispatch_scoped(
                spawner,
                environment.to_vec(),
                "/bin/sh".into(),
                vec!["-c".into(), "exec $TERMINAL".into()],
                &id,
                None,
            );
        }
        TerminalLaunch::Commands {
            id,
            description,
            commands,
        } => {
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
                );
            }
        }
        TerminalLaunch::DbusActivate { app_id } => activate_dbus_terminal(environment, &app_id),
    }
}

fn activate_dbus_terminal(environment: &[(OsString, OsString)], app_id: &str) {
    let address = session::bus_address(environment, session::BusType::Session);
    let Some(bus) = session::bus(address.as_deref()) else {
        tracing::warn!("no session bus to activate {app_id}");
        return;
    };
    let path = meridian_desktop::launch::object_path(app_id);
    let data = HashMap::<&str, zbus::zvariant::Value<'_>>::new();
    if let Err(error) = bus.call_method(
        Some(app_id),
        path.as_str(),
        Some("org.freedesktop.Application"),
        "Activate",
        &(data,),
    ) {
        tracing::warn!("cannot activate {app_id}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsString,
        fs,
        os::unix::fs::PermissionsExt,
        path::Path,
        time::{Duration, Instant},
    };

    use super::*;

    fn write_executable(path: &Path, body: &str) {
        fs::write(path, body).expect("script written");
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("executable mode");
    }

    fn base_env(root: &Path) -> Vec<(OsString, OsString)> {
        vec![
            ("TERMINAL".into(), "".into()),
            ("HOME".into(), root.as_os_str().to_owned()),
            ("PATH".into(), root.join("bin").into_os_string()),
            (
                "XDG_CONFIG_HOME".into(),
                root.join("config").into_os_string(),
            ),
            (
                "XDG_CONFIG_DIRS".into(),
                root.join("etc-xdg").into_os_string(),
            ),
            ("XDG_DATA_HOME".into(), root.join("data").into_os_string()),
            (
                "XDG_DATA_DIRS".into(),
                root.join("system-data").into_os_string(),
            ),
            ("XDG_CURRENT_DESKTOP".into(), "Meridian".into()),
            (
                "DBUS_SESSION_BUS_ADDRESS".into(),
                "unix:path=/nonexistent".into(),
            ),
        ]
    }

    #[test]
    fn launch_terminal_runs_preferred_entry_without_xdg_terminal_exec() {
        let root = tempfile::tempdir().expect("tempdir");
        let bin = root.path().join("bin");
        let config = root.path().join("config");
        let apps = root.path().join("data/applications");
        let marker = root.path().join("launched.txt");
        fs::create_dir_all(&bin).expect("bin dir");
        fs::create_dir_all(&config).expect("config dir");
        fs::create_dir_all(&apps).expect("apps dir");

        write_executable(
            &bin.join("foot"),
            &format!("#!/bin/sh\nprintf 'foot\\n' > '{}'\n", marker.display()),
        );
        write_executable(
            &bin.join("chosen-term"),
            &format!(
                "#!/bin/sh\nprintf 'chosen:%s\\n' \"$*\" > '{}'\n",
                marker.display()
            ),
        );

        fs::write(
            apps.join("foot.desktop"),
            "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n\
             Categories=System;TerminalEmulator;\n",
        )
        .expect("foot entry");
        fs::write(
            apps.join("org.example.Chosen.desktop"),
            "[Desktop Entry]\nType=Application\nName=Chosen\nExec=chosen-term --ready\n\
             Categories=System;TerminalEmulator;\n",
        )
        .expect("chosen entry");
        fs::write(
            config.join("xdg-terminals.list"),
            "org.example.Chosen.desktop\n",
        )
        .expect("terminals list");

        let env = base_env(root.path());
        launch_terminal(None, &env);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read_to_string(&marker).expect("marker written"),
            "chosen:--ready\n"
        );
    }

    #[test]
    fn resolve_terminal_honors_lists_exclusions_missing_binaries_and_fallbacks() {
        let root = tempfile::tempdir().expect("tempdir");
        let bin = root.path().join("bin");
        let config = root.path().join("config");
        let system_lists = root.path().join("system-data/xdg-terminal-exec");
        let system_apps = root.path().join("system-data/applications");
        fs::create_dir_all(&bin).expect("bin dir");
        fs::create_dir_all(&config).expect("config dir");
        fs::create_dir_all(&system_lists).expect("system lists dir");
        fs::create_dir_all(&system_apps).expect("system apps dir");

        write_executable(&bin.join("caret"), "#!/bin/sh\n");
        write_executable(&bin.join("foot"), "#!/bin/sh\n");

        fs::write(
            system_apps.join("io.github.meridian_de.caret.desktop"),
            "[Desktop Entry]\nType=Application\nName=Caret\nExec=caret\n\
             Categories=System;TerminalEmulator;\n",
        )
        .expect("caret entry");
        fs::write(
            system_apps.join("foot.desktop"),
            "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n\
             Categories=System;TerminalEmulator;\n",
        )
        .expect("foot entry");
        fs::write(
            system_apps.join("missing.desktop"),
            "[Desktop Entry]\nType=Application\nName=Missing\nExec=missing-binary\n\
             Categories=System;TerminalEmulator;\n",
        )
        .expect("missing entry");
        fs::write(
            system_lists.join("meridian-xdg-terminals.list"),
            "io.github.meridian_de.caret.desktop\n",
        )
        .expect("shipped list");

        let env = base_env(root.path());
        assert_eq!(
            resolve_terminal(&env),
            Some(TerminalLaunch::Commands {
                id: "io.github.meridian_de.caret".to_owned(),
                description: Some("Caret".to_owned()),
                commands: vec![vec!["caret".to_owned()]],
            })
        );

        // User list skips broken missing.desktop and excludes Caret, falling back to Foot.
        fs::write(
            config.join("xdg-terminals.list"),
            "missing.desktop\n-io.github.meridian_de.caret.desktop\n",
        )
        .expect("user exclusion list");
        assert_eq!(
            resolve_terminal(&env),
            Some(TerminalLaunch::Commands {
                id: "foot".to_owned(),
                description: Some("Foot".to_owned()),
                commands: vec![vec!["foot".to_owned()]],
            })
        );

        // Excluding every installed desktop entry falls through to PATH program fallback.
        fs::write(
            config.join("xdg-terminals.list"),
            "-io.github.meridian_de.caret.desktop\n-foot.desktop\n",
        )
        .expect("exclude all desktop entries");
        assert_eq!(
            resolve_terminal(&env),
            Some(TerminalLaunch::Commands {
                id: "caret".to_owned(),
                description: None,
                commands: vec![vec![bin.join("caret").display().to_string()]],
            })
        );

        // Without any desktop entries at all, PATH program fallback finds caret then foot.
        fs::remove_dir_all(&system_apps).expect("remove desktop entries");
        fs::remove_file(config.join("xdg-terminals.list")).expect("remove user list");
        assert_eq!(
            resolve_terminal(&env),
            Some(TerminalLaunch::Commands {
                id: "caret".to_owned(),
                description: None,
                commands: vec![vec![bin.join("caret").display().to_string()]],
            })
        );

        fs::remove_file(bin.join("caret")).expect("remove caret");
        fs::remove_file(bin.join("foot")).expect("remove foot");
        assert_eq!(resolve_terminal(&env), None);
    }

    #[test]
    fn launch_terminal_honors_terminal_environment_override() {
        let root = tempfile::tempdir().expect("tempdir");
        let bin = root.path().join("bin");
        let marker = root.path().join("env-launched.txt");
        fs::create_dir_all(&bin).expect("bin dir");
        write_executable(
            &bin.join("env-term"),
            &format!(
                "#!/bin/sh\nprintf 'env:%s\\n' \"$*\" > '{}'\n",
                marker.display()
            ),
        );

        let mut env = base_env(root.path());
        env.push(("TERMINAL".into(), "env-term --override".into()));
        launch_terminal(None, &env);

        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::read_to_string(&marker).expect("marker written"),
            "env:--override\n"
        );
    }
}
