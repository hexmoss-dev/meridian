//! Asynchronous systemd, display-panel, pairing-process, and paired-machine
//! I/O helpers for Streaming.

use std::{
    collections::HashMap, ffi::OsStr, net::Ipv4Addr, path::PathBuf, pin::pin, time::Duration,
};

use futures_util::{
    AsyncBufReadExt, AsyncWriteExt, StreamExt,
    future::{join3, try_join},
};
use meridian_displays::client::Outputs;
use meridian_locale::tr;
use meridian_paired::{List, Machine};
use meridian_toolkit::Sender;

use super::Message;
use crate::window::Message as Shown;

pub(super) const UNIT: &str = "meridian-stream.service";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SHELL: &str = "org.hexmoss.meridian.Shell";
const SHELL_PATH: &str = "/org/hexmoss/meridian/Shell";
// Caps a pairing handshake so unreachable hosts do not leave pair-enter wedged.
const PAIR_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct Here {
    pub(super) name: String,
    pub(super) local: Vec<Ipv4Addr>,
    pub(super) tailnet: Option<String>,
}

impl Here {
    pub(super) fn now() -> Self {
        let connected = meridian_desktop::system::local_ipv4_addresses()
            .inspect_err(|error| tracing::warn!("this computer's addresses are not known: {error}"))
            .unwrap_or_default();
        let routes = std::fs::read_to_string("/proc/net/route")
            .inspect_err(|error| tracing::warn!("the routes are not known: {error}"))
            .unwrap_or_default();
        Self {
            name: meridian_desktop::system::host_name(),
            local: reachable_at(connected, &routed(&routes)),
            tailnet: None,
        }
    }
}

pub(super) fn routed(routes: &str) -> Vec<String> {
    routes
        .lines()
        .skip(1)
        .filter_map(|route| {
            let mut fields = route.split_whitespace();
            let interface = fields.next()?;
            (fields.next()? == "00000000").then(|| interface.to_owned())
        })
        .collect()
}

pub(super) fn reachable_at(connected: Vec<(String, Ipv4Addr)>, routed: &[String]) -> Vec<Ipv4Addr> {
    let on_route = |(interface, _): &(String, Ipv4Addr)| routed.contains(interface);
    let any_on_route = connected.iter().any(on_route);
    connected
        .into_iter()
        .filter(|found| !any_on_route || on_route(found))
        .map(|(_, address)| address)
        .collect()
}

pub(super) struct Running(
    #[expect(dead_code, reason = "held for its drop")] async_channel::Sender<()>,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panel {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) millihertz: u32,
}

/// Atomic initial Streaming snapshot read off-thread and over the session bus.
#[derive(Clone, Debug)]
pub struct Initial {
    pub allowed: Option<bool>,
    pub panel: Option<Panel>,
    pub devices: Vec<Machine>,
    pub pcs: Vec<Machine>,
}

pub(super) fn read_machines_sync() -> (Vec<Machine>, Vec<Machine>) {
    (
        meridian_paired::machines(List::Devices),
        meridian_paired::machines(List::Pcs),
    )
}

pub(crate) async fn read_initial() -> Initial {
    let (allowed, panel, machines) = join3(
        allowed(),
        meridian_loop::off_thread(panel),
        meridian_loop::off_thread(read_machines_sync),
    )
    .await;
    let (devices, pcs) = machines.unwrap_or_default();
    Initial {
        allowed,
        panel: panel.ok().flatten(),
        devices,
        pcs,
    }
}

pub(super) fn read_machines_async(sender: &Sender<Shown>) {
    let told = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok((devices, pcs)) = meridian_loop::off_thread(read_machines_sync).await {
            told.send(Shown::Streaming(Message::Machines {
                devices: devices.into(),
                pcs: pcs.into(),
            }));
        }
    });
}

