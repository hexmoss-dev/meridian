use std::time::{Duration, Instant};

use super::{
    drag::{Answer, Press, Thrown},
    input::close_button,
    strip::workspace_stamp,
    *,
};

#[test]
fn reopening_mid_close_preserves_closing_velocity_and_fast_flicks_do_not_overshoot() {
    let now = Instant::now();
    let spring = Spring::SMOOTH;
    // Reopening while closing preserves negative closing velocity cleanly.
    let closing = Animated::at(1.0).toward(0.0, spring, now);
    let mid = now + Duration::from_millis(60);
    let mid_pos = closing.value(mid);
    let mid_vel = closing.velocity(mid);
    assert!(mid_vel < -1.0, "expected closing velocity, got {mid_vel}");
    let reopened = overview_reopen_shown(mid_pos, mid_vel, false, spring, mid);
    assert!(
        (reopened.velocity(mid) - mid_vel).abs() < 1e-6,
        "reopen must preserve closing velocity: got {} vs {mid_vel}",
        reopened.velocity(mid)
    );
    assert!(reopened.value(mid + Duration::from_secs(2)) >= 1.0 - 1e-6);

    // Fast opening and closing gesture flicks land within [0.0, 1.0].
    let opening = Animated::landing(0.5, 30.0, 1.0, spring, now);
    let closing_flick = Animated::landing(0.5, -30.0, 0.0, spring, now);
    for step in 0..200 {
        let t = now + Duration::from_millis(step * 5);
        assert!(
            opening.value(t) <= 1.0 + 1e-9,
            "opening flick overshot 1.0: {}",
            opening.value(t)
        );
        assert!(
            closing_flick.value(t) >= -1e-9,
            "closing flick undershot 0.0: {}",
            closing_flick.value(t)
        );
    }
}

#[test]
fn backdrop_and_highlight_follow_dark_and_light_theme() {
    let bits = |rgba: [f32; 4]| rgba.map(f32::to_bits);
    assert_eq!(bits(backdrop_color(true)), bits(DIM_COLOR));
    assert_eq!(bits(backdrop_color(false)), bits(LIGHT_DIM_COLOR));

    // Light frosted scrim stays translucent and bright (premultiplied rgb <= alpha).
    let light_scrim = backdrop_color(false);
    assert!(light_scrim[3] > 0.25 && light_scrim[3] < 0.5);
    assert!(light_scrim[0] > 0.25 && light_scrim[2] <= light_scrim[3]);

    assert_eq!(bits(highlight_color(true)), bits(HIGHLIGHT_COLOR));
    assert_eq!(bits(highlight_color(false)), bits(LIGHT_HIGHLIGHT_COLOR));
}

#[test]
fn overview_colors_stay_dark_when_shell_dark_is_enabled_in_light_mode() {
    use crate::settings::{Desktop, Look};
    let bits = |rgba: [f32; 4]| rgba.map(f32::to_bits);

    let light = Look {
        dark: false,
        shell_dark: false,
        ..Look::default()
    };
    let light_shell_dark = Shell::new(Desktop {
        glass: false,
        look: Look {
            dark: false,
            shell_dark: true,
            ..Look::default()
        },
        ..Desktop::default()
    });
    let light_shell_dark_glass = Shell::new(Desktop {
        glass: true,
        look: Look {
            dark: false,
            shell_dark: true,
            ..Look::default()
        },
        ..Desktop::default()
    });
    let dark = Look {
        dark: true,
        shell_dark: false,
        ..Look::default()
    };

    assert_eq!(
        bits(backdrop_color(light.shell_is_dark())),
        bits(LIGHT_DIM_COLOR)
    );
    assert_eq!(
        bits(highlight_color(light.shell_is_dark())),
        bits(LIGHT_HIGHLIGHT_COLOR)
    );

    assert_eq!(
        bits(backdrop_color(
            light_shell_dark.desktop.look.shell_is_dark(),
        )),
        bits(DIM_COLOR)
    );
    assert_eq!(
        bits(highlight_color(
            light_shell_dark.desktop.look.shell_is_dark()
        )),
        bits(HIGHLIGHT_COLOR)
    );

    assert_eq!(
        bits(backdrop_color(
            light_shell_dark_glass.desktop.look.shell_is_dark(),
        )),
        bits(DIM_COLOR)
    );
    assert_eq!(
        bits(highlight_color(
            light_shell_dark_glass.desktop.look.shell_is_dark()
        )),
        bits(HIGHLIGHT_COLOR)
    );

    assert_eq!(bits(backdrop_color(dark.shell_is_dark())), bits(DIM_COLOR));
    assert_eq!(
        bits(highlight_color(dark.shell_is_dark())),
        bits(HIGHLIGHT_COLOR)
    );
}

