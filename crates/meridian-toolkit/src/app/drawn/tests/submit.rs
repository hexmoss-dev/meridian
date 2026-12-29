use super::super::in_safe_triangle;
use super::{dispatch_input, take_wakes};

#[test]
fn diagonal_motion_toward_child_submenu_stays_in_safe_triangle() {
    let child_right = (200.0, 40.0, 160.0, 120.0);
    assert!(in_safe_triangle((100.0, 56.0), (140.0, 90.0), child_right));
    assert!(!in_safe_triangle((100.0, 56.0), (100.0, 90.0), child_right));
    assert!(!in_safe_triangle((100.0, 56.0), (80.0, 70.0), child_right));

    let child_left = (-160.0, 40.0, 160.0, 120.0);
    assert!(in_safe_triangle((80.0, 56.0), (40.0, 90.0), child_left));
    assert!(!in_safe_triangle((80.0, 56.0), (100.0, 70.0), child_left));
}

#[test]
fn direct_secondary_routing_uses_current_event_consumption_not_previous() {
    use std::time::Instant;

    use meridian_text::Typesetter;

    use crate::{
        WidgetInput, WidgetLayout,
        app::Drawn,
        draw::drawn,
        seat::Input,
        view::{Finger, PointerEvent, View, empty, row},
    };

    let left: View<u8> = empty()
        .min_size(50.0, 50.0)
        .on_pointer_direct(|ev| {
            matches!(
                ev,
                PointerEvent::Down { .. }
                    | PointerEvent::Enter { .. }
                    | PointerEvent::Motion { .. }
            )
        })
        .on_secondary_press(|_, _| 1);
    let right: View<u8> = empty().min_size(50.0, 50.0).on_secondary_press(|_, _| 2);
    let mut root = drawn(row([left, right]), 100.0, 50.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let mut typesetter = Typesetter::default();

    // Hover non-direct right widget, then right-click direct left widget:
    // direct handler consumes it, so on_secondary_press(1) must NOT fire.
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Moved {
                by: Finger::Pointer,
                x: 75.0,
                y: 25.0,
            },
        ),
        [] as [u8; 0]
    );
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Secondary { x: 25.0, y: 25.0 },
        ),
        [] as [u8; 0]
    );
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::SecondaryUp { x: 25.0, y: 25.0 },
        ),
        [] as [u8; 0]
    );

    // Hover direct left widget (sets direct_consumed=true), then right-click
    // non-direct right widget: on_secondary_press(2) MUST fire.
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Moved {
                by: Finger::Pointer,
                x: 25.0,
                y: 25.0,
            },
        ),
        [] as [u8; 0]
    );
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Secondary { x: 75.0, y: 25.0 },
        ),
        vec![2]
    );
}

#[test]
fn closed_by_press_clears_on_touch_up_and_prevents_stale_secondary_up() {
    use std::time::Instant;

    use meridian_text::Typesetter;

    use crate::{
        WidgetInput, WidgetLayout,
        app::Drawn,
        draw::drawn,
        seat::Input,
        view::{Finger, View, empty},
    };

    let target: View<u8> = empty().min_size(100.0, 100.0).on_secondary_press(|_, _| 7);
    let mut root = drawn(target, 100.0, 100.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let mut typesetter = Typesetter::default();

    // Simulate a popup dismissed by an outside press, then finger lifts.
    drawn_state.closed_by_press = true;
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Up {
                by: Finger::Touch(0),
            },
        ),
        [] as [u8; 0]
    );
    assert!(!drawn_state.closed_by_press);
    assert!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::SecondaryUp { x: 50.0, y: 50.0 },
        )
        .is_empty(),
        "stale closed_by_press must not trigger secondary menu after touch lift"
    );

    // Canceled also clears closed_by_press.
    drawn_state.closed_by_press = true;
    assert_eq!(
        dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Cancelled,
        ),
        [] as [u8; 0]
    );
    assert!(!drawn_state.closed_by_press);
}

