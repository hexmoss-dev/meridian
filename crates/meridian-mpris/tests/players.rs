//! The players followed on a bus of the test's own.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use meridian_loop::Loop;
use meridian_mpris::{PlaybackStatus, Players};
use meridian_testing::{Bus, Reply, Service, value};
use zbus::zvariant::OwnedObjectPath;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const APPLICATION_XML: &str = r#"<node><interface name="org.mpris.MediaPlayer2">
  <method name="Raise"/>
  <property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
</interface></node>"#;
const PLAYER_XML: &str = r#"<node><interface name="org.mpris.MediaPlayer2.Player">
  <method name="Play"/>
  <method name="Pause"/>
  <method name="PlayPause"/>
  <method name="Stop"/>
  <method name="Next"/>
  <method name="Previous"/>
  <method name="SetPosition"><arg type="o" direction="in"/><arg type="x" direction="in"/></method>
  <signal name="Seeked"><arg type="x"/></signal>
  <property name="PlaybackStatus" type="s" access="read"/>
  <property name="Metadata" type="a{sv}" access="read"/>
  <property name="Position" type="x" access="read"/>
  <property name="Rate" type="d" access="read"/>
  <property name="CanControl" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/>
  <property name="CanPause" type="b" access="read"/>
  <property name="CanGoNext" type="b" access="read"/>
  <property name="CanGoPrevious" type="b" access="read"/>
  <property name="CanSeek" type="b" access="read"/>
  <property name="Shuffle" type="b" access="readwrite"/>
  <property name="LoopStatus" type="s" access="readwrite"/>
</interface></node>"#;

fn wait(running: &mut Loop, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        running
            .turn(Some(Duration::from_millis(5)))
            .expect("the loop turns");
    }
}

fn idle(running: &mut Loop) {
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        running
            .turn(Some(Duration::from_millis(5)))
            .expect("the loop turns");
    }
}

fn start_simple_player(
    bus: &Bus,
    bus_name: &str,
    identity: &str,
    desktop_entry: &str,
    status: &str,
    title: &str,
) -> Service {
    Service::builder(bus_name)
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [
                ("Identity", value(identity)),
                ("DesktopEntry", value(desktop_entry)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value(status)),
                (
                    "Metadata",
                    value(HashMap::from([("xesam:title", value(title))])),
                ),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address())
}

#[test]
#[expect(
    unsafe_code,
    reason = "the environment is set before any thread reads it"
)]
fn the_player_shown_is_followed_and_asked() {
    let directory = tempfile::tempdir().expect("a directory for the bus");
    let bus = Bus::start(directory.path());
    // SAFETY: the only test in its binary, before it connects to any bus.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", bus.address());
        std::env::set_var("XDG_DATA_HOME", directory.path().join("data"));
        std::env::set_var("XDG_DATA_DIRS", directory.path().join("empty-system-data"));
    }
    let applications = directory.path().join("data/applications");
    std::fs::create_dir_all(&applications).expect("applications dir");
    std::fs::write(
        applications.join("org.mozilla.firefox.desktop"),
        "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\nStartupWMClass=firefox\n",
    )
    .expect("desktop entry written");

    let mut running = Loop::new().expect("a loop");
    let players = Players::watch(|| ());

    follows_and_controls_primary_player(&mut running, &bus, &players);
    resolves_player_identities(&mut running, &bus, &players);
    gates_capabilities(&mut running, &bus, &players);
    defaults_omitted_can_pause_from_can_control(&mut running, &bus, &players);
    pause_targets_playing_player_over_paused_chosen(&mut running, &bus, &players);
    controls_specific_players_and_snapshots(&mut running, &bus);
    resets_vanished_choice(&mut running, &bus, &players);
    tolerates_hung_player_without_blocking_others(&mut running, &bus, &players);
    single_owner_name_flood_and_noop_signals(&mut running, &bus, &players);
}