#[test]
fn thrown_card_snaps_slide_under_reduced_motion_while_fading_prompt() {
    let start = Instant::now();
    let mut thrown = Thrown::new(
        crate::workspaces::SCRATCHPAD,
        (120.0, 500.0),
        (Some(400.0), true),
        (f64::INFINITY, 1.0),
        start,
    );
    assert!(thrown.down.done(start));
    assert_eq!(thrown.down.value(start), 400.0);
    assert!(!thrown.asked.done(start));

    let mid = start + Duration::from_millis(80);
    assert!(thrown.asked.value(mid) > 0.1 && thrown.asked.value(mid) < 1.0);
    thrown.answer(Answer::Keep, (f64::INFINITY, 1.0), mid);
    assert!(thrown.down.done(mid));
    assert_eq!(thrown.down.value(mid), 0.0);
    assert!(!thrown.asked.done(mid));
}

#[test]
fn glass_close_button_lifts_on_hover_and_highlight_tokens_adapt_to_scheme() {
    let frame = Rectangle::new((100.0, 80.0).into(), (400.0, 260.0).into());
    let rest = close_button_area(frame, false, false);
    let hovered = close_button_area(frame, true, false);
    let pressed = close_button_area(frame, true, true);
    assert_eq!(rest, close_button(frame));
    assert!(hovered.size.w > rest.size.w && hovered.size.h > rest.size.h);
    assert!(pressed.size.w < rest.size.w && pressed.size.h < rest.size.h);
    // All three states stay centered on the window's top-right corner.
    for rect in [rest, hovered, pressed] {
        let cx = rect.loc.x + rect.size.w / 2.0;
        let cy = rect.loc.y + rect.size.h / 2.0;
        assert!((cx - (frame.loc.x + frame.size.w)).abs() < 1e-6);
        assert!((cy - frame.loc.y).abs() < 1e-6);
    }
    let dark_rim = glass_highlight_rim(true);
    let light_rim = glass_highlight_rim(false);
    assert!(dark_rim[0] > 0.6 && dark_rim[3] > 0.7);
    assert!(light_rim[0] < 0.2 && light_rim[3] > 0.3);
    assert_ne!(
        glass_highlight_fill(true).map(f32::to_bits),
        glass_highlight_fill(false).map(f32::to_bits)
    );
}

