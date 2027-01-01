use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use super::{Surface, Told, clicked, down_pointer, pointer_to};
use crate::{
    Widget, WidgetInput, WidgetLayout, WidgetLook,
    draw::drawn,
    input::{Fingers, Frame, WindowAsk},
    rows::search_bar,
    seat::Input,
    tree::{Node, Shown},
    view::{
        Align, Axis, Cursor, CursorHandle, Finger, Key, Modifiers, PointerEvent, ScrollSource,
        View, WindowControl, empty, entry, label, scroll,
    },
};

fn surface_of(view: View<Told>, width: f32, height: f32) -> Surface {
    Surface {
        root: drawn(view, width, height),
        fingers: Fingers::default(),
        now: Instant::now(),
    }
}

fn keyed_center<M>(node: &Node<M>, parent: Frame, target: Key) -> Option<(f32, f32)> {
    let frame = parent.of(node);
    if node.key == Some(target) {
        return Some((
            frame.x + node.place.width * frame.scale / 2.0,
            frame.y + node.place.height * frame.scale / 2.0,
        ));
    }
    node.children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
        .find_map(|(idx, child)| keyed_center(child, frame.within_child(node, idx), target))
}

fn scroll_offset_for(node: &Node<Told>, target: Key) -> Option<f32> {
    if node.key == Some(target)
        && let Shown::Scroll(scrolled) = &node.shown
    {
        return Some(scrolled.offset);
    }
    node.children
        .iter()
        .find_map(|child| scroll_offset_for(child, target))
}

fn direct_under_toolbar_surface() -> (Surface, Rc<RefCell<Vec<PointerEvent>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    let body = empty()
        .expand()
        .dynamic_cursor(CursorHandle::new(Cursor::Text))
        .on_pointer_direct(move |event| {
            recorded.borrow_mut().push(event);
            true
        });
    let bar = crate::row![
        empty()
            .min_size(40.0, 36.0)
            .on_press(Told::Pressed(1))
            .on_hover(Told::Hovered),
        empty()
            .min_size(40.0, 36.0)
            .on_press_window(WindowControl::Maximize),
        empty()
            .min_size(40.0, 36.0)
            .on_press(Told::Pressed(2))
            .on_secondary_press(Told::Menu)
            .on_middle_press(Told::Pressed(3)),
        empty().min_size(80.0, 36.0),
    ]
    .align(Align::Fill, Align::Start)
    .window_handle();
    (
        surface_of(crate::overlay![body, bar].expand().into(), 200.0, 160.0),
        events,
    )
}

#[test]
fn non_solid_overlay_chrome_occludes_direct_pointer_clicks_hover_and_cursor() {
    let (mut surface, events) = direct_under_toolbar_surface();

    assert_eq!(surface.take(&pointer_to(20.0, 18.0)), [Told::Hovered(true)]);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));
    assert!(events.borrow().is_empty());

    assert_eq!(clicked(&mut surface, 20.0, 18.0), [Told::Pressed(1)]);
    assert!(!surface.fingers.direct_consumed);
    assert!(events.borrow().is_empty());

    assert_eq!(
        surface.take(&pointer_to(60.0, 18.0)),
        [Told::Hovered(false)]
    );
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));
    assert_eq!(clicked(&mut surface, 60.0, 18.0), []);
    assert_eq!(
        surface.fingers.asks,
        [WindowAsk::Control(WindowControl::Maximize)]
    );
    surface.fingers.asks.clear();

    assert_eq!(surface.take(&Input::Secondary { x: 100.0, y: 18.0 }), []);
    assert!(!surface.fingers.direct_consumed);
    assert_eq!(surface.take(&Input::Middle { x: 100.0, y: 18.0 }), []);
    assert!(!surface.fingers.direct_consumed);
    assert!(events.borrow().is_empty());

    assert_eq!(surface.take(&pointer_to(160.0, 18.0)), []);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));
    assert_eq!(surface.take(&down_pointer(160.0, 18.0)), []);
    assert_eq!(surface.take(&pointer_to(160.0, 80.0)), []);
    assert_eq!(surface.fingers.asks, [WindowAsk::Move]);
    assert_eq!(
        surface.take(&Input::Up {
            by: Finger::Pointer,
        }),
        []
    );
    assert!(events.borrow().is_empty());
}

