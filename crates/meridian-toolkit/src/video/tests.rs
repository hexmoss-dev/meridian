use std::{sync::mpsc, thread, time::Instant};

use meridian_media::container::MediaIndex;
use meridian_style::{Choices, Style};

use super::*;
use crate::{
    App, Body, Context, Page, button,
    input::Fingers,
    testing::AppDriver,
    view::{Finger, Key, Modifiers, WidgetInput},
};

const SHORT_HIDE_DELAY: Duration = Duration::from_millis(30);

fn test_player() -> VideoPlayer {
    test_player_named("Test")
}

fn test_player_named(media_name: &str) -> VideoPlayer {
    let shared = Arc::new(SharedState::new(
        (640, 360),
        Duration::from_secs(45),
        vec![AudioTrackInfo {
            index: 0,
            label: "English".to_owned(),
            language: Some("en".to_owned()),
            codec: "AAC".to_owned(),
            channels: 2,
        }],
        Vec::new(),
        None,
    ));
    let (tx, _rx) = mpsc::channel();
    let worker = thread::spawn(|| {});
    let inner = VideoPlayerInner::new(
        FrameSink::headless(),
        Transform::Normal,
        shared,
        WorkerHandle {
            commands: tx,
            worker,
            #[cfg(feature = "streaming")]
            cancel_readers: Vec::new(),
        },
        media_name.to_owned(),
        #[cfg(feature = "streaming")]
        None,
    );
    inner.controls.borrow_mut().delay = SHORT_HIDE_DELAY;
    VideoPlayer(inner)
}

fn set_playback(
    player: &VideoPlayer,
    playing: bool,
    ended: bool,
    buffering: bool,
    error: Option<&str>,
) {
    player.0.shared.playing.store(playing, Ordering::Release);
    player.0.shared.ended.store(ended, Ordering::Release);
    player
        .0
        .shared
        .buffering
        .store(buffering, Ordering::Release);
    if let Some(message) = error {
        player.0.shared.set_error(message.to_owned());
    } else {
        player.0.shared.clear_error();
        player.0.shared.signal();
    }
}

fn spin_driver(driver: &mut AppDriver<AutoHideApp>, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        driver.settle();
        thread::sleep(Duration::from_millis(5));
    }
    driver.settle();
}

#[derive(Clone)]
enum AutoHideMsg {
    Video(VideoEvent),
    State,
    Outside,
    SetMounted(bool),
}

struct AutoHideApp {
    player: VideoPlayer,
    mounted: bool,
}

impl App for AutoHideApp {
    type Message = AutoHideMsg;

    fn update(&mut self, message: AutoHideMsg) {
        match message {
            AutoHideMsg::Video(event) => self.player.apply(event),
            AutoHideMsg::State | AutoHideMsg::Outside => {}
            AutoHideMsg::SetMounted(mounted) => self.mounted = mounted,
        }
    }

    fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<AutoHideMsg>> {
        vec![self.player.updates().map(|_| AutoHideMsg::State)]
    }

    fn body(&self, _cx: &Context) -> Body<AutoHideMsg> {
        let content: View<AutoHideMsg> = if self.mounted {
            crate::column![
                button("Outside").on_press(AutoHideMsg::Outside),
                video_player(&self.player, AutoHideMsg::Video).expand(),
            ]
            .expand()
            .into()
        } else {
            button("Outside").on_press(AutoHideMsg::Outside).into()
        };
        Body::page(Page::new(content).title("Player"))
    }
}

fn keyed_bounds<M>(
    root: &crate::tree::Node<M>,
    name: &'static str,
) -> Option<(f32, f32, f32, f32)> {
    fn find_key<M>(node: &crate::tree::Node<M>, key: Key) -> Option<&crate::tree::Node<M>> {
        if node.key == Some(key) {
            return Some(node);
        }
        node.children
            .iter()
            .filter(|child| node.shown.shows(child))
            .find_map(|child| find_key(child, key))
    }
    let id = find_key(root, Key::of(name)).and_then(crate::input::id_of)?;
    let (node, frame) = crate::input::find(root, id, crate::input::Frame::SURFACE)?;
    Some((frame.x, frame.y, node.place.width, node.place.height))
}

fn spin_loop(event_loop: &mut meridian_loop::Loop, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        event_loop
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turns");
    }
}