#[test]
fn workspace_stamp_changes_on_wallpaper_and_look_updates() {
    use std::sync::Arc;

    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        "DP-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (1920, 1080).into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), None, Some(1.0), None);
    let thumbnail = WorkspaceThumbnail {
        output,
        workspace: crate::workspaces::SCRATCHPAD,
        frame: Rectangle::new((0.0, 0.0).into(), (128.0, 72.0).into()),
        texture: None,
        element: Id::new(),
        ring: Id::new(),
        ring_rim: Id::new(),
        mark: Id::new(),
        drawn: None,
    };
    let mut shell = Shell::default();
    let base = workspace_stamp(&shell, &thumbnail, &[], 0);

    shell.wallpaper.look.primary = [0.2, 0.3, 0.4, 1.0];
    let after_color = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(
        after_color, base,
        "wallpaper primary change must bust stamp"
    );

    shell.wallpaper.uri = Some("file:///tmp/light.png".to_owned());
    let after_uri = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(
        after_uri, after_color,
        "wallpaper uri change must bust stamp"
    );

    shell.wallpaper.picture = Some(Arc::new(crate::wallpaper::Picture::new(
        1,
        1,
        vec![255, 255, 255, 255],
    )));
    let after_pic = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(after_pic, after_uri, "decoded picture swap must bust stamp");

    shell.desktop.look.dark = true;
    let after_dark = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(after_dark, after_pic, "dark toggle must bust stamp");

    shell.desktop.look.accent = 0xff0000;
    let after_accent = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(after_accent, after_dark, "accent change must bust stamp");

    shell.desktop.look.corner_scale = 2.0;
    let after_corner = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(
        after_corner, after_accent,
        "corner_scale change must bust stamp"
    );

    shell.desktop.look.simple_corners = true;
    let after_simple = workspace_stamp(&shell, &thumbnail, &[], 0);
    assert_ne!(
        after_simple, after_corner,
        "simple_corners toggle must bust stamp"
    );
}

fn blank_overview() -> Overview {
    let now = Instant::now();
    Overview {
        active: true,
        effect: crate::settings::MotionStyle::DepthPeel,
        direction: Direction::Enter,
        hero: None,
        places: Vec::new(),
        selected: None,
        pressed: None,
        shown: Animated::at(1.0),
        veil: Channel::at(1.0, now),
        title: None,
        title_window: None,
        title_pill: Id::new(),
        title_shadow: Default::default(),
        dim: Id::new(),
        highlight: Id::new(),
        highlight_rim: Id::new(),
        closer: None,
        close_hovered: false,
        stream_closer: None,
        close_button: Id::new(),
        close_icon: Id::new(),
        close_shadow: Default::default(),
        rim: Animated::at(0.0),
        close_rim: Id::new(),
        closing: None,
        thrown: None,
        views: Vec::new(),
        strip: Vec::new(),
        strip_channels: Vec::new(),
        flights: Vec::new(),
        landing: None,
        under_pointer: None,
        hold: None,
        held: None,
        waiting: None,
        riding: None,
        reduced: false,
        laid: true,
        shell_notified: false,
    }
}

fn thumbnail(
    output: Output,
    workspace: WorkspaceId,
    frame: Rectangle<f64, Logical>,
) -> WorkspaceThumbnail {
    WorkspaceThumbnail {
        output,
        workspace,
        frame,
        texture: None,
        element: Id::new(),
        ring: Id::new(),
        ring_rim: Id::new(),
        mark: Id::new(),
        drawn: None,
    }
}

#[test]
fn title_window_hides_while_dragging_and_persists_during_close_fade() {
    let mut overview = Overview {
        selected: Some(WindowId(7)),
        title_window: Some(WindowId(7)),
        ..blank_overview()
    };
    assert_eq!(overview.title_window(), Some(WindowId(7)));

    overview.pressed = Some(Press {
        at: Point::default(),
        window: Some(WindowId(7)),
        from: None,
        dragged: Some(Point::from((40.0, 20.0))),
        closing: None,
        velocity: Point::default(),
        moved: Instant::now(),
        line: None,
        card: None,
        beside: false,
        row: None,
    });
    assert_eq!(
        overview.title_window(),
        None,
        "title pill must hide while dragging a window"
    );

    overview.pressed = None;
    overview.active = false;
    overview.selected = None;
    assert_eq!(
        overview.title_window(),
        Some(WindowId(7)),
        "title pill must remain available to fade out during close"
    );
}