#[test]
fn moving_between_overlay_and_direct_body_clears_stale_hover_and_restores_cursor() {
    let (mut surface, events) = direct_under_toolbar_surface();

    assert_eq!(surface.take(&pointer_to(20.0, 18.0)), [Told::Hovered(true)]);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));

    assert_eq!(
        surface.take(&pointer_to(100.0, 100.0)),
        [Told::Hovered(false)]
    );
    assert!(surface.fingers.direct_consumed);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Text));
    assert!(matches!(
        events.borrow().as_slice(),
        [PointerEvent::Enter { .. }]
    ));

    assert_eq!(surface.take(&pointer_to(110.0, 100.0)), []);
    assert!(surface.fingers.direct_consumed);
    assert!(matches!(
        events.borrow().last(),
        Some(PointerEvent::Motion { .. })
    ));

    assert_eq!(surface.take(&down_pointer(110.0, 100.0)), []);
    assert!(surface.fingers.direct_consumed);
    assert_eq!(
        surface.take(&Input::Up {
            by: Finger::Pointer,
        }),
        []
    );
    assert!(surface.fingers.direct_consumed);

    assert_eq!(surface.take(&pointer_to(20.0, 18.0)), [Told::Hovered(true)]);
    assert!(!surface.fingers.direct_consumed);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));
    assert!(matches!(events.borrow().last(), Some(PointerEvent::Leave)));
}

#[test]
fn upper_wheel_and_scroll_views_occlude_direct_scroll_and_scroll_end() {
    let direct_scrolls = Rc::new(Cell::new(0_usize));
    let direct_ends = Rc::new(Cell::new(0_usize));
    let count_scroll = Rc::clone(&direct_scrolls);
    let count_end = Rc::clone(&direct_ends);

    let body = empty()
        .expand()
        .on_scroll_direct(move |_| {
            count_scroll.set(count_scroll.get() + 1);
            true
        })
        .on_scroll_end_direct(move || {
            count_end.set(count_end.get() + 1);
        });
    let bar = crate::row![
        empty().min_size(100.0, 40.0).on_wheel(Told::Turned),
        scroll(Axis::Down, empty().min_size(100.0, 240.0))
            .min_size(100.0, 40.0)
            .key("upper-scroll"),
    ]
    .align(Align::Fill, Align::Start);
    let mut surface = surface_of(crate::overlay![body, bar].expand().into(), 200.0, 140.0);

    let wheel_input = Input::Scroll {
        dx: 0.0,
        dy: -15.0,
        notches: true,
        keys: Modifiers::default(),
        source: ScrollSource::Wheel,
    };
    surface.take(&pointer_to(50.0, 20.0));
    assert_eq!(surface.take(&wheel_input), [Told::Turned(0.0, -15.0)]);
    surface.take(&Input::ScrollEnded);
    assert_eq!(direct_scrolls.get(), 0);
    assert_eq!(direct_ends.get(), 0);

    let smooth_scroll = Input::Scroll {
        dx: 0.0,
        dy: 30.0,
        notches: false,
        keys: Modifiers::default(),
        source: ScrollSource::Finger,
    };
    surface.take(&pointer_to(150.0, 20.0));
    assert_eq!(surface.take(&smooth_scroll), []);
    surface.take(&Input::ScrollEnded);
    assert!(
        scroll_offset_for(&surface.root, Key::of("upper-scroll")).is_some_and(|off| off > 0.0),
        "upper scroll view must scroll when pointer is over it"
    );
    assert_eq!(direct_scrolls.get(), 0);
    assert_eq!(direct_ends.get(), 0);

    surface.take(&pointer_to(100.0, 100.0));
    assert_eq!(surface.take(&smooth_scroll), []);
    surface.take(&Input::ScrollEnded);
    assert_eq!(direct_scrolls.get(), 1);
    assert_eq!(direct_ends.get(), 1);
}

