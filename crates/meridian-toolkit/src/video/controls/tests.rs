use std::time::Instant;

use meridian_canvas::Transform;
use meridian_style::{Choices, Style};

use super::*;
use crate::{Widget, access::Role, empty, input::Fingers, lightbox};

fn base_state(has_audio: bool) -> VideoState {
    VideoState {
        playing: false,
        ended: false,
        buffering: false,
        buffered: Duration::ZERO,
        muted: false,
        volume: 1.0,
        rate: 1.0,
        has_audio,
        position: Duration::ZERO,
        duration: Duration::from_secs(4),
        coded_size: (640, 360),
        transform: Transform::Normal,
        audio_tracks: Vec::new(),
        active_audio_track: None,
        subtitle_tracks: Vec::new(),
        active_subtitle_track: None,
        subtitle_lines: Vec::new(),
        qualities: Vec::new(),
        active_quality: None,
        error: None,
    }
}

fn keyed_node<M>(
    node: &crate::tree::Node<M>,
    key: crate::view::Key,
) -> Option<&crate::tree::Node<M>> {
    if node.key == Some(key) {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| keyed_node(child, key))
}

fn bounds_of<M>(root: &crate::tree::Node<M>, name: &'static str) -> (f32, f32, f32, f32) {
    let id = keyed_node(root, crate::view::Key::of(name))
        .and_then(crate::input::id_of)
        .expect("keyed node");
    let (node, frame) =
        crate::input::find(root, id, crate::input::Frame::SURFACE).expect("framed node");
    (frame.x, frame.y, node.place.width, node.place.height)
}

fn click_node<M: Clone + 'static>(
    fingers: &mut Fingers,
    root: &mut crate::tree::Node<M>,
    (x, y): (f32, f32),
) -> Vec<M> {
    let now = Instant::now();
    let mut told = Vec::new();
    for input in [
        crate::seat::Input::Down {
            by: crate::Finger::Pointer,
            x,
            y,
            keys: crate::view::Modifiers::default(),
        },
        crate::seat::Input::Up {
            by: crate::Finger::Pointer,
        },
    ] {
        fingers.take(root, &input, now, now, &mut told, &mut Vec::new());
    }
    told
}

#[test]
fn format_time_and_rate_strings() {
    assert_eq!(format_time(Duration::from_secs(0)), "0:00");
    assert_eq!(format_time(Duration::from_secs(65)), "1:05");
    assert_eq!(format_time(Duration::from_secs(3661)), "1:01:01");
    assert_eq!(format_rate(0.5), "0.5x");
    assert_eq!(format_rate(0.75), "0.75x");
    assert_eq!(format_rate(1.0), "1x");
    assert_eq!(format_rate(1.5), "1.5x");
    assert_eq!(format_rate(2.0), "2x");
}

#[test]
fn video_controls_pad_trailing_control_and_absorb_presses_in_lightbox() {
    #[derive(Debug, Clone, PartialEq)]
    enum Msg {
        Close,
        Video(VideoEvent),
    }

    let style = Style::new(Choices::default());
    for has_audio in [false, true] {
        let state = base_state(has_audio);
        let controls = controls_view(&state, Msg::Video)
            .clamp(440.0, 440.0)
            .align(Align::Fill, Align::End)
            .margin(Insets::xy(16.0, 16.0))
            .key("controls");
        let view: View<Msg> = lightbox(
            empty()
                .min_size(120.0, 80.0)
                .align(Align::Center, Align::Center),
            Msg::Close,
        )
        .bottom(controls)
        .into();
        let mut root = crate::draw::drawn(view.styled_in(&style), 600.0, 400.0);

        let (pill_x, _, pill_w, _) = bounds_of(&root, "controls");
        let (play_x, play_y, play_w, play_h) = bounds_of(&root, "play");
        let (end_x, end_y, end_w, end_h) = bounds_of(&root, "speed");
        let left_inset = play_x - pill_x;
        let right_inset = (pill_x + pill_w) - (end_x + end_w);
        assert!(
            left_inset >= 11.5 && (left_inset - right_inset).abs() < 0.5,
            "has_audio={has_audio}: expected symmetric controls pill padding >= 12px, got left={left_inset} right={right_inset}"
        );

        let mut fingers = Fingers::default();
        let (dur_x, dur_y, dur_w, dur_h) = bounds_of(&root, "duration");
        assert_eq!(
            click_node(
                &mut fingers,
                &mut root,
                (dur_x + dur_w / 2.0, dur_y + dur_h / 2.0)
            ),
            []
        );
        assert_eq!(
            click_node(&mut fingers, &mut root, (pill_x + 4.0, end_y + end_h / 2.0)),
            []
        );
        assert_eq!(
            click_node(
                &mut fingers,
                &mut root,
                (play_x + play_w / 2.0, play_y + play_h / 2.0)
            ),
            [Msg::Video(VideoEvent::TogglePlay)]
        );
        assert_eq!(
            click_node(&mut fingers, &mut root, (20.0, dur_y + dur_h / 2.0)),
            [Msg::Close]
        );
    }
}