#[test]
fn lazy_context_menu_density_follows_trigger_modality_not_stale_thread_local() {
    use std::{cell::Cell, rc::Rc, time::Instant};

    use meridian_text::Typesetter;

    use crate::{
        WidgetInput, WidgetLayout,
        app::Drawn,
        draw::drawn,
        seat::Input,
        view::{Finger, Modifiers, View, empty},
    };

    let seen_density = Rc::new(Cell::new(None));
    let recorded = Rc::clone(&seen_density);
    let view: View<()> = empty().min_size(100.0, 100.0).context_menu(move || {
        recorded.set(Some(crate::density()));
        empty()
    });
    let mut root = drawn(view, 100.0, 100.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let mut typesetter = Typesetter::default();

    // Pointer right-click keeps static density and pointer clearance.
    crate::density::with_density(meridian_style::Density::Comfortable, || {
        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Secondary { x: 40.0, y: 40.0 },
        );
        assert!(drawn_state.open_pressed(&mut root));
    });
    assert_eq!(
        seen_density.get(),
        Some(meridian_style::Density::Comfortable)
    );
    let popover = root.popover.as_ref().expect("pointer context menu opened");
    assert_eq!(popover.options.offset, crate::menu::FROM_POINT);
    assert_eq!(popover.touch_finger, None);
    root.popover = None;

    // Touch long-press keeps static density while applying touch fingertip clearance and finger tracking.
    crate::density::with_density(meridian_style::Density::Compact, || {
        let finger = Finger::Touch(3);
        let _ = dispatch_input(
            &mut drawn_state,
            &mut root,
            &mut typesetter,
            now,
            &Input::Down {
                by: finger,
                x: 40.0,
                y: 40.0,
                keys: Modifiers::default(),
            },
        );
        let mut told = Vec::new();
        let _ = drawn_state.fingers.tick(
            &mut root,
            now + std::time::Duration::from_secs(1),
            &mut told,
        );
        assert!(drawn_state.open_pressed(&mut root));
        assert_eq!(seen_density.get(), Some(meridian_style::Density::Compact));
        let popover = root.popover.as_ref().expect("touch context menu opened");
        assert_eq!(popover.options.offset, crate::menu::FROM_POINT_TOUCH);
        assert_eq!(popover.touch_finger, Some(finger));
    });
}