fn search_bar_overlay_surface(revealed: bool) -> (Surface, Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let direct_hits = Rc::new(Cell::new(0_usize));
    let direct_scrolls = Rc::new(Cell::new(0_usize));
    let count_hit = Rc::clone(&direct_hits);
    let count_scroll = Rc::clone(&direct_scrolls);

    let body = empty()
        .expand()
        .dynamic_cursor(CursorHandle::new(Cursor::Text))
        .on_pointer_direct(move |event| {
            if matches!(event, PointerEvent::Down { .. }) {
                count_hit.set(count_hit.get() + 1);
            }
            true
        })
        .on_scroll_direct(move |_| {
            count_scroll.set(count_scroll.get() + 1);
            true
        });
    let find_content = crate::row![
        entry("needle").min_size(200.0, 32.0).key("find-entry"),
        label("Not found").min_size(120.0, 32.0).key("find-status"),
        empty().expand_width().min_size(60.0, 32.0).key("find-pad"),
    ]
    .min_size(0.0, 40.0);
    let find_bar = search_bar(revealed, find_content).align(Align::Fill, Align::Start);
    (
        surface_of(
            crate::overlay![body, find_bar].expand().into(),
            900.0,
            200.0,
        ),
        direct_hits,
        direct_scrolls,
    )
}

fn probe_direct_point(
    surface: &mut Surface,
    pt: (f32, f32),
    expected_cursor: Cursor,
    label_name: &str,
) {
    let scroll_input = Input::Scroll {
        dx: 0.0,
        dy: -15.0,
        notches: true,
        keys: Modifiers::default(),
        source: ScrollSource::Wheel,
    };
    surface.take(&pointer_to(pt.0, pt.1));
    assert_eq!(
        surface.fingers.cursor(&surface.root),
        Some(expected_cursor),
        "unexpected cursor over {label_name}"
    );
    clicked(surface, pt.0, pt.1);
    surface.take(&scroll_input);
}

#[test]
fn open_search_bar_pill_blocks_direct_pointer_scroll_and_cursor() {
    let (mut surface, direct_hits, direct_scrolls) = search_bar_overlay_surface(true);
    let entry_pt = keyed_center(&surface.root, Frame::SURFACE, Key::of("find-entry"))
        .expect("find entry placed");
    let status_pt = keyed_center(&surface.root, Frame::SURFACE, Key::of("find-status"))
        .expect("find status placed");
    let pad_pt = keyed_center(&surface.root, Frame::SURFACE, Key::of("find-pad"))
        .expect("find padding placed");
    assert!(
        entry_pt.0 > 100.0,
        "clamped search bar pill must leave outer side margins"
    );

    probe_direct_point(&mut surface, entry_pt, Cursor::Text, "find entry");
    probe_direct_point(&mut surface, status_pt, Cursor::Default, "find status");
    probe_direct_point(&mut surface, pad_pt, Cursor::Default, "find padding");
    assert_eq!(direct_hits.get(), 0);
    assert_eq!(direct_scrolls.get(), 0);

    probe_direct_point(
        &mut surface,
        (20.0, status_pt.1),
        Cursor::Text,
        "outer margin",
    );
    assert_eq!(direct_hits.get(), 1);
    assert_eq!(direct_scrolls.get(), 1);

    let (mut closed, closed_hits, closed_scrolls) = search_bar_overlay_surface(false);
    probe_direct_point(&mut closed, status_pt, Cursor::Text, "closed search bar");
    assert_eq!(closed_hits.get(), 1);
    assert_eq!(closed_scrolls.get(), 1);
}