#[test]
fn video_controls_seek_bar_has_usable_min_width_without_360px_overflow() {
    fn find_slider<M>(node: &crate::tree::Node<M>, left: f32) -> Option<(f32, f32)> {
        let x = left + node.place.x;
        if node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.role)
            == Some(Role::Slider)
        {
            return Some((x, node.place.width));
        }
        node.children
            .iter()
            .filter(|child| node.shown.shows(child))
            .find_map(|child| find_slider(child, x))
    }

    let style = Style::new(Choices::default());
    let mut state = base_state(true);
    state.position = Duration::from_secs(65);
    state.duration = Duration::from_secs(5025);

    let natural_root = crate::draw::drawn(
        controls_view(&state, |ev| ev)
            .align(Align::Center, Align::End)
            .styled_in(&style),
        800.0,
        400.0,
    );
    let (_, seek_w) = find_slider(&natural_root, 0.0).expect("seek slider");
    assert!(
        seek_w >= 100.0,
        "seek_bar must keep a usable minimum width in natural-width containers, got {seek_w}"
    );

    let narrow_root = crate::draw::drawn(
        controls_view(&state, |ev| ev)
            .align(Align::Fill, Align::End)
            .key("controls")
            .styled_in(&style),
        360.0,
        400.0,
    );
    let (speed_x, _, speed_w, _) = bounds_of(&narrow_root, "speed");
    assert!(
        speed_x + speed_w <= 360.5,
        "video controls must not overflow 360 px width: speed right edge = {}",
        speed_x + speed_w
    );
}

#[test]
fn optional_popovers_hide_when_single_or_empty_and_appear_when_populated() {
    let style = Style::new(Choices::default());
    let empty_state = base_state(true);
    let root = crate::draw::drawn(
        controls_view(&empty_state, |ev| ev).styled_in(&style),
        800.0,
        400.0,
    );
    assert!(keyed_node(&root, crate::view::Key::of("audio-tracks")).is_none());
    assert!(keyed_node(&root, crate::view::Key::of("subtitle-tracks")).is_none());
    assert!(keyed_node(&root, crate::view::Key::of("quality")).is_none());
    assert!(keyed_node(&root, crate::view::Key::of("buffering")).is_none());
    assert!(keyed_node(&root, crate::view::Key::of("volume")).is_some());

    let mut rich = base_state(true);
    rich.buffering = true;
    rich.audio_tracks = vec![
        AudioTrackInfo {
            index: 0,
            label: "English".to_owned(),
            language: Some("en".to_owned()),
            codec: "AAC".to_owned(),
            channels: 2,
        },
        AudioTrackInfo {
            index: 1,
            label: "Spanish".to_owned(),
            language: Some("es".to_owned()),
            codec: "AAC".to_owned(),
            channels: 2,
        },
    ];
    rich.subtitle_tracks = vec![SubtitleTrackInfo {
        index: 0,
        label: "English".to_owned(),
        language: Some("en".to_owned()),
    }];
    rich.qualities = vec![
        QualityInfo {
            index: 0,
            label: "720p".to_owned(),
            resolution: Some((1280, 720)),
            bandwidth: Some(2_500_000),
        },
        QualityInfo {
            index: 1,
            label: "1080p".to_owned(),
            resolution: Some((1920, 1080)),
            bandwidth: Some(5_000_000),
        },
    ];
    let rich_root = crate::draw::drawn(
        controls_view(&rich, |ev| ev).styled_in(&style),
        800.0,
        400.0,
    );
    assert!(keyed_node(&rich_root, crate::view::Key::of("audio-tracks")).is_some());
    assert!(keyed_node(&rich_root, crate::view::Key::of("subtitle-tracks")).is_some());
    assert!(keyed_node(&rich_root, crate::view::Key::of("quality")).is_some());
    assert!(keyed_node(&rich_root, crate::view::Key::of("buffering")).is_some());
}

