use std::{rc::Rc, time::Instant};

use meridian_loop::bus::{self, Properties};
use zbus::ObjectPath;

use crate::{art_url_allowed, cut, identity};

const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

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
    /// Playback rate in thousandths (`None` when absent => 1.0x, `Some(0)` => 0.0x stalled/buffering).
    pub rate_millis: Option<u32>,
    /// Whether it plays in a random order, when it tells.
    pub shuffle: Option<bool>,
    /// "None", "Track" or "Playlist", when it tells.
    pub repeat: Option<String>,
}

impl Playing {
    pub fn rate(&self) -> f64 {
        self.rate_millis
            .map_or(1.0, |millis| f64::from(millis) / 1000.0)
    }

    /// Bus peer name to pass to [`crate::cover::file`], preferring the
    /// immutable unique connection name when known.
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

pub(crate) struct Player {
    pub(crate) name: String,
    pub(crate) owner: Option<String>,
    pub(crate) player: Properties,
    pub(crate) application: Properties,
    pub(crate) peer: identity::PeerInfo,
    pub(crate) named: Option<Rc<Properties>>,
    pub(crate) last_played: Option<Instant>,
    pub(crate) seeked_position: Option<(i64, Instant)>,
    pub(crate) kept: Option<Rc<Properties>>,
    pub(crate) _following: meridian_loop::Task,
}

impl Player {
    pub(crate) fn playback_status(&self) -> PlaybackStatus {
        match bus::get::<String>(&self.player, "PlaybackStatus").as_deref() {
            Some("Playing") => PlaybackStatus::Playing,
            Some("Paused") => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        }
    }

    pub(crate) fn playing(&self) -> bool {
        self.playback_status() == PlaybackStatus::Playing
    }

    pub(crate) fn told(&mut self, player: Properties) {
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

    pub(crate) fn has_track(&self) -> bool {
        let status = bus::get::<String>(&self.player, "PlaybackStatus");
        matches!(status.as_deref(), Some("Playing" | "Paused"))
            || self.named.is_some()
            || self.kept.is_some()
    }

    pub(crate) fn metadata(&self) -> Option<&Properties> {
        self.named.as_deref().or(self.kept.as_deref())
    }

    pub(crate) fn can_control(&self) -> bool {
        bus::get::<bool>(&self.player, "CanControl").unwrap_or(true)
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flag_or(name, false)
    }

    fn flag_or(&self, name: &str, default: bool) -> bool {
        self.can_control() && bus::get(&self.player, name).unwrap_or(default)
    }

    pub(crate) fn can_pause(&self) -> bool {
        self.flag_or("CanPause", true)
    }

    pub(crate) fn length(&self) -> i64 {
        self.metadata()
            .and_then(metadata_length)
            .unwrap_or(0)
            .max(0)
    }

    pub(crate) fn rate_millis(&self) -> Option<u32> {
        rate_millis_from_properties(&self.player)
    }

    pub(crate) fn can_call(&self, method: &str) -> bool {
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

    pub(crate) fn snapshot(&self, resolved: identity::ResolvedPlayer) -> PlayerSnapshot {
        PlayerSnapshot {
            player: self.name.clone(),
            status: self.playback_status(),
            can_pause: self.can_call("Pause"),
            can_play: self.can_call("Play"),
            pid: self.peer.pid,
            flatpak_id: self.peer.flatpak_id.clone(),
            desktop_entry: resolved.desktop_entry,
        }
    }

    pub(crate) fn listed(&self, resolved: identity::ResolvedPlayer) -> Listed {
        Listed {
            player: self.name.clone(),
            identity: resolved.identity,
            desktop_entry: resolved.desktop_entry,
            playing: self.playing(),
        }
    }

    pub(crate) fn to_playing(&self, resolved: identity::ResolvedPlayer) -> Playing {
        let metadata = self.metadata();
        let text = |key: &str| {
            metadata
                .and_then(|metadata| bus::get::<String>(metadata, key))
                .filter(|text| !text.is_empty())
        };
        let is_playing = self.playing();
        Playing {
            player: self.name.clone(),
            owner: self.owner.clone().unwrap_or_default(),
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
            can_go_previous: self.flag("CanGoPrevious"),
            can_play_pause: if is_playing {
                self.can_pause()
            } else {
                self.flag("CanPlay")
            },
            can_go_next: self.flag("CanGoNext"),
            can_raise: bus::get(&self.application, "CanRaise").unwrap_or(false),
            length: self.length(),
            can_seek: self.flag("CanSeek"),
            rate_millis: self.rate_millis(),
            shuffle: bus::get(&self.player, "Shuffle"),
            repeat: bus::get(&self.player, "LoopStatus"),
        }
    }

    pub(crate) fn seek_target(&self, microseconds: i64) -> Option<(ObjectPath<'static>, i64)> {
        if !self.flag("CanSeek") {
            return None;
        }
        let track = self.metadata().and_then(track_id)?;
        let length = self.length();
        let pos = if length > 0 {
            microseconds.clamp(0, length)
        } else {
            microseconds.max(0)
        };
        Some((track, pos))
    }
}

pub(crate) fn rate_millis_from_properties(properties: &Properties) -> Option<u32> {
    let rate = bus::get::<f64>(properties, "Rate").filter(|rate| rate.is_finite())?;
    if rate <= 0.0 {
        Some(0)
    } else {
        Some((rate.clamp(0.05, 16.0) * 1000.0).round() as u32)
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