#[test]
fn drop_target_rejects_stream_workspaces_and_stream_card_drags() {
    use crate::{
        outputs::{Mode, PhysicalProperties, Subpixel},
        workspaces::Workspaces,
    };

    let output = Output::new(
        "DP-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: (1000, 600).into(),
            refresh: 60_000,
        }),
        None,
        Some(1.0),
        None,
    );

    let mut workspaces = Workspaces::default();
    let ordinary = workspaces.rows()[0].ids()[0];
    let stream = workspaces.add_stream("").unwrap();
    let card = Rectangle::new((150.0, 120.0).into(), (700.0, 420.0).into());
    let now = Instant::now();

    let mut overview = Overview {
        pressed: Some(Press {
            at: Point::from((200.0, 200.0)),
            window: Some(WindowId(1)),
            from: Some((ordinary, card)),
            dragged: Some(Point::from((400.0, 50.0))),
            closing: None,
            velocity: Point::default(),
            moved: now,
            line: None,
            card: None,
            beside: false,
            row: None,
        }),
        views: vec![View::new(
            output.clone(),
            vec![ordinary, stream],
            1,
            ordinary,
            card,
            card,
        )],
        strip: vec![
            thumbnail(
                output.clone(),
                ordinary,
                Rectangle::new((350.0, 20.0).into(), (100.0, 60.0).into()),
            ),
            thumbnail(
                output,
                stream,
                Rectangle::new((500.0, 20.0).into(), (100.0, 60.0).into()),
            ),
        ],
        ..blank_overview()
    };

    assert_eq!(
        overview.drop_target(Point::from((400.0, 50.0)), now),
        Some(ordinary)
    );
    assert_eq!(overview.drop_target(Point::from((550.0, 50.0)), now), None);

    overview.pressed.as_mut().unwrap().card = Some(stream);
    assert_eq!(overview.drop_target(Point::from((400.0, 50.0)), now), None);
}

fn test_output_1920() -> Output {
    use crate::outputs::{Mode, PhysicalProperties, Subpixel};

    let output = Output::new(
        "DP-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        }),
        None,
        Some(1.0),
        None,
    );
    output
}

fn staged_overview(effect: MotionStyle, now: Instant) -> (Overview, [Pose; 3]) {
    let output = test_output_1920();
    let mut workspaces = crate::workspaces::Workspaces::default();
    let ws1 = workspaces.rows()[0].ids()[0];
    let ws2 = workspaces.add_stream("").unwrap();
    let stage = Rectangle::new((0.0, 32.0).into(), (1920.0, 1048.0).into());
    let desktop_frames = [
        Rectangle::new((160.0, 140.0).into(), (900.0, 620.0).into()),
        Rectangle::new((760.0, 180.0).into(), (920.0, 640.0).into()),
        Rectangle::new((420.0, 220.0).into(), (960.0, 660.0).into()),
    ];
    let spread_frames = [
        Rectangle::new((120, 240).into(), (500, 340).into()),
        Rectangle::new((1300, 240).into(), (500, 340).into()),
        Rectangle::new((700, 220).into(), (520, 360).into()),
    ];
    let desktop_poses = desktop_frames.map(placed_pose);
    let places = (0..3)
        .map(|i| {
            let spread = spread_frames[i];
            let frame_f = spread.to_f64();
            let resting = placed_pose(frame_f);
            Place {
                id: WindowId((i + 1) as u32),
                frame: spread,
                laid_from: desktop_frames[i].size.to_i32_round(),
                group: 0..3,
                row: 0,
                workspace: ws1,
                view: 0,
                motion: Motion::new(Kind::Spread, resting, Some(resting), now, f64::INFINITY),
                z_norm: i as f64 / 2.0,
                is_hero: i == 2,
                timing_center: Point::from((
                    frame_f.loc.x + frame_f.size.w * 0.5,
                    frame_f.loc.y + frame_f.size.h * 0.5,
                )),
                enter: Channel::at(0.0, now),
                lift: Channel::at(0.0, now),
            }
        })
        .collect();
    let strip = vec![
        thumbnail(
            output.clone(),
            ws1,
            Rectangle::new((820.0, 46.0).into(), (128.0, 72.0).into()),
        ),
        thumbnail(
            output.clone(),
            ws2,
            Rectangle::new((972.0, 46.0).into(), (128.0, 72.0).into()),
        ),
    ];
    let overview = Overview {
        effect,
        hero: Some(WindowId(3)),
        selected: Some(WindowId(3)),
        places,
        views: vec![View::new(output, vec![ws1, ws2], 2, ws1, stage, stage)],
        strip,
        strip_channels: vec![Channel::at(0.0, now), Channel::at(0.0, now)],
        shown: Animated::at(0.0),
        veil: Channel::at(0.0, now),
        ..blank_overview()
    };
    (overview, desktop_poses)
}