fn follows_and_controls_primary_player(running: &mut Loop, bus: &Bus, players: &Players) {
    let metadata = HashMap::from([
        ("xesam:title", value("A Song")),
        ("xesam:artist", value(vec!["Someone", "Another"])),
        ("mpris:length", value(300_000_000u64)),
        (
            "mpris:trackid",
            value(OwnedObjectPath::try_from("/org/example/track/1").expect("a track id")),
        ),
    ]);
    let player = Service::builder("org.mpris.MediaPlayer2.example")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value("Example"))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                ("Metadata", value(metadata)),
                ("Position", value(42_000_000i64)),
                ("CanSeek", value(true)),
                ("Shuffle", value(false)),
                ("LoopStatus", value("None")),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());

    wait(running, "the player", || players.shown().is_some());
    let shown = players.shown().expect("a player shown");
    assert_eq!(
        (shown.title.as_str(), shown.artist.as_str(), shown.length),
        ("A Song", "Someone, Another", 300_000_000)
    );
    assert!(shown.playing && shown.can_seek);
    assert_eq!(
        (shown.shuffle, shown.repeat.as_deref()),
        (Some(false), Some("None"))
    );
    assert_eq!(zbus::block_on(players.position()), Some(42_000_000));

    players.seek_to(5_000_000);
    wait(running, "the seek", || {
        !player.calls_to("SetPosition").is_empty()
    });
    let (track_id, position): (OwnedObjectPath, i64) = player.calls_to("SetPosition")[0].args();
    assert_eq!(track_id.as_str(), "/org/example/track/1");
    assert_eq!(position, 5_000_000);

    players.set_shuffle(true);
    players.set_repeat("Track");
    wait(running, "shuffle and repeat", || {
        players.shown().is_some_and(|shown| {
            shown.shuffle == Some(true) && shown.repeat.as_deref() == Some("Track")
        })
    });

    player.emit(PATH, PLAYER, "Seeked", &(7i64,));
    wait(running, "the jump", || players.jumps() == 1);
    assert_eq!(
        players.seeked_position().map(|(pos, _)| pos),
        Some(7),
        "Seeked signal must record the reported position"
    );

    let pretender = Service::builder("org.example.Pretender")
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [("PlaybackStatus", value("Playing"))],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());
    pretender
        .properties_of(PATH, PLAYER)
        .set("PlaybackStatus", value("Stopped"));
    pretender.emit(PATH, PLAYER, "Seeked", &(9i64,));
    idle(running);
    assert!(players.shown().is_some_and(|shown| shown.playing));
    assert_eq!(players.jumps(), 1);

    told_too_long(running, players, &player);

    drop(player);
    wait(running, "the player gone", || players.shown().is_none());
}

fn start_hung_peer(
    bus: &Bus,
    bus_name: &str,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
    let address = bus.address().to_owned();
    let name = bus_name.to_owned();
    let handle = std::thread::spawn(move || {
        zbus::block_on(async move {
            let conn = zbus::connection::Builder::address(address.as_str())
                .expect("valid bus address")
                .internal_executor(false)
                .build()
                .await
                .expect("hung connection built");
            let executor = conn.executor();
            let req = conn.request_name(name.as_str());
            let tick = async {
                loop {
                    executor.tick().await;
                }
            };
            match futures_util::future::select(std::pin::pin!(req), std::pin::pin!(tick)).await {
                futures_util::future::Either::Left((result, _)) => {
                    result.expect("hung name requested");
                }
                futures_util::future::Either::Right(_) => unreachable!(),
            }
            let _ = ready_tx.send(());
            let _ = stop_rx.recv();
            drop(conn);
        });
    });
    ready_rx.recv().expect("hung peer registered");
    (stop_tx, handle)
}

fn tolerates_hung_player_without_blocking_others(running: &mut Loop, bus: &Bus, players: &Players) {
    let (stop_hung, hung_thread) = start_hung_peer(bus, "org.mpris.MediaPlayer2.hung");
    let healthy = Service::builder("org.mpris.MediaPlayer2.healthy")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value("Healthy")), ("DesktopEntry", value(""))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                ("Rate", value(1.5f64)),
                (
                    "Metadata",
                    value(HashMap::from([
                        ("xesam:title", value("Smooth Track")),
                        ("mpris:length", value(120_000_000i64)),
                        (
                            "mpris:trackid",
                            value(
                                OwnedObjectPath::try_from(
                                    "/org/mpris/MediaPlayer2/TrackList/NoTrack",
                                )
                                .expect("notrack"),
                            ),
                        ),
                    ])),
                ),
                ("CanSeek", value(true)),
                ("CanPlay", value(true)),
                ("CanPause", value(true)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());

    wait(running, "healthy player shown despite hung peer", || {
        players
            .shown()
            .is_some_and(|s| s.player == "org.mpris.MediaPlayer2.healthy")
    });
    let shown = players.shown().expect("healthy shown");
    assert_eq!(shown.rate_millis, 1500);
    assert!((shown.rate() - 1.5).abs() < 1e-6);

    players.seek_to(30_000_000);
    idle(running);
    assert!(
        healthy.calls_to("SetPosition").is_empty(),
        "SetPosition must not be called with TrackList/NoTrack"
    );

    drop(healthy);
    drop(stop_hung);
    hung_thread.join().expect("hung thread exits");
    wait(running, "hung/healthy players gone", || {
        players.shown().is_none()
    });
}