pub(super) fn update_machine_async(
    sender: &Sender<Shown>,
    file: PathBuf,
    choose: impl FnOnce(&mut Machine) + Send + 'static,
) {
    let told = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok((failed, devices, pcs)) = meridian_loop::off_thread(move || {
            let mut failed = false;
            if let Some(mut machine) = Machine::read(file) {
                choose(&mut machine);
                if let Err(error) = machine.keep() {
                    tracing::warn!("what was chosen for {} is not kept: {error}", machine.name);
                    failed = true;
                }
            }
            let (devices, pcs) = read_machines_sync();
            (failed, devices, pcs)
        })
        .await
        {
            if failed {
                told.send(Shown::Toast(tr!("could-not-change-streaming")));
            }
            told.send(Shown::Streaming(Message::Machines {
                devices: devices.into(),
                pcs: pcs.into(),
            }));
        }
    });
}

pub(super) fn forget_machine_async(sender: &Sender<Shown>, machine: Machine) {
    let told = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok((failed, devices, pcs)) = meridian_loop::off_thread(move || {
            let mut failed = false;
            if let Err(error) = machine.forget() {
                tracing::warn!("cannot forget {}: {error}", machine.name);
                failed = true;
            }
            let (devices, pcs) = read_machines_sync();
            (failed, devices, pcs)
        })
        .await
        {
            if failed {
                told.send(Shown::Toast(tr!("could-not-change-streaming")));
            }
            told.send(Shown::Streaming(Message::Machines {
                devices: devices.into(),
                pcs: pcs.into(),
            }));
        }
    });
}

pub(super) fn panel() -> Option<Panel> {
    let outputs = Outputs::connect()
        .inspect_err(|error| tracing::warn!("this display's size is not known: {error}"))
        .ok()?;
    let (heads, primary) = (outputs.heads(), outputs.primary());
    let shown = || heads.iter().filter(|head| head.enabled);
    let head = shown()
        .find(|head| primary.as_ref() == Some(&head.name))
        .or_else(|| shown().next())?;
    let mode = head.current?;
    let (width, height) = (
        u32::try_from(mode.width).ok()?,
        u32::try_from(mode.height).ok()?,
    );
    let (width, height) = if head.transform % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    };
    let millihertz = u32::try_from(mode.refresh)
        .ok()
        .filter(|&rate| rate > 0)
        .unwrap_or(60_000);
    Some(Panel {
        width,
        height,
        millihertz,
    })
}

async fn systemd(
    bus: &zbus::Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> zbus::Result<zbus::Message> {
    bus.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        Some(SYSTEMD_MANAGER),
        method,
        body,
    )
    .await
}

pub(super) async fn allowed() -> Option<bool> {
    let read = async {
        let bus = meridian_loop::bus::session().await?;
        let (file_state_reply, load_unit_reply) = try_join(
            systemd(&bus, "GetUnitFileState", &(UNIT,)),
            systemd(&bus, "LoadUnit", &(UNIT,)),
        )
        .await?;
        let (file_state,) = file_state_reply.body().deserialize::<(String,)>()?;
        let (path,) = load_unit_reply
            .body()
            .deserialize::<(zbus::zvariant::OwnedObjectPath,)>()?;
        let active: zbus::zvariant::OwnedValue = bus
            .call_method(
                Some(SYSTEMD),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.systemd1.Unit", "ActiveState"),
            )
            .await?
            .body()
            .deserialize()?;
        let active = active
            .downcast_ref::<zbus::zvariant::Str<'_>>()
            .is_ok_and(|state| state == "active" || state == "activating");
        Ok::<bool, zbus::Error>(file_state == "enabled" && active)
    };
    match read.await {
        Ok(on) => Some(on),
        Err(error) => {
            tracing::warn!("cannot read whether {UNIT} is on: {error}");
            None
        }
    }
}