fn video_controls_surface(
    show_controls: bool,
    controls_hovered: &Rc<Cell<bool>>,
    player_activity: &Rc<Cell<usize>>,
) -> Surface {
    let track_hover = Rc::clone(controls_hovered);
    let track_activity = Rc::clone(player_activity);
    let controls = show_controls.then(|| {
        crate::overlay![crate::row![
            empty()
                .min_size(60.0, 36.0)
                .on_press(Told::Pressed(2))
                .on_hover(Told::Hovered)
                .key("play"),
            empty()
                .min_size(80.0, 36.0)
                .on_touch(|touch| Some(Told::Touched(touch)))
                .key("seek"),
        ]]
        .align(Align::Center, Align::End)
        .input_region()
        .on_pointer_direct(move |event| {
            track_hover.set(!matches!(event, PointerEvent::Leave));
            false
        })
    });
    let player = crate::overlay![empty().expand(), ..controls]
        .expand()
        .on_pointer_direct(move |event| {
            if !matches!(event, PointerEvent::Leave) {
                track_activity.set(track_activity.get() + 1);
            }
            false
        });
    surface_of(
        crate::overlay![empty().expand().on_press(Told::Pressed(1)), player]
            .expand()
            .into(),
        240.0,
        160.0,
    )
}

#[test]
fn direct_pointer_parent_keeps_receiving_events_over_inner_controls() {
    let controls_hovered = Rc::new(Cell::new(false));
    let player_activity = Rc::new(Cell::new(0_usize));
    let mut surface = video_controls_surface(true, &controls_hovered, &player_activity);
    let play_pt = keyed_center(&surface.root, Frame::SURFACE, Key::of("play")).expect("play");
    let seek_pt = keyed_center(&surface.root, Frame::SURFACE, Key::of("seek")).expect("seek");

    assert_eq!(
        surface.take(&pointer_to(play_pt.0, play_pt.1)),
        [Told::Hovered(true)]
    );
    assert!(controls_hovered.get());
    assert_eq!(
        clicked(&mut surface, play_pt.0, play_pt.1),
        [Told::Pressed(2)]
    );

    assert_eq!(
        surface.take(&pointer_to(seek_pt.0, seek_pt.1)),
        [Told::Hovered(false)]
    );
    assert!(controls_hovered.get());
    assert!(matches!(
        surface.take(&down_pointer(seek_pt.0, seek_pt.1)).as_slice(),
        [Told::Touched(_)]
    ));
    surface.take(&Input::Up {
        by: Finger::Pointer,
    });

    surface.take(&pointer_to(40.0, 40.0));
    assert!(!controls_hovered.get());
    assert!(player_activity.get() > 0);

    let before = player_activity.get();
    let mut hidden = video_controls_surface(false, &controls_hovered, &player_activity);
    assert_eq!(clicked(&mut hidden, 40.0, 40.0), [Told::Pressed(1)]);
    assert!(player_activity.get() > before);
}

#[test]
fn upper_touch_control_and_ancestor_cursor_inheritance_respect_occlusion() {
    let direct_hits = Rc::new(Cell::new(0_usize));
    let count_hit = Rc::clone(&direct_hits);
    let slider_overlay: View<Told> = crate::overlay![
        empty()
            .expand()
            .dynamic_cursor(CursorHandle::new(Cursor::Text))
            .on_pointer_direct(move |_| {
                count_hit.set(count_hit.get() + 1);
                true
            }),
        empty()
            .min_size(120.0, 32.0)
            .align(Align::Start, Align::Start)
            .on_touch(|touch| Some(Told::Touched(touch))),
    ]
    .expand()
    .into();
    let mut surface = surface_of(slider_overlay, 200.0, 120.0);
    surface.take(&pointer_to(40.0, 16.0));
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Default));
    assert!(matches!(
        surface.take(&down_pointer(40.0, 16.0)).as_slice(),
        [Told::Touched(_)]
    ));
    assert_eq!(direct_hits.get(), 0);

    let inherited: View<Told> = crate::overlay![
        empty()
            .min_size(80.0, 40.0)
            .align(Align::Start, Align::Start)
            .on_press(Told::Pressed(1)),
    ]
    .min_size(120.0, 80.0)
    .cursor(Cursor::Pointer)
    .into();
    let mut inherited_surface = surface_of(inherited, 120.0, 80.0);
    inherited_surface.take(&pointer_to(20.0, 20.0));
    assert_eq!(
        inherited_surface.fingers.cursor(&inherited_surface.root),
        Some(Cursor::Pointer)
    );
}