#[test]
fn overview_scrub_tracks_all_three_effects_and_hands_off_continuously() {
    let now = Instant::now();
    for effect in [
        MotionStyle::DepthPeel,
        MotionStyle::StackLift,
        MotionStyle::MagneticFan,
    ] {
        let (mut overview, desktop) = staged_overview(effect, now);
        overview.held = Some(0.0);
        assert!((overview.backdrop_pose(now).wallpaper_scale - 1.0).abs() < 1e-6);
        for (i, &here) in desktop.iter().enumerate() {
            let pose = overview.pose(WindowId((i + 1) as u32), now, here).unwrap();
            assert_eq!(
                pose.rotation, 0.0,
                "{effect:?} resting desktop must be upright"
            );
            assert!((pose.frame.loc.x - here.frame.loc.x).abs() < 1e-6);
        }

        overview.held = Some(0.2);
        let mid_backdrop = overview.backdrop_pose(now);
        assert!(mid_backdrop.wallpaper_scale > 1.005 && mid_backdrop.wallpaper_scale < 1.03);
        let early_strip = overview.strip_thumbnail_pose(0, now);
        assert!(
            early_strip.offset_y < 0.0,
            "{effect:?} strip must animate down from top during early scrub"
        );
        let mid_poses: Vec<_> = (0..3)
            .map(|i| {
                overview
                    .pose(WindowId((i + 1) as u32), now, desktop[i])
                    .unwrap()
            })
            .collect();
        if effect == MotionStyle::StackLift {
            assert!(
                (0..3).any(|i| {
                    mid_poses[i].frame.size.w > desktop[i].frame.size.w
                        && mid_poses[i].frame.loc.y < desktop[i].frame.loc.y
                }),
                "StackLift Beat 1 must elevate and scale windows during early detach scrub"
            );
        }
        if effect == MotionStyle::MagneticFan {
            assert!(
                mid_poses[0].rotation.abs() > 0.005 && mid_poses[1].rotation.abs() > 0.005,
                "MagneticFan must tilt surrounding windows mid-scrub: left={}, right={}",
                mid_poses[0].rotation,
                mid_poses[1].rotation
            );
            assert!(
                mid_poses[0].rotation * mid_poses[1].rotation < 0.0,
                "opposite sides must tilt in opposite directions"
            );
        } else {
            assert!(mid_poses.iter().all(|pose| pose.rotation == 0.0));
        }

        // Release to open must hand off continuously with zero position jump at `now`.
        let scrubbed = overview.held.take();
        overview.shown = Animated::landing(0.2, 2.0, 1.0, Spring::SMOOTH, now);
        overview.launch_release_open_channels(scrubbed, 2.0, 1.0, now);
        for i in 0..3 {
            let after = overview
                .pose(WindowId((i + 1) as u32), now, desktop[i])
                .unwrap();
            assert!(
                (after.frame.loc.x - mid_poses[i].frame.loc.x).abs() < 1e-4
                    && (after.frame.loc.y - mid_poses[i].frame.loc.y).abs() < 1e-4,
                "{effect:?} window {i} jumped on scrub release"
            );
        }

        // Settled at u = 1.0 must be upright and reach full 1.03 wallpaper breath.
        overview.held = Some(1.0);
        assert!((overview.backdrop_pose(now).wallpaper_scale - 1.03).abs() < 1e-6);
        for (i, &here) in desktop.iter().enumerate() {
            let end = overview.pose(WindowId((i + 1) as u32), now, here).unwrap();
            assert_eq!(
                end.rotation, 0.0,
                "{effect:?} resting overview must be upright"
            );
        }
    }
}