#[test]
fn resting_touch_finger_does_not_mark_unrelated_menu_for_deferred_touch() {
    use std::time::Instant;

    use meridian_text::Typesetter;

    use crate::{
        WidgetInput, WidgetLayout,
        app::Drawn,
        draw::drawn,
        seat::Input,
        view::{Finger, Modifiers, View, empty},
    };

    let view: View<()> = empty().min_size(100.0, 100.0).context_menu(empty);
    let mut root = drawn(view, 100.0, 100.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let mut typesetter = Typesetter::default();

    // A finger merely resting on the surface has not triggered a long press.
    let _ = dispatch_input(
        &mut drawn_state,
        &mut root,
        &mut typesetter,
        now,
        &Input::Down {
            by: Finger::Touch(0),
            x: 10.0,
            y: 10.0,
            keys: Modifiers::default(),
        },
    );
    assert!(drawn_state.fingers.has_active_presses());
    assert_eq!(drawn_state.fingers.long_press_touch(), None);

    // A pointer secondary click while that finger rests must not inherit
    // deferred touch placement or passivity.
    let _ = dispatch_input(
        &mut drawn_state,
        &mut root,
        &mut typesetter,
        now,
        &Input::Secondary { x: 60.0, y: 60.0 },
    );
    assert!(drawn_state.open_pressed(&mut root));
    let popover = root.popover.as_ref().expect("context menu opened");
    assert_eq!(
        popover
            .touch_finger
            .or_else(|| drawn_state.fingers.long_press_touch()),
        None
    );
}

#[test]
fn drawn_take_does_not_emit_duplicate_or_stale_hover_wakes() {
    use std::time::Instant;

    use crate::{
        WidgetAccess, WidgetLayout,
        app::Drawn,
        draw::drawn,
        seat::Input,
        view::{Finger, View, empty},
    };

    let view: View<()> = empty().min_size(100.0, 100.0).tooltip("Tip");
    let mut root = drawn(view, 200.0, 200.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();

    let moves: Vec<_> = (0..5)
        .map(|step| {
            (
                Input::Moved {
                    by: Finger::Pointer,
                    x: 20.0 + step as f32,
                    y: 20.0,
                },
                now,
            )
        })
        .collect();
    let wakes = take_wakes(&mut drawn_state, &mut root, moves, now);
    assert_eq!(
        wakes.len(),
        1,
        "batched hover motion must not emit duplicate wake deadlines"
    );

    let enter_and_leave = vec![
        (
            Input::Moved {
                by: Finger::Pointer,
                x: 30.0,
                y: 20.0,
            },
            now,
        ),
        (Input::Left, now),
    ];
    let wakes = take_wakes(&mut drawn_state, &mut root, enter_and_leave, now);
    assert!(
        wakes.is_empty(),
        "hover canceled by Left in the same turn must emit no wake"
    );
}

#[test]
fn drawn_take_does_not_emit_spurious_drag_edge_wake_in_middle() {
    use std::time::Instant;

    use crate::{
        Axis,
        app::Drawn,
        draw::drawn,
        lazy_grid, scroll,
        seat::Input,
        view::{Finger, Modifiers, View, empty},
    };

    let view: View<()> = scroll(
        Axis::Down,
        lazy_grid(2, 40, (80.0, 40.0), |_| empty()).on_band(|_| ()),
    )
    .into();
    let mut root = drawn(view, 200.0, 200.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();

    let inputs = vec![
        (
            Input::Down {
                by: Finger::Pointer,
                x: 100.0,
                y: 100.0,
                keys: Modifiers::default(),
            },
            now,
        ),
        (
            Input::Moved {
                by: Finger::Pointer,
                x: 120.0,
                y: 110.0,
            },
            now,
        ),
    ];
    let wakes = take_wakes(&mut drawn_state, &mut root, inputs, now);
    assert!(
        wakes.is_empty(),
        "rubber-band motion away from scroll edges must not schedule an immediate wake"
    );
}

fn make_test_shown<M>(
    window: crate::surface::WindowSurface,
    options: crate::surface::WindowOptions,
    root: crate::tree::Node<M>,
    gone: Vec<crate::tree::Node<M>>,
    drawn: crate::app::Drawn,
) -> crate::app::Shown<M> {
    crate::app::Shown {
        key: crate::view::Key::of("test"),
        surface: crate::app::Shell::Window {
            options: options.clone(),
            sent: options,
            chosen: None,
            requested: None,
            limits: None,
            surface: Box::new(window),
        },
        root,
        gone,
        drawn,
        frame_ready: false,
        access: None,
        access_told: None,
        access_keyboard: None,
        access_stale: false,
        access_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        handle_pushed: std::rc::Rc::new(std::cell::Cell::new(false)),
        covered: false,
        told_covered: None,
        gauged: None,
        glass_polarity: meridian_style::BackdropPolarity::new(),
        glass_gauged: None,
        glass_snap: false,
        glass_probe: crate::app::glass::GlassProbe::Idle,
        style_override: None,
        behind: None,
        told_behind: None,
        tinting: None,
        tint: None,
        told_tint: None,
        output: None,
        told_output: None,
        active_output: None,
        told_output_info: None,
        scale: None,
        told_scale: None,
        told_close: None,
        state: None,
        told_state: None,
        bounds: None,
        told_bounds: None,
        told_shortcuts: None,
        app_menu: None,
        told_app_menu_active: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: crate::app::SurfaceRuns::default(),
        drawn_once: true,
        told_shown: None,
        told_gone: None,
        fading: None,
        leaving: None,
        fading_out: false,
        faded_in: false,
        left: false,
        hidden: false,
    }
}

fn begin_test_word_drag(
    drawn: &mut crate::app::Drawn,
    root: &mut crate::tree::Node<()>,
    typesetter: &mut meridian_text::Typesetter,
    style: &meridian_style::Style,
) {
    use std::time::{Duration, Instant};

    let finger = crate::view::Finger::Touch(1);
    let mut t = Instant::now();
    let mut told = Vec::new();
    let _ = drawn
        .focus
        .touch_down(root, finger, (48.0, 98.0), t, typesetter, Some(style));
    drawn
        .focus
        .pressed(root, (48.0, 98.0), false, false, t, typesetter);
    t += Duration::from_millis(30);
    let _ = drawn
        .focus
        .touch_up(root, finger, t, typesetter, Some(style), &mut told);
    t += Duration::from_millis(60);
    let _ = drawn
        .focus
        .touch_down(root, finger, (48.0, 98.0), t, typesetter, Some(style));
}

#[test]
fn hiding_surface_clears_text_loupe_and_touch_selection_state() {
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        WidgetLayout,
        app::{Drawn, On},
        display::Display,
        draw::unseen,
        focus::touch_tests::spawn_loupe_stub_server,
        surface::{WindowOptions, WindowSurface},
        tree::{Node, Place},
        view::{View, empty, entry},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, loupes, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let options = WindowOptions::default().size(440, 320);
    let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();

    let body: View<()> = crate::column![
        empty().min_size(0.0, 80.0),
        entry("alpha beta gamma").min_size(360.0, 36.0),
    ]
    .into();
    let mut root = Node::new(body);
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    };
    let mut drawn = Drawn::default();
    drawn.focus.keyboard(true);
    drawn.focus.allocate(&mut root, area, &mut typesetter);
    unseen(&mut root, &mut typesetter, &mut drawn.ids);
    drawn.focus.set_touch_viewport(meridian_canvas::Rect {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    });
    begin_test_word_drag(&mut drawn, &mut root, &mut typesetter, &style);
    assert!(drawn.focus.text_loupe().is_some());

    let mut gone = Vec::new();
    for (shows, expected_len, cleared) in [(true, 1, false), (false, 2, true), (true, 3, false)] {
        let on = On {
            surface: &window,
            parent: None,
            size: (440, 320),
            content: area,
            solid: None,
            shows,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
            snap_glass_ink: false,
        };
        let _ = drawn.draw(
            on,
            &mut root,
            &mut gone,
            None,
            &display,
            &mut typesetter,
            &style,
        );
        display.roundtrip();
        let recorded = loupes.lock().expect("loupes");
        assert_eq!(recorded.len(), expected_len);
        if cleared {
            assert_eq!(recorded.last().copied(), Some((0.0, 0.0, 0.0)));
        }
    }

    let mut shown = make_test_shown(window, options, root, gone, drawn);
    let mut told = Vec::new();
    shown.hide(true, &mut told);
    display.roundtrip();
    assert_eq!(shown.drawn.focus.text_loupe(), None);
    assert_eq!(shown.drawn.focus.touch_handles(), []);
    assert!(shown.drawn.focus.touch_bar().is_none());
    assert_eq!(
        loupes.lock().expect("loupes").last().copied(),
        Some((0.0, 0.0, 0.0))
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}

#[test]
fn escape_during_active_drag_refuses_drag_without_firing_window_shortcut() {
    use std::time::Instant;

    use meridian_text::Typesetter;

    use super::FakeShowing;
    use crate::{
        WidgetInput, WidgetLayout,
        app::{Drawn, Heard},
        draw::drawn,
        seat::Input,
        view::{Align, DragPhase, Finger, Keystroke, Keysym, Modifiers, View, empty},
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Dragged(DragPhase),
        Shortcut,
    }

    let body: View<Msg> = crate::overlay![
        empty()
            .min_size(32.0, 32.0)
            .align(Align::Start, Align::Start)
            .drag_handle()
    ]
    .min_size(200.0, 100.0)
    .on_drag_by_handle(|drag| Msg::Dragged(drag.phase))
    .shortcut("Escape", Msg::Shortcut)
    .into();
    let mut root = drawn(body, 200.0, 100.0);
    let mut gone = Vec::new();
    let mut drawn_state = Drawn::default();
    let mut typesetter = Typesetter::default();
    let now = Instant::now();

    let escape = Keystroke {
        keysym: Keysym::Escape,
        plain: Keysym::Escape,
        pressed: true,
        ..Keystroke::default()
    };
    let showing = FakeShowing::new(vec![
        (
            Input::Down {
                by: Finger::Pointer,
                x: 16.0,
                y: 16.0,
                keys: Modifiers::default(),
            },
            now,
        ),
        (
            Input::Moved {
                by: Finger::Pointer,
                x: 16.0,
                y: 44.0,
            },
            now,
        ),
        (Input::Key(escape), now),
    ]);

    let mut told = Vec::new();
    let mut wakes = Vec::new();
    let mut clips = Vec::new();
    let mut lifts = Vec::new();
    let mut taking = None;
    let mut felt = Vec::new();
    for _ in 0..4 {
        let mut more = false;
        let mut heard = Heard {
            now,
            typesetter: &mut typesetter,
            told: &mut told,
            wakes: &mut wakes,
            clips: &mut clips,
            lifts: &mut lifts,
            taking: &mut taking,
            more: &mut more,
            felt: &mut felt,
        };
        let _ = drawn_state.take(&showing, (&mut root, &mut gone), None, false, &mut heard);
        if !more {
            break;
        }
    }

    assert!(
        told.contains(&Msg::Dragged(DragPhase::Refused)),
        "Escape during active drag must emit DragPhase::Refused: {told:?}"
    );
    assert!(
        !told.contains(&Msg::Shortcut),
        "Escape canceling an active drag must not also fire window Escape shortcuts: {told:?}"
    );
}

#[test]
fn shown_hide_cancels_active_drag_with_refused() {
    use std::time::Instant;

    use crate::{
        WidgetInput, WidgetLayout,
        app::Drawn,
        display::Display,
        draw::drawn,
        focus::touch_tests::spawn_loupe_stub_server,
        seat::Input,
        surface::{WindowOptions, WindowSurface},
        view::{Align, DragPhase, Finger, Modifiers, View, empty},
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Dragged(DragPhase),
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let options = WindowOptions::default().size(200, 100);
    let window = WindowSurface::new(&display, &options, (0, 0), (0, 0), None);

    let body: View<Msg> = crate::overlay![
        empty()
            .min_size(32.0, 32.0)
            .align(Align::Start, Align::Start)
            .drag_handle()
    ]
    .min_size(200.0, 100.0)
    .on_drag_by_handle(|drag| Msg::Dragged(drag.phase))
    .into();
    let mut root = drawn(body, 200.0, 100.0);
    let mut drawn_state = Drawn::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    let _ = drawn_state.fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: 16.0,
            y: 16.0,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = drawn_state.fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 16.0,
            y: 44.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(told, [Msg::Dragged(DragPhase::Began)]);
    told.clear();

    let mut shown = make_test_shown(window, options, root, Vec::new(), drawn_state);
    shown.hide(true, &mut told);
    assert_eq!(
        told,
        [Msg::Dragged(DragPhase::Refused)],
        "Shown::hide must cancel active drags with Refused"
    );
    assert!(
        !shown.drawn.fingers.has_active_presses(),
        "Shown::hide must clear active finger presses"
    );

    drop(shown);
    drop(display);
    server.join().expect("server thread");
}