fn touch_activity_overlay_surface() -> (Surface, Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let (stage_hits, bar_hits) = (Rc::new(Cell::new(0_usize)), Rc::new(Cell::new(0_usize)));
    let (count_stage, count_bar) = (Rc::clone(&stage_hits), Rc::clone(&bar_hits));

    let slider = empty()
        .min_size(120.0, 24.0)
        .align(Align::Center, Align::Center)
        .touch_hit_slop(crate::view::Insets::y(10.0))
        .on_touch(|touch| Some(Told::Touched(touch)))
        .key("slop-slider");
    let mut controls: View<Told> = crate::overlay![slider]
        .min_size(160.0, 32.0)
        .align(Align::Center, Align::End)
        .input_region()
        .key("controls-bar")
        .into();
    controls.run_mut().touch_activity = Some(Rc::new(move || count_bar.set(count_bar.get() + 1)));

    let mut stage: View<Told> = crate::overlay![empty().expand(), controls].expand().into();
    stage.run_mut().touch_activity = Some(Rc::new(move || count_stage.set(count_stage.get() + 1)));

    let toolbar = crate::row![
        empty()
            .min_size(40.0, 32.0)
            .on_press(Told::Pressed(1))
            .key("tb-btn"),
        empty().expand_width().min_size(0.0, 32.0),
    ]
    .align(Align::Fill, Align::Start)
    .window_handle();
    let sensor = empty()
        .min_size(0.0, 32.0)
        .align(Align::Fill, Align::Start)
        .on_pointer_direct(|_| false);

    let root = crate::overlay![stage, toolbar, sensor].expand().into();
    (surface_of(root, 240.0, 160.0), stage_hits, bar_hits)
}

#[test]
fn touch_activity_respects_overlay_occlusion_and_child_touch_slop() {
    let (mut surface, stage_hits, bar_hits) = touch_activity_overlay_surface();

    let btn = keyed_center(&surface.root, Frame::SURFACE, Key::of("tb-btn")).expect("tb-btn");
    surface.take(&Input::Down {
        by: Finger::Touch(1),
        x: btn.0,
        y: btn.1,
        keys: Modifiers::default(),
    });
    assert_eq!(
        surface.take(&Input::Up {
            by: Finger::Touch(1),
        }),
        [Told::Pressed(1)]
    );
    assert_eq!(stage_hits.get(), 0);

    let slider =
        keyed_center(&surface.root, Frame::SURFACE, Key::of("slop-slider")).expect("slop-slider");
    let slop_y = 160.0 - 32.0 - 2.0;
    let down_told = surface.take(&Input::Down {
        by: Finger::Touch(2),
        x: slider.0,
        y: slop_y,
        keys: Modifiers::default(),
    });
    assert!(matches!(down_told.as_slice(), [Told::Touched(_)]));
    surface.take(&Input::Up {
        by: Finger::Touch(2),
    });
    assert_eq!(bar_hits.get(), 1);
    assert_eq!(stage_hits.get(), 0);

    surface.take(&Input::Down {
        by: Finger::Touch(3),
        x: 120.0,
        y: 80.0,
        keys: Modifiers::default(),
    });
    surface.take(&Input::Up {
        by: Finger::Touch(3),
    });
    assert_eq!(stage_hits.get(), 1);
}

#[test]
fn static_and_dynamic_bitmap_cursors_resolve_on_hover() {
    let static_bmp = Cursor::bitmap(4, 4, (1, 1), &[255_u8; 4 * 4 * 4]).expect("static bitmap");
    let dynamic_bmp = Cursor::bitmap(8, 8, (2, 3), &[180_u8; 8 * 8 * 4]).expect("dynamic bitmap");
    let handle = CursorHandle::new(dynamic_bmp.clone());

    let view: View<Told> = crate::row![
        empty().min_size(80.0, 80.0).cursor(static_bmp.clone()),
        empty().min_size(80.0, 80.0).dynamic_cursor(handle.clone()),
    ]
    .into();
    let mut surface = surface_of(view, 160.0, 80.0);

    let _ = surface.take(&pointer_to(20.0, 20.0));
    assert_eq!(surface.fingers.cursor(&surface.root), Some(static_bmp));

    let _ = surface.take(&pointer_to(120.0, 20.0));
    assert_eq!(surface.fingers.cursor(&surface.root), Some(dynamic_bmp));

    handle.set(Cursor::Hidden);
    assert_eq!(surface.fingers.cursor(&surface.root), Some(Cursor::Hidden));
}