#[test]
fn animations_disabled_snaps_all_motion_styles_immediately() {
    let now = Instant::now();
    for effect in [
        MotionStyle::DepthPeel,
        MotionStyle::StackLift,
        MotionStyle::MagneticFan,
    ] {
        let (mut overview, desktop) = staged_overview(effect, now);
        let speed = f64::INFINITY;
        overview.shown = Animated::landing(0.0, 0.0, 1.0, Spring::SMOOTH.at_speed(speed), now);
        overview.veil = Channel::landing(0.0, 0.0, 1.0, veil_timing(effect), speed, now);
        overview.launch_enter_channels(&[], &[], (0.0, 0.0), speed, now);
        assert!(
            overview.open_still(now),
            "{effect:?} must snap open immediately"
        );
        assert!(!overview.animating(now));
        assert!((overview.backdrop_pose(now).wallpaper_scale - 1.03).abs() < 1e-6);
        for (i, &here) in desktop.iter().enumerate() {
            let pose = overview.pose(WindowId((i + 1) as u32), now, here).unwrap();
            assert_eq!(pose.rotation, 0.0);
        }

        overview.active = false;
        overview.shown = overview
            .shown
            .toward(0.0, Spring::SMOOTH.at_speed(speed), now);
        overview.launch_exit_channels(&[WindowId(3)], None, None, speed, now);
        assert!(
            overview.over(now),
            "{effect:?} must snap closed immediately"
        );
        assert!((overview.backdrop_pose(now).wallpaper_scale - 1.0).abs() < 1e-6);
    }
}

#[test]
fn window_layer_rank_elevates_stack_lift_hero_ahead_on_exit() {
    let now = Instant::now();
    let (mut overview, _) = staged_overview(MotionStyle::StackLift, now);
    overview.active = false;
    overview.hero = Some(WindowId(2));
    overview.selected = None;
    assert_eq!(overview.window_layer_rank(WindowId(2), now), 1);
    assert_eq!(overview.window_layer_rank(WindowId(1), now), 3);

    overview.active = true;
    overview.selected = Some(WindowId(3));
    assert_eq!(overview.window_layer_rank(WindowId(3), now), 2);

    // During scrub-down exit, stale selected focus-ring window must not outrank hero.
    overview.direction = effect::Direction::Exit;
    overview.hero = Some(WindowId(2));
    overview.selected = Some(WindowId(3));
    assert_eq!(overview.window_layer_rank(WindowId(2), now), 1);
    assert_eq!(overview.window_layer_rank(WindowId(3), now), 3);
}

#[test]
fn reduced_motion_with_magnetic_fan_eliminates_stagger_and_oscillation() {
    let now = Instant::now();
    let (mut overview, desktop) = staged_overview(MotionStyle::MagneticFan, now);
    overview.reduced = true;
    overview.veil = Channel::landing(0.0, 0.0, 1.0, effect::reduced_timing(), 1.0, now);
    overview.launch_enter_channels(&[], &[], (0.0, 0.0), 1.0, now);

    // Zero stagger: all windows share identical enter progress at every sample.
    let sample = now + Duration::from_millis(50);
    let first = overview.places[0].enter.value(sample);
    assert!(first > 0.1 && first < 0.95, "mid-fade progress: {first}");
    for place in &overview.places {
        assert!(
            (place.enter.value(sample) - first).abs() < 1e-9,
            "reduced motion must not stagger windows: {:?} vs {first}",
            place.enter.value(sample)
        );
    }

    // Zero oscillation / overshoot, rotation, or lift across the full timeline.
    for msec in (0..=1200).step_by(20) {
        let t = now + Duration::from_millis(msec);
        for (i, place) in overview.places.iter().enumerate() {
            let v = place.enter.value(t);
            assert!(
                (-1e-6..=1.0 + 1e-6).contains(&v),
                "reduced motion overshot at {msec}ms: {v}"
            );
            let pose = overview
                .pose(WindowId((i + 1) as u32), t, desktop[i])
                .expect("pose");
            assert_eq!(pose.rotation, 0.0);
        }
    }
    assert!(overview.open_still(now + Duration::from_millis(1200)));
}

