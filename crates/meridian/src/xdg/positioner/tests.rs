use super::*;

fn positioner(anchor: u32, gravity: u32, adjustment: ConstraintAdjustment) -> Positioner {
    Positioner {
        size: (100, 50).into(),
        anchor_rect: Rectangle::new((200, 100).into(), (20, 10).into()),
        anchor_rect_set: true,
        anchor: sides(anchor).unwrap(),
        gravity: sides(gravity).unwrap(),
        adjustment,
        ..Positioner::default()
    }
}

fn area() -> Rectangle<i32, Logical> {
    Rectangle::from_size((400, 300).into())
}

#[test]
fn a_popup_is_placed_from_the_anchor_point_by_its_gravity() {
    // Bottom right anchor, bottom right gravity.
    let placed = positioner(8, 8, ConstraintAdjustment::empty()).geometry();
    assert_eq!(placed, Rectangle::new((220, 110).into(), (100, 50).into()));
    // No anchor, no gravity: centered on the rectangle's middle.
    let placed = positioner(0, 0, ConstraintAdjustment::empty()).geometry();
    assert_eq!(placed, Rectangle::new((160, 80).into(), (100, 50).into()));
}

#[test]
fn a_flip_is_taken_only_when_it_frees_the_axis() {
    let mut flipping = positioner(4, 4, ConstraintAdjustment::FlipX);
    flipping.anchor_rect.loc.x = 350;
    // Right of 370 it sticks out; flipped it goes left of 350.
    assert_eq!(flipping.within(area()).loc.x, 250);
    // Too wide either way: it stays.
    flipping.size.w = 380;
    assert_eq!(flipping.within(area()).loc.x, 370);
}

#[test]
fn a_slide_stops_where_the_far_end_would_leave() {
    let mut sliding = positioner(4, 4, ConstraintAdjustment::SlideX);
    sliding.anchor_rect.loc.x = 350;
    // It sticks out right by 70 and slides back to the edge.
    assert_eq!(sliding.within(area()).loc.x, 300);
    // Sticking out left with gravity right, it slides right no
    // further than the room on the right.
    sliding.anchor_rect.loc.x = -100;
    assert_eq!(sliding.within(area()).loc.x, 0);
}

#[test]
fn a_popup_too_large_to_slide_free_shows_its_end_nearest_the_anchor() {
    let mut sliding = positioner(2, 2, ConstraintAdjustment::SlideY);
    sliding.size.h = 500;
    sliding.anchor_rect.loc.y = -20;
    // Gravity down: its top shows.
    assert_eq!(sliding.within(area()).loc.y, 0);
    sliding.gravity = sides(1).unwrap();
    sliding.anchor = sides(1).unwrap();
    // Gravity up: its bottom shows.
    assert_eq!(sliding.within(area()).loc.y, 300 - 500);
}

#[test]
fn a_resize_cuts_what_sticks_out_unless_nothing_is_left() {
    let mut resizing = positioner(4, 4, ConstraintAdjustment::ResizeX);
    resizing.anchor_rect.loc.x = 350;
    let within = resizing.within(area());
    assert_eq!((within.loc.x, within.size.w), (370, 30));
    resizing.anchor_rect.loc.x = 500;
    let within = resizing.within(area());
    assert_eq!((within.loc.x, within.size.w), (520, 100));
}

#[test]
fn huge_offsets_stay_within_an_int() {
    let mut far = positioner(8, 8, ConstraintAdjustment::empty());
    far.offset = (i32::MAX, i32::MAX).into();
    assert_eq!(far.geometry().loc, Point::from((i32::MAX, i32::MAX)));
}

#[test]
fn zero_size_anchor_rect_completes_only_when_explicitly_set() {
    let mut pos = Positioner::default();
    assert!(!pos.complete());

    pos.size = (100, 60).into();
    assert!(!pos.complete());

    pos.anchor_rect = Rectangle::new((40, 30).into(), (0, 0).into());
    pos.anchor_rect_set = true;
    assert!(pos.complete());

    pos.anchor = sides(7).expect("top right");
    pos.gravity = sides(8).expect("bottom right");
    assert_eq!(
        pos.geometry(),
        Rectangle::new((40, 30).into(), (100, 60).into())
    );

    pos.size = Size::default();
    assert!(!pos.complete());
}