fn gates_capabilities(running: &mut Loop, bus: &Bus, players: &Players) {
    let locked = Service::builder("org.mpris.MediaPlayer2.locked")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value("Locked")), ("DesktopEntry", value(""))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                (
                    "Metadata",
                    value(HashMap::from([
                        ("xesam:title", value("Live Stream")),
                        ("xesam:artist", value(vec!["", "Radio", "  "])),
                        ("mpris:length", value(-5_000_000i64)),
                        (
                            "mpris:trackid",
                            value(
                                OwnedObjectPath::try_from("/org/example/track/live")
                                    .expect("track id"),
                            ),
                        ),
                    ])),
                ),
                ("CanControl", value(true)),
                ("CanPlay", value(true)),
                ("CanPause", value(false)),
                ("CanSeek", value(false)),
                ("CanGoNext", value(false)),
                ("CanGoPrevious", value(false)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());

    wait(running, "locked player shown", || {
        players
            .shown()
            .is_some_and(|shown| shown.player == "org.mpris.MediaPlayer2.locked")
    });
    let shown = players.shown().expect("locked shown");
    assert_eq!(shown.length, 0, "negative length must clamp to zero");
    assert_eq!(
        shown.artist, "Radio",
        "blank artist entries must be filtered"
    );
    assert!(!shown.can_seek);
    assert!(!shown.can_play_pause);

    players.seek_to(10_000_000);
    players.call("PlayPause");
    idle(running);
    assert!(
        locked.calls_to("SetPosition").is_empty(),
        "seek_to must not call SetPosition when CanSeek is false"
    );
    assert!(
        locked.calls_to("PlayPause").is_empty(),
        "PlayPause must not be sent when CanPause is false while playing"
    );
    drop(locked);
    wait(running, "locked player gone", || players.shown().is_none());
}

