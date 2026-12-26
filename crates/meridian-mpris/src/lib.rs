//! What MPRIS players on the session bus play, for whatever shows it: the
//! player chosen, else the one playing, else the one that played last, and
//! what it is asked.

pub mod cover;
mod follow;
pub mod identity;

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    pin::pin,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use meridian_desktop::DesktopEntry;
use meridian_loop::bus::{self, Properties};
use zbus::{
    Connection, MatchRule, MessageStream,
    zvariant::{ObjectPath, OwnedValue, Value},
};

const PREFIX: &str = "org.mpris.MediaPlayer2";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const DBUS: &str = "org.freedesktop.DBus";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
const MAX_TEXT_BYTES: usize = 1024;
const MAX_ART_URL_BYTES: usize = 4096;
const MAX_PLAYERS: usize = 64;
// Bound tracked players per unique D-Bus connection and per PID so one peer
// cannot exhaust the global MAX_PLAYERS table.
const MAX_PLAYERS_PER_OWNER: usize = 4;
const MAX_PLAYERS_PER_PID: usize = 8;
/// Bounds every D-Bus call to a media player so a frozen or unresponsive
/// service never stalls discovery, polling, or controls.
const DBUS_CALL_TIMEOUT: Duration = Duration::from_secs(2);
const APPS_REFRESH_COOLDOWN: Duration = Duration::from_secs(2);
const MAX_APPS_REFRESH_COOLDOWN: Duration = Duration::from_secs(60);
// Avoid rescanning $XDG_DATA_DIRS repeatedly when an unknown player flaps.
const UNKNOWN_APP_RETRY: Duration = Duration::from_secs(300);
const MAX_UNMATCHED_APPS: usize = 128;

/// What the player shown plays, and what it can be asked to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playing {
    /// The player's name on the bus.
    pub player: String,
    /// The player's unique D-Bus connection name, pinned when discovered.
    pub owner: String,
    /// The player's resolved display name.
    pub identity: String,
    /// The player's desktop entry without ".desktop", if it says or resolves to one.
    pub desktop_entry: String,
    /// The current track's MPRIS object path when present.
    pub track_id: String,
    /// The track's, else the player's own name.
    pub title: String,
    pub artist: String,
    /// Empty without a cover.
    pub art_url: String,
    pub playing: bool,
    pub can_go_previous: bool,
    /// Pausing while it plays, playing while it does not.
    pub can_play_pause: bool,
    pub can_go_next: bool,
    pub can_raise: bool,
    /// In microseconds; 0 when the player does not tell.
    pub length: i64,
    pub can_seek: bool,
    /// Playback rate in thousandths (1000 = 1.0x; 0 treated as 1.0x).
    pub rate_millis: u32,
    /// Whether it plays in a random order, when it tells.
    pub shuffle: Option<bool>,
    /// "None", "Track" or "Playlist", when it tells.
    pub repeat: Option<String>,
}

impl Playing {
    pub fn rate(&self) -> f64 {
        if self.rate_millis == 0 {
            1.0
        } else {
            f64::from(self.rate_millis) / 1000.0
        }
    }

    /// Bus peer name to pass to [`cover::file`], preferring the immutable
    /// unique connection name when known.
    #[must_use]
    pub fn cover_peer(&self) -> &str {
        if self.owner.is_empty() {
            &self.player
        } else {
            &self.owner
        }
    }
}

/// A player's reported MPRIS playback state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

/// Snapshot of a tracked MPRIS player for policy controllers such as call audio focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSnapshot {
    pub player: String,
    pub status: PlaybackStatus,
    pub can_pause: bool,
    pub can_play: bool,
    pub pid: Option<u32>,
    pub flatpak_id: Option<String>,
    pub desktop_entry: String,
}

/// A player on the bus, to choose among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub player: String,
    pub identity: String,
    pub desktop_entry: String,
    pub playing: bool,
}

