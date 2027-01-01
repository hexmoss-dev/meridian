use std::time::Instant;

use meridian_text::Typesetter;

use crate::{
    draw::drawn,
    input::{Fingers, TOOLTIP_WAIT},
    seat::Input,
    tree::{Place, Popover, Rest},
    view::{Align, Finger, View, WidgetAccess, WidgetLayout, empty, label},
};

fn move_pointer(
    fingers: &mut Fingers,
    root: &mut crate::tree::Node<()>,
    x: f32,
    y: f32,
    now: Instant,
) {
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        root,
        &Input::Moved {
            by: Finger::Pointer,
            x,
            y,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
}

#[test]
fn occluded_tooltip_clears_on_pointer_move_over_modal_scrim() {
    let base = || {
        empty()
            .min_size(100.0, 100.0)
            .align(Align::Start, Align::Start)
            .tooltip("Tab tip")
    };
    let mut root = drawn(crate::overlay![base()], 200.0, 200.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();

    move_pointer(&mut fingers, &mut root, 50.0, 50.0, now);
    let _ = fingers.tick(&mut root, now + TOOLTIP_WAIT, &mut Vec::new());
    root.children[0].tooltip = Some(Popover::tooltip(label("Tab tip").into()));
    root.sum();
    assert_eq!(root.children[0].rest, Some(Rest::Long));

    let mut gone = Vec::new();
    let with_scrim: View<()> = crate::overlay![base(), crate::dialog::scrim(None)].into();
    root.update(with_scrim, &mut gone);
    let mut typesetter = Typesetter::default();
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );

    move_pointer(&mut fingers, &mut root, 52.0, 50.0, now + TOOLTIP_WAIT);

    assert_eq!(
        root.children[0].rest, None,
        "occluded tooltip must clear rest state under modal scrim"
    );
    assert!(
        root.children[0].tooltip.is_none(),
        "occluded tooltip must clear popover under modal scrim"
    );
    assert!(!fingers.rests());
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PopupHoverEvent {
    Bar(bool),
    BarPointer(bool),
    Anchor(bool),
    Sibling(bool),
}

#[test]
fn popup_hover_anchor_keeps_ancestor_hover_and_touched_without_duplicate_pointer_leave() {
    use crate::view::WidgetInput;

    let bar = crate::row![
        empty()
            .min_size(60.0, 40.0)
            .on_hover(PopupHoverEvent::Anchor),
        empty()
            .min_size(60.0, 40.0)
            .on_hover(PopupHoverEvent::Sibling),
    ]
    .align(Align::Start, Align::Start)
    .on_hover(PopupHoverEvent::Bar)
    .on_pointer(|at| PopupHoverEvent::BarPointer(at.is_some()));
    let mut root = drawn(crate::overlay![bar].expand(), 200.0, 120.0);
    let anchor = crate::input::id_of(&root.children[0].children[0]).expect("anchor id");
    let mut fingers = Fingers::default();
    let now = Instant::now();

    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 20.0,
            y: 20.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.mark(&mut root);
    assert_eq!(
        told,
        vec![
            PopupHoverEvent::BarPointer(true),
            PopupHoverEvent::Bar(true),
            PopupHoverEvent::Anchor(true),
        ]
    );
    assert!(root.children[0].touched.hovered);
    assert!(root.children[0].children[0].touched.hovered);
    assert!(!root.children[0].children[1].touched.hovered);

    // Leave parent while deferring hover sync, then mark anchor as popup-hovered.
    told.clear();
    fingers.set_defer_hover_on_leave(true);
    let _ = fingers.take(&mut root, &Input::Left, now, now, &mut told, &mut lifts);
    assert_eq!(told, Vec::<PopupHoverEvent>::new());

    fingers.set_defer_hover_on_leave(false);
    fingers.sync_popup_hover(&mut root, Some(anchor), &mut told);
    fingers.mark(&mut root);
    assert_eq!(
        told,
        vec![PopupHoverEvent::BarPointer(false)],
        "pointer coords clear once while on_hover stays continuous"
    );
    assert!(root.children[0].touched.hovered);
    assert!(root.children[0].children[0].touched.hovered);
    assert!(!root.children[0].children[1].touched.hovered);

    // Clear popup hover with pointer still off parent: on_hover clears once,
    // and on_pointer(None) is not emitted a second time.
    told.clear();
    fingers.sync_popup_hover(&mut root, None, &mut told);
    fingers.mark(&mut root);
    assert_eq!(
        told,
        vec![PopupHoverEvent::Bar(false), PopupHoverEvent::Anchor(false)]
    );
    assert!(!root.children[0].touched.hovered);
    assert!(!root.children[0].children[0].touched.hovered);
}

#[test]
fn popup_hover_anchor_respects_insensitive_ancestor() {
    use crate::view::WidgetInput;

    let bar = crate::row![
        empty()
            .min_size(60.0, 40.0)
            .on_hover(PopupHoverEvent::Anchor)
    ]
    .align(Align::Start, Align::Start)
    .enabled(false)
    .on_hover(PopupHoverEvent::Bar);
    let mut root = drawn(crate::overlay![bar].expand(), 200.0, 120.0);
    let anchor = crate::input::id_of(&root.children[0].children[0]).expect("anchor id");
    let mut fingers = Fingers::default();
    let mut told = Vec::new();

    fingers.sync_popup_hover(&mut root, Some(anchor), &mut told);
    fingers.mark(&mut root);
    assert_eq!(told, Vec::<PopupHoverEvent>::new());
    assert!(!root.children[0].touched.hovered);
    assert!(!root.children[0].children[0].touched.hovered);
}

#[test]
fn deferred_left_followed_by_same_turn_moved_emits_pointer_once() {
    use std::time::Instant;

    use crate::{
        seat::Input,
        view::{Finger, WidgetInput},
    };

    let bar = crate::row![
        empty()
            .min_size(60.0, 40.0)
            .on_hover(PopupHoverEvent::Anchor)
    ]
    .align(Align::Start, Align::Start)
    .on_hover(PopupHoverEvent::Bar)
    .on_pointer(|at| PopupHoverEvent::BarPointer(at.is_some()));
    let mut root = drawn(crate::overlay![bar].expand(), 200.0, 120.0);
    let mut fingers = Fingers::default();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let now = Instant::now();

    fingers.set_defer_hover_on_leave(true);
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 20.0,
            y: 20.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    told.clear();

    // Pointer leaves and re-enters in the same turn before sync_popup_hover runs.
    let _ = fingers.take(&mut root, &Input::Left, now, now, &mut told, &mut lifts);
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 25.0,
            y: 25.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.set_defer_hover_on_leave(false);
    let changed = fingers.sync_popup_hover(&mut root, None, &mut told);
    assert!(!changed);
    assert_eq!(
        told,
        vec![PopupHoverEvent::BarPointer(true)],
        "same-turn Moved after deferred Left must not emit a duplicate on_pointer(Some)"
    );
}