fn defaults_omitted_can_pause_from_can_control(running: &mut Loop, bus: &Bus, players: &Players) {
    let minimal = start_simple_player(
        bus,
        "org.mpris.MediaPlayer2.minimal",
        "Minimal",
        "",
        "Playing",
        "Podcast",
    );
    wait(running, "minimal player shown", || {
        players
            .shown()
            .is_some_and(|shown| shown.player == "org.mpris.MediaPlayer2.minimal")
    });
    let shown = players.shown().expect("minimal shown");
    assert!(
        shown.can_play_pause,
        "omitted CanPause must default to true when CanControl is true"
    );
    assert!(
        players
            .snapshots()
            .iter()
            .any(|snap| snap.player == "org.mpris.MediaPlayer2.minimal" && snap.can_pause),
        "snapshot must report can_pause=true when CanPause is omitted and CanControl is true"
    );
    assert!(players.pause_player("org.mpris.MediaPlayer2.minimal"));
    wait(running, "Pause delivered to minimal player", || {
        !minimal.calls_to("Pause").is_empty()
    });
    players.call("PlayPause");
    wait(running, "PlayPause delivered to minimal player", || {
        !minimal.calls_to("PlayPause").is_empty()
    });
    drop(minimal);
    wait(running, "minimal player gone", || players.shown().is_none());

    let uncontrollable = Service::builder("org.mpris.MediaPlayer2.uncontrollable")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [
                ("Identity", value("Uncontrollable")),
                ("DesktopEntry", value("")),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                ("CanControl", value(false)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());
    wait(running, "uncontrollable player shown", || {
        players
            .shown()
            .is_some_and(|shown| shown.player == "org.mpris.MediaPlayer2.uncontrollable")
    });
    assert!(
        !players
            .shown()
            .expect("uncontrollable shown")
            .can_play_pause,
        "omitted CanPause must stay false when CanControl is false"
    );
    assert!(!players.pause_player("org.mpris.MediaPlayer2.uncontrollable"));
    players.call("Pause");
    idle(running);
    assert!(uncontrollable.calls_to("Pause").is_empty());
    drop(uncontrollable);
    wait(running, "uncontrollable player gone", || {
        players.shown().is_none()
    });
}

fn pause_targets_playing_player_over_paused_chosen(
    running: &mut Loop,
    bus: &Bus,
    players: &Players,
) {
    let paused = start_controllable_player(
        bus,
        "org.mpris.MediaPlayer2.paused",
        "Paused",
        "Paused",
        true,
    );
    let playing = start_controllable_player(
        bus,
        "org.mpris.MediaPlayer2.playing",
        "Playing",
        "Playing",
        true,
    );
    wait(running, "both players listed", || players.list().len() == 2);
    players.choose("org.mpris.MediaPlayer2.paused");
    assert_eq!(
        players.shown().map(|shown| shown.player),
        Some("org.mpris.MediaPlayer2.paused".to_owned())
    );
    assert!(players.has_playing());

    players.call("Pause");
    wait(running, "Pause delivered to playing player", || {
        !playing.calls_to("Pause").is_empty()
    });
    idle(running);
    assert!(
        paused.calls_to("Pause").is_empty(),
        "Pause must target the playing player when the chosen player is already paused"
    );

    paused
        .properties_of(PATH, PLAYER)
        .set("PlaybackStatus", value("Playing"));
    wait(running, "chosen player playing", || {
        players.shown().is_some_and(|shown| shown.playing)
    });
    let playing_before = playing.calls_to("Pause").len();
    players.call("Pause");
    wait(running, "Pause delivered to playing chosen player", || {
        !paused.calls_to("Pause").is_empty()
    });
    idle(running);
    assert_eq!(
        playing.calls_to("Pause").len(),
        playing_before,
        "Pause must prefer the chosen player when it is playing"
    );

    paused
        .properties_of(PATH, PLAYER)
        .set("PlaybackStatus", value("Paused"));
    playing
        .properties_of(PATH, PLAYER)
        .set("PlaybackStatus", value("Paused"));
    wait(running, "both players paused", || {
        players.list().iter().all(|listed| !listed.playing)
    });
    assert!(!players.has_playing());
    let paused_before = paused.calls_to("Pause").len();
    players.call("Pause");
    wait(
        running,
        "Pause falls back to front when none playing",
        || paused.calls_to("Pause").len() > paused_before,
    );

    drop(playing);
    drop(paused);
    wait(running, "pause target players gone", || {
        players.shown().is_none()
    });
}

fn start_controllable_player(
    bus: &Bus,
    bus_name: &str,
    identity: &str,
    status: &str,
    can_play_and_pause: bool,
) -> Service {
    Service::builder(bus_name)
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value(identity)), ("DesktopEntry", value(""))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value(status)),
                ("CanControl", value(true)),
                ("CanPlay", value(can_play_and_pause)),
                ("CanPause", value(can_play_and_pause)),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address())
}

fn controls_specific_players_and_snapshots(running: &mut Loop, bus: &Bus) {
    let players = Players::watch_without_apps(|| ());
    let first = start_controllable_player(
        bus,
        "org.mpris.MediaPlayer2.first",
        "First",
        "Playing",
        true,
    );
    let second = start_controllable_player(
        bus,
        "org.mpris.MediaPlayer2.second",
        "Second",
        "Paused",
        true,
    );
    let stopped = start_controllable_player(
        bus,
        "org.mpris.MediaPlayer2.stopped",
        "Stopped",
        "Stopped",
        false,
    );

    wait(running, "all three snapshots with pids", || {
        let snaps = players.snapshots();
        snaps.len() == 3 && snaps.iter().all(|snap| snap.pid.is_some())
    });
    let snaps = players.snapshots();
    let own_pid = Some(std::process::id());
    let snap_of = |name: &str| {
        snaps
            .iter()
            .find(|snap| snap.player == name)
            .expect("tracked player snapshot")
    };
    let first_snap = snap_of("org.mpris.MediaPlayer2.first");
    assert_eq!(first_snap.status, PlaybackStatus::Playing);
    assert!(first_snap.can_pause && first_snap.can_play);
    assert_eq!(first_snap.pid, own_pid);

    let second_snap = snap_of("org.mpris.MediaPlayer2.second");
    assert_eq!(second_snap.status, PlaybackStatus::Paused);
    assert_eq!(second_snap.pid, own_pid);

    let stopped_snap = snap_of("org.mpris.MediaPlayer2.stopped");
    assert_eq!(stopped_snap.status, PlaybackStatus::Stopped);
    assert!(!stopped_snap.can_pause && !stopped_snap.can_play);

    assert!(players.pause_player("org.mpris.MediaPlayer2.first"));
    assert!(!players.pause_player("org.mpris.MediaPlayer2.stopped"));
    assert!(!players.pause_player("org.mpris.MediaPlayer2.missing"));
    wait(running, "Pause delivered to first", || {
        !first.calls_to("Pause").is_empty()
    });
    idle(running);
    assert_eq!(first.calls_to("PlayPause").len(), 0);
    assert_eq!(second.calls_to("Pause").len(), 0);
    assert_eq!(second.calls_to("PlayPause").len(), 0);

    assert!(players.play_player("org.mpris.MediaPlayer2.first"));
    wait(running, "Play delivered to first", || {
        !first.calls_to("Play").is_empty()
    });
    idle(running);
    assert_eq!(second.calls_to("Play").len(), 0);

    players.call("Stop");
    wait(running, "Stop delivered to front player", || {
        !first.calls_to("Stop").is_empty()
    });

    drop(stopped);
    drop(second);
    drop(first);
    wait(running, "snapshot test players gone", || {
        players.snapshots().is_empty()
    });
}

