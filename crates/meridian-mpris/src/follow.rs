use std::{collections::HashMap, rc::Weak, time::Instant};

use futures_util::StreamExt;
use meridian_loop::bus::{self, Properties};
use zbus::{Connection, ObjectPath, OwnedVariant, Variant};

use super::{
    DBUS_CALL_TIMEOUT, MAX_TEXT_BYTES, PATH, PLAYER, PREFIX, Players, art_url_allowed, cut,
    identity,
};

// Tracks credit at most a handful of artists; cap array length before copying.
const MAX_ARTISTS: usize = 32;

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
        let raw = bus::properties_in(answer, name, PATH, PREFIX);
        take_in_application(&mut application, raw, &[]);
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
                take_in_application(&mut application, changed, &invalidated);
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
        let mut sanitized = Properties::new();
        let raw = bus::properties_in(answer, name, PATH, PLAYER);
        take_in(&mut sanitized, raw, &[]);
        sanitized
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

pub(super) async fn follow(
    players: Weak<Players>,
    bus: Connection,
    name: String,
    known_owner: Option<String>,
) {
    let Some(owner) = resolve_owner(&bus, &name, known_owner).await else {
        tracing::debug!("{name} has no bus owner");
        return;
    };
    let mut said = match bus::signals_of(&bus, &owner).await {
        Ok(said) => Box::pin(said),
        Err(error) => {
            tracing::debug!("{name} ({owner}) is not followed: {error}");
            return;
        }
    };
    let initial = load_initial_properties(&bus, &owner, &mut said).await;
    let peer = lookup_peer(&bus, &owner).await;
    let Some(followed) = players.upgrade() else {
        return;
    };
    if !followed.enforce_pid_limit(&name, peer.pid) {
        return;
    }
    followed.jumps.set(followed.jumps.get() + initial.jumps);
    followed.update(&name, |followed| {
        followed.owner = Some(owner);
        followed.application = initial.application;
        followed.peer = peer;
        followed.told(initial.player);
        if initial.seeked.is_some() {
            followed.seeked_position = initial.seeked;
        }
        if followed.playing() {
            followed.last_played = Some(Instant::now());
        }
        true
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
                        let mutated = take_in(&mut now, changed, &invalidated);
                        player.told(now);
                        mutated
                    } else {
                        take_in_application(&mut player.application, changed, &invalidated)
                    }
                });
            }
            Event::Seeked(position) => {
                players.jumps.set(players.jumps.get() + 1);
                players.update(&name, |player| {
                    if let Some(pos) = position {
                        player.seeked_position = Some((pos, Instant::now()));
                    }
                    true
                });
            }
        }
    }
}