#[test]
fn card_scale_is_invariant_under_hover_selection_lift_and_subpixel_tilt_snaps_to_zero() {
    let now = Instant::now();
    let (mut overview, desktop) = staged_overview(MotionStyle::MagneticFan, now);
    let id = WindowId(1);
    let frame = desktop[0].frame.to_i32_round();
    let scale_unselected = overview.card_scale(id, frame).expect("card scale");
    overview.selected = Some(id);
    let scale_selected = overview.card_scale(id, frame).expect("card scale");
    assert!((scale_unselected - scale_selected).abs() < f64::EPSILON);

    let mid_pose = effect::compose_window_pose(
        effect::WindowPoseContext {
            effect: MotionStyle::MagneticFan,
            direction: effect::Direction::Exit,
            z_norm: 0.5,
            is_focused: false,
            stage: Rectangle::new((0.0, 0.0).into(), (1440.0, 900.0).into()),
            reduced: false,
        },
        desktop[0],
        Pose::at(overview.places[0].frame, true),
        0.5,
        0.0,
    );
    assert!(mid_pose.rotation.abs() > 0.001);

    // Near the end of MagneticFan settle, sub-pixel corner tilt snaps to exact 0.0.
    let tail_pose = effect::compose_window_pose(
        effect::WindowPoseContext {
            effect: MotionStyle::MagneticFan,
            direction: effect::Direction::Exit,
            z_norm: 0.5,
            is_focused: false,
            stage: Rectangle::new((0.0, 0.0).into(), (1440.0, 900.0).into()),
            reduced: false,
        },
        desktop[0],
        Pose::at(overview.places[0].frame, true),
        0.001,
        0.0,
    );
    assert_eq!(tail_pose.rotation, 0.0);
}