fn resets_vanished_choice(running: &mut Loop, bus: &Bus, players: &Players) {
    let first = start_simple_player(
        bus,
        "org.mpris.MediaPlayer2.first",
        "First",
        "",
        "Playing",
        "Song One",
    );
    let second = start_simple_player(
        bus,
        "org.mpris.MediaPlayer2.second",
        "Second",
        "",
        "Playing",
        "Song Two",
    );
    wait(running, "both players present", || {
        players.list().len() == 2
    });
    players.choose("org.mpris.MediaPlayer2.first");
    assert_eq!(
        players.shown().map(|s| s.player),
        Some("org.mpris.MediaPlayer2.first".to_owned())
    );
    drop(first);
    wait(running, "second becomes shown", || {
        players
            .shown()
            .is_some_and(|s| s.player == "org.mpris.MediaPlayer2.second")
    });
    let returned = start_simple_player(
        bus,
        "org.mpris.MediaPlayer2.first",
        "First",
        "",
        "Paused",
        "Paused Again",
    );
    wait(running, "first returned", || players.list().len() == 2);
    assert_eq!(
        players.shown().map(|s| s.player),
        Some("org.mpris.MediaPlayer2.second".to_owned()),
        "returning vanished player must not reclaim stale chosen state"
    );
    drop(returned);
    drop(second);
    wait(running, "choice test players gone", || {
        players.shown().is_none()
    });
}

fn resolves_player_identities(running: &mut Loop, bus: &Bus, players: &Players) {
    let firefox = Service::builder("org.mpris.MediaPlayer2.firefox.instance_1_42")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [
                ("Identity", value("Mozilla org.mozilla.firefox")),
                ("DesktopEntry", value("firefox")),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                (
                    "Metadata",
                    value(HashMap::from([("xesam:title", value("Video"))])),
                ),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());
    let fallback = Service::builder("org.mpris.MediaPlayer2.com.spotify.Client.instance99")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value("")), ("DesktopEntry", value(""))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Paused")),
                (
                    "Metadata",
                    value(HashMap::from([("xesam:title", value("Track"))])),
                ),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());

    wait(running, "both players listed", || players.list().len() == 2);
    let listed = players.list();
    let fx = listed
        .iter()
        .find(|p| p.player == "org.mpris.MediaPlayer2.firefox.instance_1_42")
        .expect("firefox listed");
    assert_eq!(fx.identity, "Firefox");
    let shown = players.shown().expect("firefox shown");
    assert_eq!(shown.desktop_entry, "org.mozilla.firefox");

    let fb = listed
        .iter()
        .find(|p| p.player == "org.mpris.MediaPlayer2.com.spotify.Client.instance99")
        .expect("fallback listed");
    assert_eq!(fb.identity, "Spotify");

    drop(firefox);
    drop(fallback);
    wait(running, "identity test players gone", || {
        players.shown().is_none()
    });
}

