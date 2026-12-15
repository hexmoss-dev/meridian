//! Shell commands run in the session.

use std::{os::unix::process::ExitStatusExt, process::ExitStatus};

use super::State;
use crate::{
    session,
    spawner::{self, Program, Started},
};

impl State {
    /// Runs a shell command in the session, reaped once it ends.
    pub fn spawn(&self, command: &str) {
        self.dispatch_command(command, |_| {});
    }

    /// Runs a shell command that starts an app in a scope of its own under
    /// `app.slice`, pre-exec via `systemd-run --user --scope` when user
    /// systemd is running and no custom test bus overrides the session bus.
    pub fn spawn_app(&self, command: &str, id: &str) {
        let custom_bus = session::bus_address(&self.environment, session::BusType::Session);
        if custom_bus.is_none() {
            let prefix = format!("app-meridian-{}", meridian_desktop::system::unit_escape(id));
            if let Some((systemd_run, mut args)) =
                meridian_desktop::system::scope_prefix(&prefix, "app.slice", None)
            {
                args.extend(["/bin/sh".into(), "-c".into(), command.into()]);
                let program = Program {
                    program: systemd_run.into_os_string(),
                    args,
                    environment: self.environment.clone(),
                    ..Program::default()
                };
                let label = command.to_owned();
                spawner::dispatch(self.spawner.as_ref(), program, move |result| {
                    if let Err(error) = result {
                        tracing::warn!("could not run {label}: {error}");
                    }
                });
                return;
            }
        }
        let id = id.to_owned();
        self.dispatch_command(command, move |started| {
            let Some(started) = started else {
                return;
            };
            let scope_id = id.clone();
            if let Err(error) = std::thread::Builder::new()
                .name("app-scope".to_owned())
                .spawn(move || {
                    if let Some(bus) = session::bus(custom_bus.as_deref()) {
                        session::put_in_scope(&bus, &scope_id, started.pid);
                    }
                })
            {
                tracing::warn!("cannot place {id} in scope: {error}");
            }
        });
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
        let program = Program {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), command.into()],
            environment: self.environment.clone(),
            ..Program::default()
        };
        let label = command.to_owned();
        spawner::dispatch(self.spawner.as_ref(), program, move |result| {
            let started = result
                .inspect_err(|error| tracing::warn!("could not run {label}: {error}"))
                .ok();
            on_done(started);
        });
    }
}

fn status_byte(status: ExitStatus) -> u8 {
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal));
    code.map_or(1, |code| u8::try_from(code & 0xff).unwrap_or(1))
}