#[test]
fn relative_pointer_direct_and_message_handlers_and_pointer_lock_state() {
    use crate::view::RelativePointerEvent;

    #[derive(Debug, Clone, PartialEq)]
    enum LockMsg {
        Locked(bool),
        Relative(RelativePointerEvent),
    }

    let consume = Rc::new(Cell::new(true));
    let consume_flag = Rc::clone(&consume);
    let direct_events = Rc::new(RefCell::new(Vec::new()));
    let direct_log = Rc::clone(&direct_events);

    let stage = empty::<LockMsg>()
        .min_size(120.0, 120.0)
        .on_pointer_lock(LockMsg::Locked)
        .on_relative_pointer_direct(move |event| {
            direct_log.borrow_mut().push(event);
            consume_flag.get()
        })
        .on_relative_pointer(LockMsg::Relative);
    let toolbar = empty::<LockMsg>().min_size(120.0, 40.0);
    let view: View<LockMsg> = crate::col![toolbar, stage].into();
    let mut root = drawn(view, 120.0, 160.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();

    let mut dispatch = |input: &Input| {
        let mut told = Vec::new();
        let mut lifts = Vec::new();
        let _ = fingers.take(&mut root, input, now, now, &mut told, &mut lifts);
        told
    };

    assert_eq!(
        dispatch(&Input::PointerLock(true)),
        vec![LockMsg::Locked(true)]
    );

    // Pointer rests over the toolbar (outside the stage), yet relative motion
    // falls back to the window's active relative-pointer widget.
    let _ = dispatch(&Input::Moved {
        by: Finger::Pointer,
        x: 20.0,
        y: 10.0,
    });
    let ev1 = RelativePointerEvent::new(5.5, -3.25, 4.0, -2.0, 1_000_000);
    assert_eq!(dispatch(&Input::RelativePointer(ev1)), vec![]);
    assert_eq!(*direct_events.borrow(), vec![ev1]);

    // Returning false from direct handler falls through to on_relative_pointer.
    consume.set(false);
    let ev2 = RelativePointerEvent::new(-2.0, 1.5, -2.0, 1.5, 2_000_000);
    assert_eq!(
        dispatch(&Input::RelativePointer(ev2)),
        vec![LockMsg::Relative(ev2)]
    );
    assert_eq!(*direct_events.borrow(), vec![ev1, ev2]);

    assert_eq!(
        dispatch(&Input::PointerLock(false)),
        vec![LockMsg::Locked(false)]
    );
}

#[test]
fn direct_only_relative_pointer_returning_false_runs_once_when_hovered_or_captured() {
    use crate::view::RelativePointerEvent;

    let calls = Rc::new(Cell::new(0_usize));
    let calls_ref = Rc::clone(&calls);
    let stage = empty::<()>()
        .min_size(120.0, 120.0)
        .on_pointer_direct(|_| true)
        .on_relative_pointer_direct(move |_| {
            calls_ref.set(calls_ref.get() + 1);
            false
        });
    let mut root = drawn(stage, 120.0, 120.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let ev = RelativePointerEvent::new(1.0, 2.0, 1.0, 2.0, 500);

    // Hovered only: direct closure returning false must still run exactly once.
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 40.0,
            y: 40.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::RelativePointer(ev),
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(calls.get(), 1);

    // Captured and hovered: still invoked once.
    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: 40.0,
            y: 40.0,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::RelativePointer(ev),
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(calls.get(), 2);

    // Captured node turned insensitive must be skipped.
    root.handlers.get_or_insert().insensitive = true;
    let _ = fingers.take(
        &mut root,
        &Input::RelativePointer(ev),
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(calls.get(), 2);
}