fn told_too_long(running: &mut Loop, players: &Players, player: &Service) {
    let long = HashMap::from([
        ("xesam:title", value("é".repeat(512 * 1024))),
        (
            "mpris:artUrl",
            value(format!("file:///{}", "a".repeat(5 * 1024))),
        ),
    ]);
    player
        .properties_of(PATH, PLAYER)
        .set("Metadata", value(long));
    wait(running, "the long title", || {
        players
            .shown()
            .is_some_and(|shown| shown.title.starts_with('é'))
    });
    let shown = players.shown().expect("a player shown");
    assert!(shown.title.len() <= 1024, "{} bytes", shown.title.len());
    assert!(shown.title.len() > 1000);
    assert_eq!(shown.art_url, "");

    let https_too_long = HashMap::from([
        ("xesam:title", value("Long Https")),
        (
            "mpris:artUrl",
            value(format!("https://example.org/{}", "b".repeat(5 * 1024))),
        ),
    ]);
    player
        .properties_of(PATH, PLAYER)
        .set("Metadata", value(https_too_long));
    wait(running, "long https metadata", || {
        players
            .shown()
            .is_some_and(|shown| shown.title == "Long Https")
    });
    assert_eq!(
        players.shown().expect("long https shown").art_url,
        "",
        "https artUrl above 4096 bytes must still be dropped"
    );

    let data_url = format!("data:image/png;base64,{}", "AAAA".repeat(4 * 1024));
    let inline_art = HashMap::from([
        ("xesam:title", value("Inline Art")),
        ("mpris:artUrl", value(data_url.clone())),
    ]);
    player
        .properties_of(PATH, PLAYER)
        .set("Metadata", value(inline_art));
    wait(running, "inline data art metadata", || {
        players
            .shown()
            .is_some_and(|shown| shown.title == "Inline Art")
    });
    let shown = players.shown().expect("inline art shown");
    assert_eq!(
        shown.art_url, data_url,
        "inline data: artUrl within bounded limit must be retained"
    );
    assert!(
        shown.owner.starts_with(':'),
        "tracked player must pin its unique bus owner, got {:?}",
        shown.owner
    );
    assert_eq!(shown.cover_peer(), shown.owner);
}

fn single_owner_name_flood_and_noop_signals(running: &mut Loop, bus: &Bus, players: &Players) {
    use std::{cell::Cell, rc::Rc};

    // One connection claiming 64 MPRIS names must not exhaust MAX_PLAYERS for other peers.
    let spammer = bus.connect();
    for i in 0..64 {
        spammer
            .request_name(format!("org.mpris.MediaPlayer2.spam{i}"))
            .expect("spam name requested");
    }
    idle(running);
    assert!(
        players.snapshots().len() <= 4,
        "single bus owner must be capped below MAX_PLAYERS, tracked {}",
        players.snapshots().len()
    );

    let legit = start_simple_player(
        bus,
        "org.mpris.MediaPlayer2.legit",
        "Legit Player",
        "legit",
        "Playing",
        "Legit Song",
    );
    wait(
        running,
        "legit player accepted despite single-owner flood",
        || {
            players
                .shown()
                .is_some_and(|shown| shown.title == "Legit Song")
        },
    );

    // Emitting PropertiesChanged with only unknown keys or unchanged values must not wake followers.
    let wakes = Rc::new(Cell::new(0u32));
    let wakes_cb = Rc::clone(&wakes);
    let sub = players.follow(move || wakes_cb.set(wakes_cb.get() + 1));

    let bogus_conn = bus.connect();
    let _ = legit;
    let emitter = Service::builder("org.mpris.MediaPlayer2.nooptest")
        .object_with_properties(
            PATH,
            APPLICATION_XML,
            [("Identity", value("Noop"))],
            |_, _| Ok(Reply::empty()),
        )
        .object_with_properties(
            PATH,
            PLAYER_XML,
            [
                ("PlaybackStatus", value("Playing")),
                (
                    "Metadata",
                    value(HashMap::from([("xesam:title", value("Noop Song"))])),
                ),
            ],
            |_, _| Ok(Reply::empty()),
        )
        .start(bus.address());
    wait(running, "nooptest player", || {
        players
            .snapshots()
            .iter()
            .any(|p| p.player == "org.mpris.MediaPlayer2.nooptest")
    });
    idle(running);
    wakes.set(0);

    // Setting the same PlaybackStatus again must not trigger changed().
    emitter
        .properties_of(PATH, PLAYER)
        .set("PlaybackStatus", value("Playing"));
    idle(running);
    assert_eq!(
        wakes.get(),
        0,
        "unchanged PropertiesChanged must not invoke changed() callbacks"
    );

    players.unfollow(sub);
    drop(emitter);
    drop(bogus_conn);
    drop(spammer);
}