#[test]
fn controls_stay_visible_when_paused_loading_ended_or_errored() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    for (label, playing, ended, buffering, error, expected_button) in [
        ("paused", false, false, false, None, "Play"),
        ("buffering", true, false, true, None, "Pause"),
        ("ended", false, true, false, None, "Replay"),
        (
            "errored",
            false,
            false,
            false,
            Some("decode failed"),
            "Play",
        ),
    ] {
        set_playback(&player, playing, ended, buffering, error);
        spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
        assert!(
            driver.shows(expected_button),
            "{label}: controls must stay visible"
        );
        assert!(
            player.0.controls.borrow().timer.is_none(),
            "{label}: idle hide timer must not stay armed"
        );
    }
    // Even if playing stays true alongside an error, auto-hide stays disabled.
    player.0.shared.set_error("stream error".to_owned());
    player.0.shared.playing.store(true, Ordering::Release);
    player.0.shared.signal();
    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(driver.shows("Pause"));
    assert!(player.0.controls.borrow().timer.is_none());
}

#[test]
fn controls_auto_hide_while_playing_and_reappear_on_key_or_pause() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    assert!(driver.shows("Pause"), "controls start visible when playing");

    driver.run_until("controls auto-hide after idle", |app| !app.shows("Pause"));
    assert!(
        player.0.controls.borrow().timer.is_none(),
        "hide timer must be cleared once hidden"
    );

    driver.shortcut("Right");
    assert!(
        driver.shows("Pause"),
        "keyboard shortcut must immediately reveal controls"
    );
    driver.run_until("controls hide again after key idle", |app| {
        !app.shows("Pause")
    });

    player.pause();
    set_playback(&player, false, false, false, None);
    driver.settle();
    assert!(
        driver.shows("Play"),
        "pausing must immediately restore controls"
    );
    assert!(player.0.controls.borrow().timer.is_none());
}

#[test]
fn controls_stay_visible_while_focused_or_scrubbing() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    driver.focus("Pause");
    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(
        driver.shows("Pause"),
        "controls must stay visible while a control has keyboard focus"
    );

    driver.focus("Outside");
    driver.run_until("controls hide after focus leaves", |app| {
        !app.shows("Pause")
    });

    player.scrub(Duration::from_secs(10));
    driver.settle();
    assert!(driver.shows("Pause"), "scrubbing must show controls");
    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(
        driver.shows("Pause"),
        "controls must stay visible while scrubbing"
    );

    player.seek(Duration::from_secs(10));
    driver.run_until("controls hide after seek finishes", |app| {
        !app.shows("Pause")
    });
}

fn build_stage_player(player: &VideoPlayer, style: &Style) -> crate::tree::Node<&'static str> {
    let view: View<&'static str> = crate::overlay![
        crate::empty().expand().on_press("stage"),
        video_player(player, |_| "video"),
    ]
    .expand()
    .into();
    crate::draw::drawn(view.styled_in(style), 640.0, 360.0)
}

fn send_input<M: Clone + 'static>(
    fingers: &mut Fingers,
    root: &mut crate::tree::Node<M>,
    input: &crate::seat::Input,
) -> Vec<M> {
    let now = Instant::now();
    let mut told = Vec::new();
    fingers.take(root, input, now, now, &mut told, &mut Vec::new());
    told
}

#[test]
fn controls_stay_visible_while_hovered_and_pass_clicks_when_hidden() {
    let mut event_loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let player = test_player();
    set_playback(&player, true, false, false, None);

    let mut root = build_stage_player(&player, &style);
    let (cx, cy, cw, ch) = keyed_bounds(&root, "video-controls").expect("controls visible");
    let controls_pt = (cx + cw / 2.0, cy + ch / 2.0);
    let mut fingers = Fingers::default();

    send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Moved {
            by: Finger::Pointer,
            x: controls_pt.0,
            y: controls_pt.1,
        },
    );
    spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
    assert!(
        !player.0.controls.borrow().hidden,
        "controls must stay visible while pointer hovers controls bar"
    );

    send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Moved {
            by: Finger::Pointer,
            x: 100.0,
            y: 100.0,
        },
    );
    spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
    assert!(
        player.0.controls.borrow().hidden,
        "controls must auto-hide after pointer leaves controls bar"
    );

    root = build_stage_player(&player, &style);
    assert!(
        keyed_bounds(&root, "video-controls").is_none(),
        "hidden controls must not remain in hit-test tree"
    );
    let mut told = send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Down {
            by: Finger::Pointer,
            x: controls_pt.0,
            y: controls_pt.1,
            keys: Modifiers::default(),
        },
    );
    told.extend(send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Up {
            by: Finger::Pointer,
        },
    ));
    assert_eq!(
        told,
        vec!["stage"],
        "hidden controls must not intercept clicks meant for the stage"
    );
    assert!(
        !player.0.controls.borrow().hidden,
        "clicking while hidden must re-reveal controls"
    );
}