async fn resolve_owner(
    bus: &Connection,
    name: &str,
    known_owner: Option<String>,
) -> Option<String> {
    if let Some(owner) = known_owner.filter(|owner| !owner.is_empty()) {
        return Some(owner);
    }
    let lookup = async {
        let bus_name = zbus::names::BusName::try_from(name).ok()?;
        let proxy = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        proxy
            .get_name_owner(bus_name)
            .await
            .ok()
            .map(|unique| unique.to_string())
    };
    meridian_loop::within(DBUS_CALL_TIMEOUT, lookup)
        .await
        .flatten()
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

fn is_application_key(key: &str) -> bool {
    matches!(key, "Identity" | "DesktopEntry" | "CanRaise")
}

fn is_player_key(key: &str) -> bool {
    matches!(
        key,
        "PlaybackStatus"
            | "Metadata"
            | "CanControl"
            | "CanPlay"
            | "CanPause"
            | "CanGoNext"
            | "CanGoPrevious"
            | "CanSeek"
            | "Rate"
            | "Shuffle"
            | "LoopStatus"
    )
}

fn sanitize_string(value: OwnedVariant) -> Option<OwnedVariant> {
    let text = String::try_from(value).ok()?;
    Variant::from(cut(text)).try_into().ok()
}

fn sanitize_bool(value: OwnedVariant) -> Option<OwnedVariant> {
    let flag = bool::try_from(value).ok()?;
    Variant::from(flag).try_into().ok()
}

fn sanitize_artists(value: OwnedVariant) -> Option<OwnedVariant> {
    let raw = Vec::<String>::try_from(value).ok()?;
    let mut kept = Vec::new();
    let mut remaining = MAX_TEXT_BYTES;
    for entry in raw.into_iter().take(MAX_ARTISTS) {
        let trimmed = entry.trim();
        if trimmed.is_empty() || remaining == 0 {
            continue;
        }
        let end = trimmed.floor_char_boundary(remaining);
        if end == 0 {
            break;
        }
        kept.push(trimmed[..end].to_owned());
        remaining = remaining.saturating_sub(end);
    }
    Variant::from(kept).try_into().ok()
}

fn sanitize_metadata(raw: Properties) -> Properties {
    let mut clean = HashMap::new();
    for (key, value) in raw {
        let accepted = match key.as_str() {
            "xesam:title" => sanitize_string(value),
            "xesam:artist" => sanitize_artists(value),
            "mpris:artUrl" => String::try_from(value)
                .ok()
                .filter(|url| art_url_allowed(url))
                .and_then(|url| Variant::from(url).try_into().ok()),
            "mpris:length" => {
                let len = i64::try_from(&value)
                    .ok()
                    .or_else(|| {
                        u64::try_from(&value)
                            .ok()
                            .and_then(|v| i64::try_from(v).ok())
                    })
                    .or_else(|| u32::try_from(&value).ok().map(i64::from))
                    .or_else(|| i32::try_from(&value).ok().map(i64::from));
                len.and_then(|v| Variant::from(v).try_into().ok())
            }
            "mpris:trackid" => sanitize_track_id(value),
            _ => None,
        };
        if let Some(val) = accepted {
            clean.insert(key, val);
        }
    }
    clean
}

fn sanitize_track_id(value: OwnedVariant) -> Option<OwnedVariant> {
    match &*value {
        Variant::ObjectPath(path) if path.len() <= MAX_TEXT_BYTES => Some(value),
        Variant::Str(text) if text.len() <= MAX_TEXT_BYTES => {
            let path = ObjectPath::try_from(text.as_str()).ok()?;
            Variant::from(path.to_owned()).try_into().ok()
        }
        _ => None,
    }
}

fn sanitize_application_entry(key: &str, value: OwnedVariant) -> Option<OwnedVariant> {
    match key {
        "Identity" | "DesktopEntry" => sanitize_string(value),
        "CanRaise" => sanitize_bool(value),
        _ => None,
    }
}

fn sanitize_player_entry(key: &str, value: OwnedVariant) -> Option<OwnedVariant> {
    match key {
        "PlaybackStatus" | "LoopStatus" => sanitize_string(value),
        "CanControl" | "CanPlay" | "CanPause" | "CanGoNext" | "CanGoPrevious" | "CanSeek"
        | "Shuffle" => sanitize_bool(value),
        "Rate" => f64::try_from(value)
            .ok()
            .filter(|rate| rate.is_finite())
            .and_then(|rate| Variant::from(rate).try_into().ok()),
        "Metadata" => Properties::try_from(value)
            .ok()
            .and_then(|raw| Variant::from(sanitize_metadata(raw)).try_into().ok()),
        _ => None,
    }
}

fn take_in_with(
    now: &mut Properties,
    changed: Properties,
    invalidated: &[String],
    is_known: impl Fn(&str) -> bool,
    sanitize: impl Fn(&str, OwnedVariant) -> Option<OwnedVariant>,
) -> bool {
    let mut mutated = false;
    for gone in invalidated {
        if is_known(gone) && now.remove(gone).is_some() {
            mutated = true;
        }
    }
    for (key, value) in changed {
        if !is_known(&key) {
            continue;
        }
        match sanitize(&key, value) {
            Some(clean) => {
                if now.get(&key) != Some(&clean) {
                    now.insert(key, clean);
                    mutated = true;
                }
            }
            None => {
                if now.remove(&key).is_some() {
                    mutated = true;
                }
            }
        }
    }
    mutated
}

fn take_in(now: &mut Properties, changed: Properties, invalidated: &[String]) -> bool {
    take_in_with(
        now,
        changed,
        invalidated,
        is_player_key,
        sanitize_player_entry,
    )
}

fn take_in_application(now: &mut Properties, changed: Properties, invalidated: &[String]) -> bool {
    take_in_with(
        now,
        changed,
        invalidated,
        is_application_key,
        sanitize_application_entry,
    )
}

#[cfg(test)]
mod tests;
