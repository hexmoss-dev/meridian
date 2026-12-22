use std::{rc::Weak, time::Instant};

use futures_util::StreamExt;
use meridian_loop::bus::{self, Properties};
use zbus::Connection;

use super::{DBUS_CALL_TIMEOUT, PATH, PLAYER, PREFIX, Players, identity};

struct InitialState {
    application: Properties,
    player: Properties,
    application_cut: bus::Cut,
    player_cut: bus::Cut,
    jumps: u64,
    seeked: Option<(i64, Instant)>,
}

async fn load_initial_properties(
    bus: &Connection,
    name: &str,
    said: &mut (impl futures_util::Stream<Item = zbus::Message> + Unpin),
) -> InitialState {
    let (application_cut, player_cut) = (bus::Cut::default(), bus::Cut::default());
    let mut jumps = 0;
    let mut seeked = None;
    let mut application = Properties::new();
    if let Some(answer) = bus::draining(
        meridian_loop::within(DBUS_CALL_TIMEOUT, bus::get_all(bus, name, PATH, PREFIX)),
        said,
        |signal| {
            if let Some(Event::Seeked(pos)) = heard(&signal) {
                jumps += 1;
                if let Some(pos) = pos {
                    seeked = Some((pos, Instant::now()));
                }
            }
        },
    )
    .await
    {
        application_cut.answered(&answer);
        application = bus::properties_in(answer, name, PATH, PREFIX);
    } else {
        tracing::debug!("{name} {PREFIX} GetAll timed out");
    }
    let player = if let Some(answer) = bus::draining(
        meridian_loop::within(DBUS_CALL_TIMEOUT, bus::get_all(bus, name, PATH, PLAYER)),
        said,
        |signal| match heard(&signal) {
            Some(Event::Changed(of, changed, invalidated))
                if of == PREFIX && application_cut.passes(&signal) =>
            {
                take_in(&mut application, changed, &invalidated);
            }
            Some(Event::Seeked(pos)) => {
                jumps += 1;
                if let Some(pos) = pos {
                    seeked = Some((pos, Instant::now()));
                }
            }
            _ => {}
        },
    )
    .await
    {
        player_cut.answered(&answer);
        bus::properties_in(answer, name, PATH, PLAYER)
    } else {
        tracing::debug!("{name} {PLAYER} GetAll timed out");
        Properties::new()
    };
    InitialState {
        application,
        player,
        application_cut,
        player_cut,
        jumps,
        seeked,
    }
}

pub(super) async fn follow(players: Weak<Players>, bus: Connection, name: String) {
    let mut said = match bus::signals_of(&bus, &name).await {
        Ok(said) => Box::pin(said),
        Err(error) => {
            tracing::debug!("{name} is not followed: {error}");
            return;
        }
    };
    let initial = load_initial_properties(&bus, &name, &mut said).await;
    let peer = lookup_peer(&bus, &name).await;
    let Some(followed) = players.upgrade() else {
        return;
    };
    followed.jumps.set(followed.jumps.get() + initial.jumps);
    followed.update(&name, |followed| {
        followed.application = initial.application;
        followed.peer = peer;
        followed.told(initial.player);
        if initial.seeked.is_some() {
            followed.seeked_position = initial.seeked;
        }
        if followed.playing() {
            followed.last_played = Some(Instant::now());
        }
    });
    followed.maybe_refresh_apps(&name);
    drop(followed);
    while let Some(signal) = said.next().await {
        let Some(told) = heard(&signal) else {
            continue;
        };
        let Some(players) = players.upgrade() else {
            return;
        };
        match told {
            Event::Changed(of, changed, invalidated) => {
                let cut = match of.as_str() {
                    PLAYER => &initial.player_cut,
                    PREFIX => &initial.application_cut,
                    _ => continue,
                };
                if !cut.passes(&signal) {
                    continue;
                }
                players.update(&name, |player| {
                    if of == PLAYER {
                        let mut now = std::mem::take(&mut player.player);
                        take_in(&mut now, changed, &invalidated);
                        player.told(now);
                    } else {
                        take_in(&mut player.application, changed, &invalidated);
                    }
                });
            }
            Event::Seeked(position) => {
                players.jumps.set(players.jumps.get() + 1);
                players.update(&name, |player| {
                    if let Some(pos) = position {
                        player.seeked_position = Some((pos, Instant::now()));
                    }
                });
            }
        }
    }
}

async fn lookup_peer(bus: &Connection, name: &str) -> identity::PeerInfo {
    let pid_lookup = async {
        let bus_name = zbus::names::BusName::try_from(name).ok()?;
        let proxy = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        proxy.get_connection_unix_process_id(bus_name).await.ok()
    };
    let Some(Some(pid)) = meridian_loop::within(DBUS_CALL_TIMEOUT, pid_lookup).await else {
        return identity::PeerInfo::default();
    };
    meridian_loop::off_thread(move || identity::inspect_pid(pid))
        .await
        .unwrap_or_else(|_| identity::PeerInfo {
            pid: Some(pid),
            ..identity::PeerInfo::default()
        })
}

enum Event {
    Changed(String, Properties, Vec<String>),
    Seeked(Option<i64>),
}

fn heard(signal: &zbus::Message) -> Option<Event> {
    let header = signal.header();
    if header.path()?.as_str() != PATH {
        return None;
    }
    match (header.interface()?.as_str(), header.member()?.as_str()) {
        (bus::PROPERTIES, "PropertiesChanged") => {
            let (of, changed, invalidated) = bus::body(signal)?;
            Some(Event::Changed(of, changed, invalidated))
        }
        (PLAYER, "Seeked") => {
            let position = bus::body::<(i64,)>(signal).map(|(pos,)| pos.max(0));
            Some(Event::Seeked(position))
        }
        _ => None,
    }
}

fn take_in(now: &mut Properties, changed: Properties, invalidated: &[String]) {
    for gone in invalidated {
        now.remove(gone);
    }
    now.extend(changed);
}
