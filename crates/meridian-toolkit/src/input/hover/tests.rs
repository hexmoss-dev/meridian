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