#[test]
fn overview_strip_cache_retains_thumbnails_across_close_and_clears_on_gpu_drop() {
    let now = Instant::now();
    let (mut overview, _) = staged_overview(MotionStyle::DepthPeel, now);
    let output = crate::outputs::Output::new(
        "STRIP-CACHE".to_owned(),
        crate::outputs::PhysicalProperties {
            size: (0, 0).into(),
            subpixel: crate::outputs::Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let workspace = overview.places[0].workspace;
    let before_len = overview.strip.len();
    overview.strip.push(WorkspaceThumbnail {
        output: output.clone(),
        workspace,
        frame: Rectangle::new((20.0, 10.0).into(), (160.0, 100.0).into()),
        texture: None,
        element: Id::new(),
        ring: Id::new(),
        ring_rim: Id::new(),
        mark: Id::new(),
        drawn: Some(42),
    });
    overview.active = false;
    overview.shown = Animated::at(0.0);
    overview.veil = Channel::at(0.0, now);
    for place in &mut overview.places {
        place.enter = Channel::at(0.0, now);
        place.lift = Channel::at(0.0, now);
    }
    let mut shell = crate::state::Shell::default();
    shell.overview = Some(overview);
    shell.finish_animations(now);
    assert!(shell.overview.is_none());
    assert_eq!(shell.overview_strip_cache.len(), before_len + 1);
    assert_eq!(
        shell.overview_strip_cache.last().and_then(|t| t.drawn),
        Some(42)
    );

    shell.drop_gpu_caches();
    assert!(shell.overview_strip_cache.is_empty());
}

#[test]
fn scrub_release_clamps_excess_velocity_across_presets() {
    let now = Instant::now();
    for effect in [
        MotionStyle::DepthPeel,
        MotionStyle::StackLift,
        MotionStyle::MagneticFan,
    ] {
        let (mut overview, _) = staged_overview(effect, now);
        overview.held = Some(0.25);
        let scrubbed = overview.held.take();
        overview.launch_release_open_channels(scrubbed, 8.0, 1.0, now);
        let veil_vel = overview.veil.velocity(now);
        assert!(
            veil_vel <= effect::MAX_SCRUB_RELEASE_VELOCITY + 1e-6,
            "{effect:?} release veil velocity must stay clamped <= 3.5/s, got {veil_vel:.3}"
        );
        for (i, place) in overview.places.iter().enumerate() {
            let v = place.enter.velocity(now);
            assert!(
                v <= effect::MAX_SCRUB_RELEASE_VELOCITY + 1e-6,
                "{effect:?} place {i} release velocity must stay clamped <= 3.5/s, got {v:.3}"
            );
        }
    }
}

fn scaled_test_pose(real: Rectangle<i32, Logical>, sx: f64, sy: f64) -> Pose {
    Pose::at(
        Rectangle::new(
            real.loc,
            (
                (f64::from(real.size.w) * sx).round() as i32,
                (f64::from(real.size.h) * sy).round() as i32,
            )
                .into(),
        ),
        true,
    )
}

#[test]
fn spread_stretch_resolution_tracks_enter_scrub_and_exit_pose_scale() {
    use crate::render::spread_stretch_resolution;

    let (mut overview, desktop) = staged_overview(MotionStyle::DepthPeel, Instant::now());
    let id = WindowId(2);
    let real = desktop[1].frame.to_i32_round();
    let cases = [
        (true, None, 1.0, 1.0, 0.5, "enter keeps 0.5x"),
        (true, None, 0.57, 0.57, 0.5, "hover lift stays 0.5x"),
        (true, Some(0.2), 0.90, 0.90, 1.0, "scrub > 0.55x"),
        (true, Some(0.2), 0.60, 0.50, 1.0, "scrub 1 axis > 0.55x"),
        (true, Some(0.9), 0.53, 0.53, 0.5, "scrub <= 0.55x"),
        (false, None, 0.53, 0.53, 0.5, "early exit <= 0.55x"),
        (false, None, 0.60, 0.60, 1.0, "exit > 0.55x"),
        (false, None, 0.98, 0.98, 1.0, "exit tail near rest"),
    ];
    for (active, held, sx, sy, want, label) in cases {
        overview.active = active;
        overview.held = held;
        assert_eq!(overview.scrubbing(), held.is_some());
        let got = spread_stretch_resolution(&overview, id, real, scaled_test_pose(real, sx, sy));
        assert_eq!(got.to_bits(), f64::to_bits(want), "{label}: got {got}");
    }
}

#[test]
fn spread_stretch_resolution_guards_large_unknown_and_empty_frames() {
    use crate::render::spread_stretch_resolution;

    let now = Instant::now();
    let (mut overview, desktop) = staged_overview(MotionStyle::DepthPeel, now);
    let id = WindowId(2);
    let real = desktop[1].frame.to_i32_round();
    let small_pose = scaled_test_pose(real, 0.40, 0.40);
    let assert_res = |got: f64, want: f64, label: &str| {
        assert_eq!(got.to_bits(), want.to_bits(), "{label}: got {got}");
    };

    assert_res(
        spread_stretch_resolution(&overview, WindowId(999), real, small_pose),
        1.0,
        "unknown window uses 1.0x",
    );

    overview.places[1].frame.size = (700, 500).into();
    assert_res(
        spread_stretch_resolution(&overview, id, real, small_pose),
        1.0,
        "card_scale > 0.55 stays 1.0x on enter",
    );
    overview.active = false;
    assert_res(
        spread_stretch_resolution(&overview, id, real, small_pose),
        1.0,
        "card_scale > 0.55 stays 1.0x on exit",
    );

    overview.active = true;
    overview.places[1].frame.size = (0, 0).into();
    let zero_real = Rectangle::new((0, 0).into(), (0, 0).into());
    assert_res(
        spread_stretch_resolution(&overview, id, zero_real, small_pose),
        1.0,
        "zero-size real frame uses 1.0x",
    );
}
