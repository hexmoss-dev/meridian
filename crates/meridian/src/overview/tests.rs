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
    assert_eq!(bits(backdrop_color(true, true)), bits(DIM_COLOR));
    assert_eq!(
        bits(backdrop_color(true, false)),
        bits(crate::settings::BACKDROP)
    );
    assert_eq!(bits(backdrop_color(false, true)), bits(LIGHT_DIM_COLOR));
    assert_eq!(bits(backdrop_color(false, false)), bits(LIGHT_BACKDROP));

    // Light frosted scrim stays translucent and bright (premultiplied rgb <= alpha).
    let light_scrim = backdrop_color(false, true);
    assert!(light_scrim[3] > 0.25 && light_scrim[3] < 0.5);
    assert!(light_scrim[0] > 0.25 && light_scrim[2] <= light_scrim[3]);

    // Light opaque backdrop is bright and fully opaque.
    let light_opaque = backdrop_color(false, false);
    assert!((light_opaque[3] - 1.0).abs() < 1e-6);
    assert!(light_opaque[0] > 0.85 && light_opaque[1] > 0.85 && light_opaque[2] > 0.85);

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
        bits(backdrop_color(light.shell_is_dark(), true)),
        bits(LIGHT_DIM_COLOR)
    );
    assert_eq!(
        bits(highlight_color(light.shell_is_dark())),
        bits(LIGHT_HIGHLIGHT_COLOR)
    );

    assert_eq!(
        bits(backdrop_color(
            light_shell_dark.desktop.look.shell_is_dark(),
            true
        )),
        bits(DIM_COLOR)
    );
    assert_eq!(
        bits(backdrop_color(
            light_shell_dark.desktop.look.shell_is_dark(),
            false
        )),
        bits(crate::settings::BACKDROP)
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
            true
        )),
        bits(DIM_COLOR)
    );
    assert_eq!(
        bits(highlight_color(
            light_shell_dark_glass.desktop.look.shell_is_dark()
        )),
        bits(HIGHLIGHT_COLOR)
    );

    assert_eq!(
        bits(backdrop_color(dark.shell_is_dark(), true)),
        bits(DIM_COLOR)
    );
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
fn light_backdrop_is_pure_neutral_without_blue_cast() {
    assert_eq!(
        LIGHT_BACKDROP.map(f32::to_bits),
        [0.933_f32, 0.933, 0.933, 1.0].map(f32::to_bits)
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
    Overview {
        active: true,
        places: Vec::new(),
        selected: None,
        pressed: None,
        shown: Animated::at(1.0),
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
