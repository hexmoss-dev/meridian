use super::*;

#[test]
fn bus_name_sanitizes_desktop_entry_and_name() {
    let id = MprisIdentity::new("Reel Player", "org.hexmoss.Reel");
    let name = id.bus_name(3);
    assert!(name.starts_with("org.mpris.MediaPlayer2.org_hexmoss_Reel.instance"));
    assert!(name.ends_with("_3"));
    assert!(zbus::names::WellKnownName::try_from(name.as_str()).is_ok());

    let fallback = MprisIdentity::new("123!!!", "");
    let name = fallback.bus_name(1);
    assert!(name.starts_with("org.mpris.MediaPlayer2.player.instance"));
    assert!(zbus::names::WellKnownName::try_from(name.as_str()).is_ok());
}

#[test]
fn mpris_seek_to_allows_unknown_duration_and_clamps_known_duration() {
    use std::sync::mpsc;

    let shared = Arc::new(SharedState::new(
        (640, 360),
        Duration::ZERO,
        Vec::new(),
        Vec::new(),
        None,
    ));
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let inhibitor = Arc::new(SleepInhibitor::new(
        Arc::clone(&shared),
        "TestApp".to_owned(),
    ));
    let state = MprisState {
        context: MprisContext {
            shared: Arc::clone(&shared),
            commands: Arc::new(Mutex::new(cmd_tx)),
            inhibitor,
            metadata: Arc::new(Mutex::new((VideoMetadata::new(), 0))),
            on_raise: Arc::new(Mutex::new(None)),
            media_name: "Live".to_owned(),
        },
        identity: MprisIdentity::new("Test", "org.hexmoss.meridian.test"),
        track_id: OwnedObjectPath::try_from("/org/hexmoss/meridian/video/track/1")
            .expect("track path"),
    };

    assert_eq!(state.seek_to(15_000_000), 15_000_000);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::from_secs(15)
    ));
    assert_eq!(state.seek_to(-5_000_000), 0);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::ZERO
    ));

    shared.duration_ms.store(10_000, Ordering::Release);
    assert_eq!(state.seek_to(15_000_000), 10_000_000);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::from_secs(10)
    ));
}