#[test]
fn controls_reappear_on_pointer_move_and_touch_tap() {
    let mut event_loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let player = test_player();
    set_playback(&player, true, false, false, None);

    let _initial = build_stage_player(&player, &style);
    spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
    assert!(player.0.controls.borrow().hidden);

    let mut fingers = Fingers::default();
    let mut root = build_stage_player(&player, &style);
    send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Moved {
            by: Finger::Pointer,
            x: 110.0,
            y: 100.0,
        },
    );
    assert!(
        !player.0.controls.borrow().hidden,
        "pointer movement must immediately re-reveal controls"
    );

    spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
    assert!(player.0.controls.borrow().hidden);
    root = build_stage_player(&player, &style);
    send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Down {
            by: Finger::Touch(1),
            x: 100.0,
            y: 100.0,
            keys: Modifiers::default(),
        },
    );
    assert!(
        !player.0.controls.borrow().hidden,
        "touch tap must immediately re-reveal controls"
    );
}

#[test]
fn unmounting_video_player_cancels_hide_timer() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    assert!(
        player.0.controls.borrow().timer.is_some(),
        "hide timer must be armed while playing"
    );

    driver.send(AutoHideMsg::SetMounted(false));
    assert!(
        player.0.controls.borrow().timer.is_none(),
        "unmounting video_player must immediately cancel the hide timer"
    );
}

#[test]
fn controls_auto_hide_when_video_player_is_sole_page_child() {
    struct SoloPlayerApp {
        player: VideoPlayer,
    }

    impl App for SoloPlayerApp {
        type Message = AutoHideMsg;

        fn update(&mut self, message: AutoHideMsg) {
            if let AutoHideMsg::Video(event) = message {
                self.player.apply(event);
            }
        }

        fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<AutoHideMsg>> {
            vec![self.player.updates().map(|_| AutoHideMsg::State)]
        }

        fn body(&self, _cx: &Context) -> Body<AutoHideMsg> {
            Body::page(
                Page::new(video_player(&self.player, AutoHideMsg::Video).expand()).title("Solo"),
            )
        }
    }

    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| SoloPlayerApp { player: tracked });

    set_playback(&player, true, false, false, None);
    driver.settle();
    assert!(driver.shows("Pause"), "controls start visible when playing");
    let start = Instant::now();
    let mut tick_ms = 10_u64;
    while start.elapsed() < SHORT_HIDE_DELAY * 6 {
        player.0.shared.set_position(Duration::from_millis(tick_ms));
        player.0.shared.signal();
        tick_ms += 10;
        driver.settle();
        if !driver.shows("Pause") {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let controls = player.0.controls.borrow();
    assert!(
        !driver.shows("Pause"),
        "controls must auto-hide during continuous position ticks: hidden={} hovered={} focused={} scrubbing={} timer={}",
        controls.hidden,
        controls.hovered,
        controls.focused,
        controls.scrubbing,
        controls.timer.is_some()
    );
}

#[test]
fn video_player_opens_plays_and_seeks_avi_via_libavformat_fallback() {
    if !meridian_media::avformat::available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let avi = dir.path().join("clip.avi");
    if !fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.6:size=64x48:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.6",
            "-c:v",
            "mpeg4",
            "-c:a",
            "mp2",
        ],
        &avi,
    ) {
        return;
    }
    assert!(
        MediaIndex::open(&avi).is_err(),
        "AVI must enter fallback path"
    );

    let mut event_loop = meridian_loop::Loop::new().expect("loop");
    let sink = FrameSink::headless();
    let player = VideoPlayer::open(&avi, sink.clone()).expect("open AVI player");

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && sink.size().is_none() {
        event_loop
            .turn(Some(Duration::from_millis(10)))
            .expect("loop turns");
    }
    let state = player.state();
    assert_eq!(state.error, None);
    assert_eq!(sink.size(), Some((64, 48)));
    assert_eq!(state.coded_size, (64, 48));
    assert_eq!(state.audio_tracks.len(), 1);
    assert_eq!(state.audio_tracks[0].codec, "MP2");

    player.seek(Duration::from_millis(300));
    player.set_rate(1.5);
    player.set_volume(0.5);
    player.set_muted(true);
    player.play();
    spin_loop(&mut event_loop, Duration::from_millis(120));
    player.pause();
    spin_loop(&mut event_loop, Duration::from_millis(40));

    let final_state = player.state();
    assert_eq!(final_state.error, None);
    assert!(!final_state.playing);
    assert!((final_state.rate - 1.5).abs() < 1e-6);
    assert!((final_state.volume - 0.5).abs() < 1e-6);
    assert!(final_state.muted);
}