struct Player {
    name: String,
    owner: Option<String>,
    player: Properties,
    application: Properties,
    peer: identity::PeerInfo,
    named: Option<Rc<Properties>>,
    last_played: Option<Instant>,
    seeked_position: Option<(i64, Instant)>,
    kept: Option<Rc<Properties>>,
    _following: meridian_loop::Task,
}

impl Player {
    fn playback_status(&self) -> PlaybackStatus {
        match bus::get::<String>(&self.player, "PlaybackStatus").as_deref() {
            Some("Playing") => PlaybackStatus::Playing,
            Some("Paused") => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        }
    }

    fn playing(&self) -> bool {
        self.playback_status() == PlaybackStatus::Playing
    }

    fn told(&mut self, player: Properties) {
        let status = bus::get::<String>(&player, "PlaybackStatus");
        let active = matches!(status.as_deref(), Some("Playing" | "Paused"));
        let prev_key = self.named.as_deref().map(track_fingerprint);
        self.named = bus::get::<Properties>(&player, "Metadata")
            .filter(|metadata| {
                bus::get::<String>(metadata, "xesam:title").is_some_and(|title| !title.is_empty())
                    || (active && !metadata.is_empty())
            })
            .map(Rc::new);
        if self.named.as_deref().map(track_fingerprint) != prev_key {
            self.seeked_position = None;
        }
        self.player = player;
    }

    fn has_track(&self) -> bool {
        let status = bus::get::<String>(&self.player, "PlaybackStatus");
        matches!(status.as_deref(), Some("Playing" | "Paused"))
            || self.named.is_some()
            || self.kept.is_some()
    }

    fn metadata(&self) -> Option<&Properties> {
        self.named.as_deref().or(self.kept.as_deref())
    }

    fn can_control(&self) -> bool {
        bus::get::<bool>(&self.player, "CanControl").unwrap_or(true)
    }

    fn flag(&self, name: &str) -> bool {
        self.flag_or(name, false)
    }

    fn flag_or(&self, name: &str, default: bool) -> bool {
        self.can_control() && bus::get(&self.player, name).unwrap_or(default)
    }

    fn can_pause(&self) -> bool {
        self.flag_or("CanPause", true)
    }

    fn length(&self) -> i64 {
        self.metadata()
            .and_then(metadata_length)
            .unwrap_or(0)
            .max(0)
    }

    fn rate_millis(&self) -> u32 {
        bus::get::<f64>(&self.player, "Rate")
            .filter(|rate| rate.is_finite() && *rate > 0.0)
            .map_or(1000, |rate| {
                (rate.clamp(0.05, 16.0) * 1000.0).round() as u32
            })
    }

    fn can_call(&self, method: &str) -> bool {
        match method {
            "PlayPause" => {
                if self.playing() {
                    self.can_pause()
                } else {
                    self.flag("CanPlay")
                }
            }
            "Play" => self.flag("CanPlay"),
            "Pause" => self.can_pause(),
            "Stop" => self.can_control(),
            "Next" => self.flag("CanGoNext"),
            "Previous" => self.flag("CanGoPrevious"),
            _ => false,
        }
    }
}

fn track_fingerprint(metadata: &Properties) -> (Option<String>, Option<String>) {
    let id = track_id(metadata).map(|path| path.to_string());
    let title = bus::get::<String>(metadata, "xesam:title");
    (id, title)
}

fn metadata_length(metadata: &Properties) -> Option<i64> {
    bus::get::<i64>(metadata, "mpris:length")
        .or_else(|| {
            bus::get::<u64>(metadata, "mpris:length").and_then(|length| i64::try_from(length).ok())
        })
        .or_else(|| bus::get::<u32>(metadata, "mpris:length").map(i64::from))
        .or_else(|| bus::get::<i32>(metadata, "mpris:length").map(i64::from))
}