pub(super) async fn allow(allowed: bool) -> zbus::Result<()> {
    let bus = meridian_loop::bus::session().await?;
    if allowed {
        systemd(&bus, "EnableUnitFiles", &(vec![UNIT], false, false)).await?;
        systemd(&bus, "Reload", &()).await?;
        systemd(&bus, "StartUnit", &(UNIT, "replace")).await?;
    } else {
        systemd(&bus, "StopUnit", &(UNIT, "replace")).await?;
        systemd(&bus, "DisableUnitFiles", &(vec![UNIT], false)).await?;
        systemd(&bus, "Reload", &()).await?;
    }
    Ok(())
}

pub(super) fn start_pairing(sender: &Sender<Shown>) -> std::io::Result<Running> {
    let mut program = async_process::Command::new("meridian-stream")
        .arg("pair-show")
        .stdout(async_process::Stdio::piped())
        .stderr(async_process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let (running, stopped) = async_channel::bounded(1);
    let sender = sender.clone();
    let output = program
        .stdout
        .take()
        .expect("a pipe, as it was started with");
    meridian_loop::spawn(async move {
        let waiting = async {
            let mut lines = futures_util::io::BufReader::new(output).lines();
            if let Some(Ok(code)) = lines.next().await {
                sender.send(Shown::Streaming(Message::Code(code)));
            }
            program.status().await.is_ok_and(|status| status.success())
        };
        let stopped = async {
            let _ = stopped.recv().await;
            false
        };
        if let futures_util::future::Either::Left((paired, _)) =
            futures_util::future::select(pin!(waiting), pin!(stopped)).await
        {
            sender.send(Shown::Streaming(Message::PairingOver(paired)));
        }
    });
    Ok(Running(running))
}

pub(super) fn pair_with_pc(
    sender: &Sender<Shown>,
    address: &str,
    code: &str,
) -> Option<meridian_loop::Task> {
    pair_with_pc_within(
        sender,
        "meridian-stream",
        &[
            OsStr::new("pair-enter"),
            OsStr::new("--"),
            OsStr::new(address),
        ],
        address,
        code,
        PAIR_TIMEOUT,
    )
}

pub(super) fn pair_with_pc_within(
    sender: &Sender<Shown>,
    program: &str,
    args: &[&OsStr],
    address: &str,
    code: &str,
    timeout: Duration,
) -> Option<meridian_loop::Task> {
    let started = async_process::Command::new(program)
        .args(args)
        .stdin(async_process::Stdio::piped())
        .stdout(async_process::Stdio::null())
        .stderr(async_process::Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let sender = sender.clone();
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            tracing::warn!("cannot start pairing with {address}: {error}");
            sender.send(Shown::Streaming(Message::PcPairingOver(false)));
            return None;
        }
    };
    let line = format!("{code}\n");
    Some(meridian_loop::Task::start(async move {
        let mut input = child.stdin.take().expect("a pipe, as it was started with");
        let handshake = async {
            let written = input.write_all(line.as_bytes()).await;
            drop(input);
            let ended = child.status().await;
            written.is_ok() && ended.is_ok_and(|status| status.success())
        };
        let paired = meridian_loop::within(timeout, handshake)
            .await
            .unwrap_or(false);
        sender.send(Shown::Streaming(Message::PcPairingOver(paired)));
    }))
}

pub(super) fn connect(sender: &Sender<Shown>, key: &str) {
    let (sender, key) = (sender.clone(), key.to_owned());
    meridian_loop::spawn(async move {
        let called = async {
            let connection = meridian_loop::bus::session().await?;
            connect_on(&connection, &key).await
        };
        if let Err(error) = called.await {
            tracing::warn!("the shell did not connect to {key}: {error}");
            sender.send(Shown::Toast(tr!("the-stream-could-not-start")));
        }
    });
}

pub(super) async fn connect_on(connection: &zbus::Connection, key: &str) -> zbus::Result<()> {
    let activated = (
        "stream-connect",
        vec![zbus::zvariant::Value::from(key)],
        HashMap::<&str, zbus::zvariant::Value<'_>>::new(),
    );
    connection
        .call_method(
            Some(SHELL),
            SHELL_PATH,
            Some("org.gtk.Actions"),
            "Activate",
            &activated,
        )
        .await?;
    Ok(())
}