#[test]
fn right_arrow_seek_advances_unknown_duration_stream_and_clamps_known_duration() {
    struct SeekApp {
        player: VideoPlayer,
        events: Vec<VideoEvent>,
    }

    impl App for SeekApp {
        type Message = AutoHideMsg;

        fn update(&mut self, message: AutoHideMsg) {
            if let AutoHideMsg::Video(event) = message {
                self.events.push(event);
                self.player.apply(event);
            }
        }

        fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<AutoHideMsg>> {
            vec![self.player.updates().map(|_| AutoHideMsg::State)]
        }

        fn body(&self, _cx: &Context) -> Body<AutoHideMsg> {
            Body::page(
                Page::new(video_player(&self.player, AutoHideMsg::Video).expand()).title("Seek"),
            )
        }
    }

    let player = test_player();
    player.0.shared.duration_ms.store(0, Ordering::Release);
    player.0.shared.set_position(Duration::from_secs(12));
    player.0.shared.signal();

    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| SeekApp {
        player: tracked,
        events: Vec::new(),
    });

    driver.shortcut("Right");
    let expected_live = Duration::from_secs(12) + KEYBOARD_SEEK_STEP;
    assert_eq!(
        driver.with(|app| app.events.last().copied()),
        Some(VideoEvent::Seek(expected_live)),
        "Right arrow on unknown-duration stream must advance by KEYBOARD_SEEK_STEP"
    );
    assert_eq!(player.state().position, expected_live);

    player.0.shared.duration_ms.store(20_000, Ordering::Release);
    player.0.shared.signal();
    driver.settle();

    driver.shortcut("Right");
    assert_eq!(
        driver.with(|app| app.events.last().copied()),
        Some(VideoEvent::Seek(Duration::from_secs(20))),
        "Right arrow on known-duration stream must clamp to duration"
    );
    assert_eq!(player.state().position, Duration::from_secs(20));
}

#[test]
fn external_controls_hold_and_note_activity_control_auto_hide() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();

    player.hold_controls(true);
    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(
        driver.shows("Pause") && player.controls_visible(),
        "hold_controls(true) must keep controls visible past auto-hide delay"
    );
    assert!(player.0.controls.borrow().timer.is_none());

    driver.send(AutoHideMsg::SetMounted(false));
    driver.send(AutoHideMsg::SetMounted(true));
    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(
        driver.shows("Pause") && player.controls_visible(),
        "unmounting video_player must not clear an external controls hold"
    );

    player.hold_controls(false);
    driver.run_until("controls auto-hide after releasing hold", |app| {
        !app.shows("Pause")
    });
    assert!(!player.controls_visible());

    player.note_controls_activity();
    driver.settle();
    assert!(
        driver.shows("Pause") && player.controls_visible(),
        "note_controls_activity must reveal hidden controls"
    );
    assert!(
        player.0.controls.borrow().timer.is_some(),
        "note_controls_activity must re-arm the hide timer while playing"
    );
    driver.run_until("controls auto-hide after activity timer expires", |app| {
        !app.shows("Pause")
    });
    assert!(!player.controls_visible());
}

#[test]
fn video_stage_remains_accessible_and_reveals_controls_when_chrome_auto_hides() {
    use accesskit::{Action, Role as Kind};

    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    driver.run_until("controls auto-hide after idle", |app| !app.shows("Pause"));
    assert!(!player.controls_visible());
    assert!(
        driver.shows("Test"),
        "video stage must stay in the accessibility tree after controls auto-hide"
    );

    let style = Style::new(Choices::default());
    let root = crate::draw::drawn(
        video_player(&player, |_| ()).expand().styled_in(&style),
        640.0,
        360.0,
    );
    let update = crate::access::tree(&root, (crate::access::Role::Window, "Player"), None, &[]);
    let stage = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Kind::Image && node.label() == Some("Test"))
        .map(|(_, node)| node)
        .expect("video stage must expose an accessible Image node when controls are hidden");
    assert!(
        stage.supports_action(Action::Click),
        "video stage must expose Click action to reveal hidden controls"
    );

    driver.press_as(crate::access::Role::Image, "Test");
    assert!(
        player.controls_visible(),
        "activating the video stage via AT-SPI must call note_controls_activity"
    );
    assert!(
        driver.shows("Pause"),
        "controls must reappear after activating the video stage via AT-SPI"
    );
}