fn track_id(metadata: &Properties) -> Option<ObjectPath<'static>> {
    bus::get::<ObjectPath<'static>>(metadata, "mpris:trackid")
        .or_else(|| {
            bus::get::<String>(metadata, "mpris:trackid")
                .and_then(|id| ObjectPath::try_from(id).ok())
        })
        .filter(|path| path.as_str() != NO_TRACK)
}

type Changed = Rc<dyn Fn()>;

/// The players on the session bus, as they come, go and change.
pub struct Players {
    players: RefCell<Vec<Player>>,
    followers: RefCell<Vec<(u64, Changed)>>,
    next_follower: Cell<u64>,
    chosen: RefCell<Option<String>>,
    jumps: Cell<u64>,
    apps: RefCell<Rc<[DesktopEntry]>>,
    load_apps: bool,
    apps_loading: Cell<bool>,
    apps_loaded_at: Cell<Option<Instant>>,
    apps_cooldown: Cell<Duration>,
    unmatched_apps: RefCell<HashMap<String, Instant>>,
    bus: OnceCell<Connection>,
    watching: RefCell<Option<meridian_loop::Task>>,
}

impl Players {
    /// Follows the players; `changed` runs whenever what is shown may have.
    pub fn watch(changed: impl Fn() + 'static) -> Rc<Self> {
        Self::watch_with_apps(changed, true)
    }

    /// Follows the players without scanning desktop entries from disk.
    pub fn watch_without_apps(changed: impl Fn() + 'static) -> Rc<Self> {
        Self::watch_with_apps(changed, false)
    }

    fn watch_with_apps(changed: impl Fn() + 'static, load_apps: bool) -> Rc<Self> {
        let players = Rc::new(Self {
            players: RefCell::default(),
            followers: RefCell::new(vec![(0, Rc::new(changed))]),
            next_follower: Cell::new(1),
            chosen: RefCell::default(),
            jumps: Cell::new(0),
            apps: RefCell::new(Rc::from([])),
            load_apps,
            apps_loading: Cell::new(false),
            apps_loaded_at: Cell::new(None),
            apps_cooldown: Cell::new(APPS_REFRESH_COOLDOWN),
            unmatched_apps: RefCell::default(),
            bus: OnceCell::new(),
            watching: RefCell::default(),
        });
        let watching = meridian_loop::Task::start(Self::find(Rc::downgrade(&players), load_apps));
        players.watching.replace(Some(watching));
        players
    }

    /// Updates the desktop entry catalog used to resolve player display names
    /// and desktop entry IDs.
    pub fn set_apps(&self, entries: impl Into<Rc<[DesktopEntry]>>) {
        let next: Rc<[DesktopEntry]> = entries.into();
        let unchanged = *self.apps.borrow() == next;
        self.apps_loaded_at.set(Some(Instant::now()));
        if unchanged {
            let next_cooldown = self
                .apps_cooldown
                .get()
                .saturating_mul(2)
                .min(MAX_APPS_REFRESH_COOLDOWN);
            self.apps_cooldown.set(next_cooldown);
            return;
        }
        self.apps_cooldown.set(APPS_REFRESH_COOLDOWN);
        self.unmatched_apps.borrow_mut().clear();
        self.apps.replace(next);
        if !self.players.borrow().is_empty() {
            self.changed();
        }
    }