fn assert_inline_video_controls_dark_anchored(
    state: &VideoState,
    noop: &Rc<dyn Fn(VideoEvent)>,
    scheme: meridian_style::Scheme,
    base: &Style,
    flipped: &Style,
) {
    use crate::{About, Body, Page, app_window::AppWindow, surface::WindowOptions, view::Key};
    use meridian_canvas::Contrast;
    use meridian_style::{DARK_GLASS_INK, LIGHT_GLASS_INK, Scheme, Tier};

    let expected_scheme = if scheme == Scheme::Dark {
        Contrast::Dark
    } else {
        Contrast::Light
    };
    let noop_win: Rc<dyn Fn(crate::app_window::AppWindowMessage)> = Rc::new(|_| {});
    let win = AppWindow::on_run(None, About::default(), &noop_win);
    let page_content = crate::overlay![
        center_play_button(state, noop),
        controls_view(state, |_| ())
            .align(Align::Center, Align::End)
            .margin(Insets::all(16.0))
            .key("video-controls"),
    ]
    .expand();
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::page(Page::new(page_content).title("Timeline")),
        noop_win,
        Rc::new(|| {}),
        1.0,
    );
    let root = crate::draw::drawn_in_style(surface.into_root(), flipped, 800.0, 600.0);

    let title_pill = keyed_node(&root, Key::of("title")).expect("title pill");
    assert_eq!(
        title_pill.look.glass.expect("title glass").contrast,
        expected_scheme
    );
    assert_eq!(
        title_pill.look.foreground,
        Some(base.app_glass_surface(Tier::Bar).foreground.into())
    );
    for name in ["video-controls", "video-center-play"] {
        let node = keyed_node(&root, Key::of(name)).expect(name);
        let glass = node.look.glass.expect("video glass");
        assert_eq!(glass.frost, 3);
        assert_eq!(glass.contrast, Contrast::Dark);
        assert_eq!(node.look.foreground, Some(DARK_GLASS_INK.into()));
    }
    assert_eq!(crate::app::active_glass_bounds(&root, (800, 600)), None);

    let speed_btn = keyed_node(&root, Key::of("speed")).expect("speed button");
    let build_speed_menu = &speed_btn
        .handlers
        .get()
        .and_then(|h| h.lazy_popover.as_ref())
        .expect("speed lazy popover")
        .build;
    let menu_root = crate::draw::drawn(build_speed_menu(None), 300.0, 300.0);
    let expected_menu_ink = if scheme == Scheme::Light {
        LIGHT_GLASS_INK
    } else {
        DARK_GLASS_INK
    };
    assert_eq!(
        menu_root.look.glass.expect("speed menu glass").contrast,
        Contrast::None
    );
    assert_eq!(menu_root.look.foreground, Some(expected_menu_ink.into()));
}

fn assert_lightbox_video_controls_dark(
    state: &VideoState,
    noop: &Rc<dyn Fn(VideoEvent)>,
    scheme: meridian_style::Scheme,
    flipped: &Style,
) {
    use meridian_canvas::Contrast;
    use meridian_style::{DARK_GLASS_INK, LIGHT_GLASS_INK, Scheme};

    let lb: View<()> = lightbox(
        crate::overlay![center_play_button(state, noop)].expand(),
        (),
    )
    .bottom(
        controls_view(state, |_| ())
            .align(Align::Center, Align::End)
            .margin(Insets::all(16.0))
            .key("lb-video-controls"),
    )
    .into();
    let lb_root = crate::draw::drawn_in_style(lb, flipped, 800.0, 600.0);
    for name in ["lb-video-controls", "video-center-play"] {
        let node = keyed_node(&lb_root, crate::view::Key::of(name)).expect(name);
        let glass = node.look.glass.expect("lightbox video glass");
        assert_eq!(glass.frost, 3);
        assert_eq!(glass.contrast, Contrast::Dark);
        assert_eq!(node.look.foreground, Some(DARK_GLASS_INK.into()));
    }
    assert_eq!(crate::app::active_glass_bounds(&lb_root, (800, 600)), None);

    let speed_btn = keyed_node(&lb_root, crate::view::Key::of("speed")).expect("speed button");
    let build_speed_menu = &speed_btn
        .handlers
        .get()
        .and_then(|h| h.lazy_popover.as_ref())
        .expect("speed lazy popover")
        .build;
    let menu_root = crate::draw::drawn(build_speed_menu(None), 300.0, 300.0);
    let expected_menu_ink = if scheme == Scheme::Light {
        LIGHT_GLASS_INK
    } else {
        DARK_GLASS_INK
    };
    assert_eq!(
        menu_root.look.glass.expect("speed menu glass").contrast,
        Contrast::None
    );
    assert_eq!(menu_root.look.foreground, Some(expected_menu_ink.into()));
}

#[test]
fn video_controls_lock_to_dark_crystal_everywhere_while_menus_follow_scheme() {
    use meridian_style::Scheme;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let state = base_state(true);
    let noop: Rc<dyn Fn(VideoEvent)> = Rc::new(|_| ());

    for scheme in [Scheme::Light, Scheme::Dark] {
        let base = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });
        let flipped = base.for_glass_polarity(!base.glass_dark_ink());
        assert_inline_video_controls_dark_anchored(&state, &noop, scheme, &base, &flipped);
        assert_lightbox_video_controls_dark(&state, &noop, scheme, &flipped);
    }
}