#[test]
fn video_stage_uses_fallback_name_when_media_name_is_empty() {
    use accesskit::{Action, Role as Kind};

    let player = test_player_named("");
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    driver.run_until("controls auto-hide after idle", |app| !app.shows("Pause"));
    assert!(!player.controls_visible());

    let style = Style::new(Choices::default());
    let root = crate::draw::drawn(
        video_player(&player, |_| ()).expand().styled_in(&style),
        640.0,
        360.0,
    );
    let update = crate::access::tree(&root, (crate::access::Role::Window, "Player"), None, &[]);
    let stage = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Kind::Image && node.label() == Some("Video"))
        .map(|(_, node)| node)
        .expect("unnamed video stage must fall back to a non-empty Video label");
    assert!(stage.supports_action(Action::Click));

    driver.press_as(crate::access::Role::Image, "Video");
    assert!(player.controls_visible());
    assert!(driver.shows("Pause"));
}

#[test]
fn touch_stage_tap_reveals_center_play_without_pausing_and_second_stage_tap_hides() {
    let mut event_loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let player = test_player();
    set_playback(&player, true, false, false, None);

    let build = |player: &VideoPlayer| {
        let view: View<VideoEvent> = video_player(player, |event| event).expand();
        crate::draw::drawn(view.styled_in(&style), 640.0, 360.0)
    };

    let _initial = build(&player);
    spin_loop(&mut event_loop, SHORT_HIDE_DELAY * 3);
    assert!(player.0.controls.borrow().hidden);

    // First tap on stage while hidden reveals controls and center play/pause without pausing.
    let mut fingers = Fingers::default();
    let mut root = build(&player);
    let mut told = send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Down {
            by: Finger::Touch(1),
            x: 80.0,
            y: 80.0,
            keys: Modifiers::default(),
        },
    );
    told.extend(send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Up {
            by: Finger::Touch(1),
        },
    ));
    assert!(
        told.is_empty(),
        "first touch tap revealing controls must not emit TogglePlay: {told:?}"
    );
    assert!(!player.0.controls.borrow().hidden);
    assert!(player.0.controls.borrow().touch_overlay);

    // Rebuilding exposes a touch-sized centered play/pause button alongside the bottom bar.
    root = build(&player);
    assert!(keyed_bounds(&root, "video-controls").is_some());
    let (cx, cy, cw, ch) =
        keyed_bounds(&root, "video-center-play").expect("centered touch play/pause button");
    assert!(
        cw >= 44.0 && ch >= 44.0,
        "centered play/pause button must be touch-sized, got {cw}x{ch}"
    );

    // Tapping the centered play/pause button emits TogglePlay and keeps controls visible.
    let mut center_told = send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Down {
            by: Finger::Touch(2),
            x: cx + cw / 2.0,
            y: cy + ch / 2.0,
            keys: Modifiers::default(),
        },
    );
    center_told.extend(send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Up {
            by: Finger::Touch(2),
        },
    ));
    assert_eq!(center_told, vec![VideoEvent::TogglePlay]);
    assert!(!player.0.controls.borrow().hidden);

    // Tapping the stage outside controls while visible hides controls immediately.
    let mut hide_told = send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Down {
            by: Finger::Touch(3),
            x: 80.0,
            y: 80.0,
            keys: Modifiers::default(),
        },
    );
    hide_told.extend(send_input(
        &mut fingers,
        &mut root,
        &crate::seat::Input::Up {
            by: Finger::Touch(3),
        },
    ));
    assert_eq!(hide_told, []);
    assert!(
        player.0.controls.borrow().hidden,
        "tapping stage outside controls while visible must hide controls"
    );
    assert!(!player.0.controls.borrow().touch_overlay);
}

#[test]
fn open_transport_popover_holds_controls_visible_without_pointer_hover() {
    let player = test_player();
    let tracked = player.clone();
    let mut driver = AppDriver::new(move |_| AutoHideApp {
        player: tracked,
        mounted: true,
    });

    set_playback(&player, true, false, false, None);
    driver.settle();
    assert!(driver.shows("Playback Speed"));

    driver.press("Playback Speed");
    assert!(driver.shows("1.5x"));
    assert_eq!(player.0.controls.borrow().open_popovers, 1);

    spin_driver(&mut driver, SHORT_HIDE_DELAY * 3);
    assert!(
        driver.shows("1.5x") && player.controls_visible(),
        "open transport popover must hold controls visible past auto-hide delay without hover"
    );

    driver.press("1.5x");
    assert_eq!(player.0.controls.borrow().open_popovers, 0);
    assert!((player.state().rate - 1.5).abs() < 1e-6);

    driver.run_until("controls auto-hide after popover closes", |app| {
        !app.shows("Playback Speed")
    });
    assert!(!player.controls_visible());
}