    /// Scans installed desktop entries off-thread and refreshes player names.
    pub fn reload_apps(self: &Rc<Self>) {
        if self.apps_loading.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let loaded = meridian_loop::off_thread(meridian_desktop::apps::all).await;
            let Some(players) = weak.upgrade() else {
                return;
            };
            players.apps_loading.set(false);
            if let Ok(entries) = loaded {
                players.set_apps(entries);
            }
        });
    }

    fn resolve_player(&self, player: &Player) -> identity::ResolvedPlayer {
        let raw_entry = bus::get::<String>(&player.application, "DesktopEntry").unwrap_or_default();
        let raw_identity = bus::get::<String>(&player.application, "Identity").unwrap_or_default();
        let apps = self.apps.borrow();
        let mut resolved = identity::resolve(
            &apps,
            &identity::PlayerHints {
                bus_name: &player.name,
                desktop_entry: &raw_entry,
                identity: &raw_identity,
                peer: &player.peer,
            },
        );
        resolved.identity = cut(resolved.identity);
        resolved.desktop_entry = cut(resolved.desktop_entry);
        resolved
    }

    /// Has `changed` run too whenever what is shown may have changed, until
    /// [`Players::unfollow`] with what this returns.
    pub fn follow(&self, changed: impl Fn() + 'static) -> u64 {
        let id = self.next_follower.get();
        self.next_follower.set(id + 1);
        self.followers.borrow_mut().push((id, Rc::new(changed)));
        id
    }

    pub fn unfollow(&self, id: u64) {
        self.followers.borrow_mut().retain(|(kept, _)| *kept != id);
    }

    fn changed(&self) {
        let followers: Vec<Changed> = self
            .followers
            .borrow()
            .iter()
            .map(|(_, changed)| Rc::clone(changed))
            .collect();
        for changed in followers {
            changed();
        }
    }

    /// Every tracked player on the bus, including stopped players without metadata.
    pub fn snapshots(&self) -> Vec<PlayerSnapshot> {
        let players = self.players.borrow();
        players
            .iter()
            .map(|player| {
                let resolved = self.resolve_player(player);
                PlayerSnapshot {
                    player: player.name.clone(),
                    status: player.playback_status(),
                    can_pause: player.can_call("Pause"),
                    can_play: player.can_call("Play"),
                    pid: player.peer.pid,
                    flatpak_id: player.peer.flatpak_id.clone(),
                    desktop_entry: resolved.desktop_entry,
                }
            })
            .collect()
    }

    /// Every player there is, the one shown first.
    pub fn list(&self) -> Vec<Listed> {
        let players = self.players.borrow();
        let shown = self.front(&players).map(|player| player.name.clone());
        let mut listed: Vec<Listed> = players
            .iter()
            .filter(|player| player.has_track())
            .map(|player| {
                let resolved = self.resolve_player(player);
                Listed {
                    player: player.name.clone(),
                    identity: resolved.identity,
                    desktop_entry: resolved.desktop_entry,
                    playing: player.playing(),
                }
            })
            .collect();
        listed.sort_by_key(|listed| Some(&listed.player) != shown.as_ref());
        listed
    }

    /// Shows the player `name` from now on, while it is there.
    pub fn choose(&self, name: &str) {
        let exists = self
            .players
            .borrow()
            .iter()
            .any(|player| player.name == name && player.has_track());
        if !exists {
            return;
        }
        self.chosen.replace(Some(name.to_owned()));
        self.changed();
    }

    /// The player chosen, else the one playing, else the one that played
    /// last.
    pub fn shown(&self) -> Option<Playing> {
        let players = self.players.borrow();
        let player = self.front(&players)?;
        let metadata = player.metadata();
        let resolved = self.resolve_player(player);
        let text = |key: &str| {
            metadata
                .and_then(|metadata| bus::get::<String>(metadata, key))
                .filter(|text| !text.is_empty())
        };
        let is_playing = player.playing();
        Some(Playing {
            player: player.name.clone(),
            owner: player.owner.clone().unwrap_or_default(),
            identity: resolved.identity.clone(),
            desktop_entry: resolved.desktop_entry,
            track_id: metadata
                .and_then(track_id)
                .map(|path| cut(path.to_string()))
                .unwrap_or_default(),
            title: cut(text("xesam:title").unwrap_or(resolved.identity)),
            artist: cut(metadata
                .and_then(|metadata| bus::get::<Vec<String>>(metadata, "xesam:artist"))
                .map(|artists| {
                    artists
                        .iter()
                        .map(|artist| artist.trim())
                        .filter(|artist| !artist.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()),
            art_url: text("mpris:artUrl")
                .filter(|url| art_url_allowed(url))
                .unwrap_or_default(),
            playing: is_playing,
            can_go_previous: player.flag("CanGoPrevious"),
            can_play_pause: if is_playing {
                player.can_pause()
            } else {
                player.flag("CanPlay")
            },
            can_go_next: player.flag("CanGoNext"),
            can_raise: bus::get(&player.application, "CanRaise").unwrap_or(false),
            length: player.length(),
            can_seek: player.flag("CanSeek"),
            rate_millis: player.rate_millis(),
            shuffle: bus::get(&player.player, "Shuffle"),
            repeat: bus::get(&player.player, "LoopStatus"),
        })
    }

    /// Where the player shown is in its track, in microseconds, as it says
    /// when asked: players do not tell as it goes.
    pub async fn position(&self) -> Option<i64> {
        let (bus, name) = {
            let players = self.players.borrow();
            (self.bus.get()?.clone(), self.front(&players)?.name.clone())
        };
        let call = bus.call_method(
            Some(name.as_str()),
            PATH,
            Some(bus::PROPERTIES),
            "Get",
            &(PLAYER, "Position"),
        );
        let reply = meridian_loop::within(DBUS_CALL_TIMEOUT, call).await?.ok()?;
        let (position,): (OwnedValue,) = reply.body().deserialize().ok()?;
        i64::try_from(position).ok().map(|pos| pos.max(0))
    }

    /// How many times a player has jumped in its track, which a position
    /// asked for before does not tell.
    pub fn jumps(&self) -> u64 {
        self.jumps.get()
    }

    /// The most recent position reported by a `Seeked` signal for the shown
    /// player, together with when it arrived.
    pub fn seeked_position(&self) -> Option<(i64, Instant)> {
        let players = self.players.borrow();
        self.front(&players)?.seeked_position
    }

    /// Takes the track of the player shown to `microseconds` into it.
    pub fn seek_to(&self, microseconds: i64) {
        let target = {
            let players = self.players.borrow();
            self.front(&players).and_then(|player| {
                if !player.flag("CanSeek") {
                    return None;
                }
                let track = player.metadata().and_then(track_id)?;
                let length = player.length();
                let pos = if length > 0 {
                    microseconds.clamp(0, length)
                } else {
                    microseconds.max(0)
                };
                Some((track, pos))
            })
        };
        if let Some((track, pos)) = target {
            self.ask(PLAYER, "SetPosition", (track, pos));
        }
    }

    /// Plays in a random order, or in order.
    pub fn set_shuffle(&self, shuffle: bool) {
        let allowed = {
            let players = self.players.borrow();
            self.front(&players).is_some_and(Player::can_control)
        };
        if !allowed {
            return;
        }
        self.ask(
            bus::PROPERTIES,
            "Set",
            (PLAYER, "Shuffle", Value::from(shuffle)),
        );
    }

    /// Repeats as `repeat` says: "None", "Track" or "Playlist".
    pub fn set_repeat(&self, repeat: &str) {
        let allowed = {
            let players = self.players.borrow();
            self.front(&players).is_some_and(Player::can_control)
        };
        if !allowed {
            return;
        }
        self.ask(
            bus::PROPERTIES,
            "Set",
            (PLAYER, "LoopStatus", Value::from(repeat.to_owned())),
        );
    }

    /// Brings the player's window up.
    pub fn raise(&self) {
        let allowed = {
            let players = self.players.borrow();
            self.front(&players)
                .is_some_and(|player| bus::get(&player.application, "CanRaise").unwrap_or(false))
        };
        if !allowed {
            return;
        }
        self.ask(PREFIX, "Raise", ());
    }

    /// Whether any tracked player currently reports `PlaybackStatus::Playing`.
    pub fn has_playing(&self) -> bool {
        self.players.borrow().iter().any(Player::playing)
    }

    /// Asks the player shown to do what `method` of its player interface
    /// does: `Play`, `Pause`, `PlayPause`, `Stop`, `Next`, `Previous`.
    /// When `method` is `Pause`, a currently playing player is preferred over
    /// a paused chosen player.
    pub fn call(&self, method: &str) {
        let target = {
            let players = self.players.borrow();
            let player = if method == "Pause" {
                self.pause_target(&players)
            } else {
                self.front(&players)
            };
            player
                .filter(|player| player.can_call(method))
                .map(|player| player.name.clone())
        };
        if let Some(name) = target {
            self.ask_on(&name, PLAYER, method, ());
        }
    }

    /// Asks the tracked player with bus name `name` to pause when `CanPause` holds.
    pub fn pause_player(&self, name: &str) -> bool {
        self.call_player(name, "Pause")
    }

    /// Asks the tracked player with bus name `name` to play when `CanPlay` holds.
    pub fn play_player(&self, name: &str) -> bool {
        self.call_player(name, "Play")
    }

    fn call_player(&self, name: &str, method: &str) -> bool {
        let allowed = {
            let players = self.players.borrow();
            players
                .iter()
                .find(|player| player.name == name)
                .is_some_and(|player| player.can_call(method))
        };
        if !allowed {
            return false;
        }
        self.ask_on(name, PLAYER, method, ());
        true
    }

    fn ask<B>(&self, interface: &'static str, method: &str, body: B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType + 'static,
    {
        let name = {
            let players = self.players.borrow();
            self.front(&players).map(|player| player.name.clone())
        };
        if let Some(name) = name {
            self.ask_on(&name, interface, method, body);
        }
    }

    fn ask_on<B>(&self, name: &str, interface: &'static str, method: &str, body: B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType + 'static,
    {
        let Some(bus) = self.bus.get().cloned() else {
            return;
        };
        let name = name.to_owned();
        let method = method.to_owned();
        meridian_loop::spawn(async move {
            let call = bus.call_method(
                Some(name.as_str()),
                PATH,
                Some(interface),
                method.as_str(),
                &body,
            );
            match meridian_loop::within(DBUS_CALL_TIMEOUT, call).await {
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    tracing::warn!("{interface} {method} on {name} failed: {error}");
                }
                None => tracing::warn!("{interface} {method} on {name} timed out"),
            }
        });
    }

    fn pause_target<'a>(&self, players: &'a [Player]) -> Option<&'a Player> {
        let chosen = self.chosen.borrow();
        let chosen_playing = players
            .iter()
            .find(|player| player.playing() && chosen.as_ref() == Some(&player.name));
        chosen_playing
            .filter(|player| player.can_call("Pause"))
            .or_else(|| {
                players
                    .iter()
                    .find(|player| player.playing() && player.can_call("Pause"))
            })
            .or(chosen_playing)
            .or_else(|| players.iter().find(|player| player.playing()))
            .or_else(|| self.front(players))
    }

    fn front<'a>(&self, players: &'a [Player]) -> Option<&'a Player> {
        let chosen = self.chosen.borrow();
        let with_tracks = players.iter().filter(|player| player.has_track());
        with_tracks
            .clone()
            .find(|player| chosen.as_ref() == Some(&player.name))
            .or_else(|| with_tracks.max_by_key(|player| (player.playing(), player.last_played)))
    }

    async fn find(weak: Weak<Self>, load_apps: bool) {
        let bus_res = if load_apps {
            let (bus_res, apps_res) = futures_util::future::join(
                bus::session(),
                meridian_loop::off_thread(meridian_desktop::apps::all),
            )
            .await;
            if let (Some(players), Ok(entries)) = (weak.upgrade(), apps_res) {
                players.set_apps(entries);
            }
            bus_res
        } else {
            bus::session().await
        };
        let bus = match bus_res {
            Ok(bus) => bus,
            Err(error) => {
                tracing::warn!("no session bus to find players on: {error}");
                return;
            }
        };
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DBUS)
            .and_then(|rule| rule.path("/org/freedesktop/DBus"))
            .and_then(|rule| rule.interface(DBUS))
            .and_then(|rule| rule.member("NameOwnerChanged"))
            .and_then(|rule| rule.arg0ns(PREFIX))
            .map(zbus::match_rule::Builder::build);
        let owners = match rule {
            Ok(rule) => MessageStream::for_match_rule(rule, &bus, None).await,
            Err(error) => Err(error),
        };
        let mut owners = match owners {
            Ok(owners) => owners,
            Err(error) => {
                tracing::warn!("players are not followed: {error}");
                return;
            }
        };
        let listed = bus.call_method(
            Some(DBUS),
            "/org/freedesktop/DBus",
            Some(DBUS),
            "ListNames",
            &(),
        );
        let cut = bus::Cut::default();
        let names: Vec<String> = match cut
            .at(listed, &mut owners)
            .await
            .and_then(|reply| reply.body().deserialize::<Vec<String>>())
        {
            Ok(names) => names,
            Err(error) => {
                tracing::warn!("the players there are not listed: {error}");
                Vec::new()
            }
        };
        let Some(players) = weak.upgrade() else {
            return;
        };
        let bus = players.bus.get_or_init(|| bus).clone();
        let mut initial_owners = Vec::new();
        for name in names {
            if is_player(&name) {
                let owner = lookup_name_owner(&bus, &name).await;
                initial_owners.push((name, owner));
            }
        }
        for (name, owner) in initial_owners {
            players.add(&bus, name, owner);
        }
        drop(players);
        let mut owners = pin!(owners);
        while let Some(owner) = owners.next().await {
            let Some((name, _, owner)) = owner
                .ok()
                .filter(|owner| cut.passes(owner))
                .and_then(|owner| bus::body::<(String, String, String)>(&owner))
            else {
                continue;
            };
            let Some(players) = weak.upgrade() else {
                return;
            };
            if !is_player(&name) {
                continue;
            }
            players.remove(&name);
            if !owner.is_empty() {
                players.add(&bus, name, Some(owner));
            }
        }
    }

    fn add(self: &Rc<Self>, bus: &Connection, name: String, owner: Option<String>) {
        // There twice, as listed and as come.
        if self.players.borrow().iter().any(|kept| kept.name == name) {
            return;
        }
        if self.players.borrow().len() >= MAX_PLAYERS {
            tracing::debug!("{name} is not followed: {MAX_PLAYERS} players are");
            return;
        }
        if let Some(unique_owner) = owner.as_deref() {
            let count = self
                .players
                .borrow()
                .iter()
                .filter(|kept| kept.owner.as_deref() == Some(unique_owner))
                .count();
            if count >= MAX_PLAYERS_PER_OWNER {
                tracing::debug!(
                    "{name} is not followed: owner {unique_owner} reached {MAX_PLAYERS_PER_OWNER}"
                );
                return;
            }
        }
        let following = meridian_loop::Task::start(follow::follow(
            Rc::downgrade(self),
            bus.clone(),
            name.clone(),
            owner.clone(),
        ));
        self.players.borrow_mut().push(Player {
            name,
            owner,
            player: Properties::new(),
            application: Properties::new(),
            peer: identity::PeerInfo::default(),
            named: None,
            last_played: None,
            seeked_position: None,
            kept: None,
            _following: following,
        });
    }

    fn enforce_pid_limit(&self, name: &str, pid: Option<u32>) -> bool {
        let Some(pid) = pid else {
            return true;
        };
        let count = self
            .players
            .borrow()
            .iter()
            .filter(|kept| kept.name != name && kept.peer.pid == Some(pid))
            .count();
        if count >= MAX_PLAYERS_PER_PID {
            tracing::debug!("{name} is not followed: pid {pid} reached {MAX_PLAYERS_PER_PID}");
            self.remove(name);
            return false;
        }
        true
    }

    fn maybe_refresh_apps(self: &Rc<Self>, player_name: &str) {
        if !self.load_apps {
            return;
        }
        let stale = self
            .apps_loaded_at
            .get()
            .is_none_or(|loaded| loaded.elapsed() >= self.apps_cooldown.get());
        if !stale {
            return;
        }
        let unmatched_key = {
            let players = self.players.borrow();
            let apps = self.apps.borrow();
            players
                .iter()
                .find(|player| player.name == player_name)
                .and_then(|player| {
                    let resolved = self.resolve_player(player);
                    let missing = resolved.desktop_entry.is_empty()
                        || !apps
                            .iter()
                            .any(|entry| entry.app_id() == resolved.desktop_entry);
                    missing.then(|| {
                        if resolved.desktop_entry.is_empty() {
                            player.name.clone()
                        } else {
                            resolved.desktop_entry
                        }
                    })
                })
        };
        let Some(key) = unmatched_key else {
            return;
        };
        let now = Instant::now();
        {
            let mut unmatched = self.unmatched_apps.borrow_mut();
            unmatched.retain(|_, seen| now.duration_since(*seen) < UNKNOWN_APP_RETRY);
            if unmatched.contains_key(&key) {
                return;
            }
            if unmatched.len() >= MAX_UNMATCHED_APPS
                && let Some(oldest) = unmatched
                    .iter()
                    .min_by_key(|(_, seen)| **seen)
                    .map(|(k, _)| k.clone())
            {
                unmatched.remove(&oldest);
            }
            unmatched.insert(key, now);
        }
        self.reload_apps();
    }

    fn update(&self, name: &str, told: impl FnOnce(&mut Player) -> bool) {
        let mutated = {
            let mut players = self.players.borrow_mut();
            let Some(player) = players.iter_mut().find(|player| player.name == name) else {
                return;
            };
            told(player)
        };
        if !mutated {
            return;
        }
        self.keep_tracks();
        self.changed();
    }

    fn keep_tracks(&self) {
        let now = Some(Instant::now());
        let mut players = self.players.borrow_mut();
        let playing: Vec<bool> = players.iter().map(Player::playing).collect();
        for (at, player) in players.iter_mut().enumerate() {
            if playing[at] {
                player.last_played = now;
            }
            match player.named.clone() {
                Some(named) => player.kept = Some(named),
                None if playing
                    .iter()
                    .enumerate()
                    .any(|(other, &plays)| other != at && plays) =>
                {
                    player.kept = None;
                }
                None => {}
            }
        }
    }

    fn remove(&self, name: &str) {
        if self.chosen.borrow().as_deref() == Some(name) {
            self.chosen.replace(None);
        }
        let removed = {
            let mut players = self.players.borrow_mut();
            let before = players.len();
            players.retain(|player| player.name != name);
            players.len() != before
        };
        if removed {
            self.changed();
        }
    }
}

async fn lookup_name_owner(bus: &Connection, name: &str) -> Option<String> {
    let args = (name,);
    let call = bus.call_method(
        Some(DBUS),
        "/org/freedesktop/DBus",
        Some(DBUS),
        "GetNameOwner",
        &args,
    );
    let reply = meridian_loop::within(DBUS_CALL_TIMEOUT, call).await?.ok()?;
    reply.body().deserialize::<String>().ok()
}

fn is_player(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn art_url_allowed(url: &str) -> bool {
    let is_data = url
        .as_bytes()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"));
    if is_data {
        url.len() <= cover::MAX_DATA_URL_BYTES
    } else {
        url.len() <= MAX_ART_URL_BYTES
    }
}

fn cut(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(MAX_TEXT_BYTES));
    text
}
