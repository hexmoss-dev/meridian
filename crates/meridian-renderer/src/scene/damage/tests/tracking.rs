use super::super::*;
use super::{CLEAR, SIZE, frame, opaque, solid, whole};
use crate::geometry::{Buffer, Point};
use crate::scene::{
    Content, Draw, History, Sampled, Transform,
    tests::{Picture, rect, texture},
};
use std::rc::Rc;

#[test]
fn the_first_frame_and_an_unknown_buffer_draw_everything() {
    let mut tracker = Tracker::default();
    let element = solid(Id::new(), rect(10, 10, 10, 10), 1.0);
    assert_eq!(frame(&mut tracker, std::slice::from_ref(&element)), whole());
    let drawn = tracker.frame(vec![element], Size::from(SIZE), 0, CLEAR);
    assert_eq!(drawn.damage, whole());
}

#[test]
fn nothing_changed_draws_nothing() {
    let mut tracker = Tracker::default();
    let elements = [solid(Id::new(), rect(10, 10, 10, 10), 1.0)];
    frame(&mut tracker, &elements);
    let drawn = tracker.frame(elements.to_vec(), Size::from(SIZE), 1, CLEAR);
    assert!(drawn.is_empty());
    assert!(drawn.draws.is_empty());
}

#[test]
fn same_size_180_degree_transform_change_resets_damage_and_redraws_full_output() {
    let elements = [solid(Id::new(), rect(10, 10, 10, 10), 1.0)];

    let mut tracker = Tracker::default();
    tracker.set_transform(Transform::Normal);
    assert_eq!(
        tracker
            .changed_frame(elements.to_vec(), Size::from(SIZE), 0, CLEAR)
            .damage,
        whole()
    );
    tracker.set_transform(Transform::Normal);
    assert!(
        tracker
            .changed_frame(elements.to_vec(), Size::from(SIZE), 1, CLEAR)
            .is_empty()
    );
    tracker.set_transform(Transform::_180);
    assert_eq!(
        tracker
            .changed_frame(elements.to_vec(), Size::from(SIZE), 1, CLEAR)
            .damage,
        whole()
    );
    tracker.set_transform(Transform::_180);
    assert!(
        tracker
            .changed_frame(elements.to_vec(), Size::from(SIZE), 1, CLEAR)
            .is_empty()
    );

    let mut slotted = Tracker::default();
    slotted.set_transform(Transform::Normal);
    assert_eq!(
        slotted
            .changed_slot_frame(elements.to_vec(), Size::from(SIZE), 0, true, CLEAR)
            .damage,
        whole()
    );
    slotted.set_transform(Transform::Flipped);
    assert_eq!(
        slotted
            .changed_slot_frame(elements.to_vec(), Size::from(SIZE), 0, false, CLEAR)
            .damage,
        whole()
    );
}

#[test]
fn an_element_drawn_differently_damages_where_it_is_without_saying_so() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    frame(&mut tracker, &[solid(id, rect(10, 10, 10, 10), 1.0)]);
    assert_eq!(
        frame(&mut tracker, &[solid(id, rect(10, 10, 10, 10), 0.5)]),
        vec![rect(10, 10, 10, 10)]
    );
    let mut faded = solid(id, rect(10, 10, 10, 10), 0.5);
    faded.alpha = 0.9;
    assert_eq!(frame(&mut tracker, &[faded]), vec![rect(10, 10, 10, 10)]);
}

#[test]
fn a_moved_element_damages_where_it_was_and_where_it_is() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    frame(&mut tracker, &[solid(id, rect(10, 10, 10, 10), 1.0)]);
    let mut damage = frame(&mut tracker, &[solid(id, rect(50, 50, 10, 10), 1.0)]);
    damage.sort_by_key(|rect| rect.loc.x);
    assert_eq!(damage, vec![rect(10, 10, 10, 10), rect(50, 50, 10, 10)]);
}

#[test]
fn an_element_gone_damages_where_it_was() {
    let mut tracker = Tracker::default();
    let (a, b) = (Id::new(), Id::new());
    frame(
        &mut tracker,
        &[
            solid(a, rect(10, 10, 10, 10), 1.0),
            solid(b, rect(60, 60, 5, 5), 1.0),
        ],
    );
    assert_eq!(
        frame(&mut tracker, &[solid(a, rect(10, 10, 10, 10), 1.0)]),
        vec![rect(60, 60, 5, 5)]
    );
}

#[test]
fn content_drawn_into_in_place_damages_only_where_it_changed() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    let history = Rc::new(History::default());
    history.changed(vec![]);
    let image = Picture(1, (40, 40));
    let element = |history: &Rc<History>| {
        Element::new(
            id,
            rect(0, 0, 40, 40),
            texture(image.clone(), Some(Content::of(history))),
        )
    };
    frame(&mut tracker, &[element(&history)]);
    history.changed(vec![Rectangle::<i32, Buffer>::new(
        Point::from((5, 5)),
        Size::from((2, 3)),
    )]);
    assert_eq!(
        frame(&mut tracker, &[element(&history)]),
        vec![rect(5, 5, 2, 3)]
    );
    for _ in 0..20 {
        history.changed(vec![]);
    }
    assert_eq!(
        frame(&mut tracker, &[element(&history)]),
        vec![rect(0, 0, 40, 40)],
        "changes longer ago than kept damage all of it"
    );
}

#[test]
fn content_changed_damages_as_far_round_as_the_element_reaches() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    let history = Rc::new(History::default());
    history.changed(vec![]);
    let image = Picture(1, (40, 40));
    let element = |history: &Rc<History>| {
        let mut element = Element::new(
            id,
            rect(0, 0, 40, 40),
            texture(image.clone(), Some(Content::of(history))),
        );
        element.reach = 4;
        element
    };
    frame(&mut tracker, &[element(&history)]);
    history.changed(vec![Rectangle::<i32, Buffer>::new(
        Point::from((10, 2)),
        Size::from((2, 3)),
    )]);
    assert_eq!(
        frame(&mut tracker, &[element(&history)]),
        vec![rect(6, 0, 10, 9)],
        "grown by the reach, within the element"
    );
}

#[test]
fn content_changed_just_outside_what_is_sampled_still_damages_within_reach() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    let history = Rc::new(History::default());
    history.changed(vec![]);
    let image = Picture(1, (60, 60));
    let element = |history: &Rc<History>| {
        let mut element = Element::new(
            id,
            rect(10, 10, 40, 40),
            Draw::Texture(Sampled {
                image: image.clone(),
                src: Rectangle::new(Point::from((10.0, 10.0)), Size::from((40.0, 40.0))),
                transform: Transform::Normal,
                content: Some(Content::of(history)),
            }),
        );
        element.reach = 6;
        element
    };
    frame(&mut tracker, &[element(&history)]);
    history.changed(vec![Rectangle::<i32, Buffer>::new(
        Point::from((6, 20)),
        Size::from((2, 4)),
    )]);
    assert_eq!(
        frame(&mut tracker, &[element(&history)]),
        vec![rect(10, 14, 4, 16)]
    );
}

#[test]
fn a_surface_handing_over_another_buffer_damages_only_where_it_said() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    let history = Rc::new(History::default());
    history.changed(vec![]);
    let element = |image: Picture, content: Content| {
        Element::new(id, rect(0, 0, 40, 40), texture(image, Some(content)))
    };
    frame(
        &mut tracker,
        &[element(Picture(1, (40, 40)), Content::of_surface(&history))],
    );
    history.changed(vec![Rectangle::<i32, Buffer>::new(
        Point::from((5, 5)),
        Size::from((2, 3)),
    )]);
    assert_eq!(
        frame(
            &mut tracker,
            &[element(Picture(2, (40, 40)), Content::of_surface(&history))]
        ),
        vec![rect(5, 5, 2, 3)]
    );
    history.changed(vec![]);
    assert_eq!(
        frame(
            &mut tracker,
            &[element(Picture(3, (40, 40)), Content::of(&history))]
        ),
        vec![rect(0, 0, 40, 40)],
        "a picture drawn anew elsewhere damages all of it"
    );
}

#[test]
fn two_overlapping_elements_swapped_damage_only_where_they_overlap() {
    let mut tracker = Tracker::default();
    let (a, b, far) = (Id::new(), Id::new(), Id::new());
    let first = solid(a, rect(0, 0, 30, 30), 1.0);
    let second = solid(b, rect(20, 20, 30, 30), 0.5);
    let away = solid(far, rect(80, 80, 10, 10), 0.1);
    frame(&mut tracker, &[first.clone(), second.clone(), away.clone()]);
    assert_eq!(
        frame(&mut tracker, &[second, first, away]),
        vec![rect(20, 20, 10, 10)]
    );
}

#[test]
fn an_element_added_on_top_leaves_those_under_it_alone() {
    let mut tracker = Tracker::default();
    let (a, b) = (Id::new(), Id::new());
    let under = solid(a, rect(0, 0, 60, 60), 1.0);
    frame(&mut tracker, std::slice::from_ref(&under));
    assert_eq!(
        frame(&mut tracker, &[solid(b, rect(70, 70, 10, 10), 1.0), under]),
        vec![rect(70, 70, 10, 10)]
    );
}

#[test]
fn a_frame_changing_nothing_leaves_an_old_buffer_behind_until_one_does() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    frame(&mut tracker, &[solid(id, rect(0, 0, 10, 10), 1.0)]);
    let moved = [solid(id, rect(20, 0, 10, 10), 1.0)];
    frame(&mut tracker, &moved);
    let same = tracker.changed_frame(moved.to_vec(), Size::from(SIZE), 2, CLEAR);
    assert_eq!(same.damage, [], "drawn though nothing changed");
    let again = [solid(id, rect(40, 0, 10, 10), 1.0)];
    let mut damage = tracker
        .changed_frame(again.to_vec(), Size::from(SIZE), 2, CLEAR)
        .damage;
    damage.sort_by_key(|rect| rect.loc.x);
    assert_eq!(
        damage,
        vec![rect(0, 0, 10, 10), rect(20, 0, 10, 10), rect(40, 0, 10, 10)]
    );
}

#[test]
fn an_old_buffer_gets_the_damage_of_every_frame_since_it_showed() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    frame(&mut tracker, &[solid(id, rect(0, 0, 10, 10), 1.0)]);
    frame(&mut tracker, &[solid(id, rect(20, 0, 10, 10), 1.0)]);
    let last = [solid(id, rect(40, 0, 10, 10), 1.0)];
    let drawn = tracker.frame(last.to_vec(), Size::from(SIZE), 2, CLEAR);
    let mut damage = drawn.damage;
    damage.sort_by_key(|rect| rect.loc.x);
    assert_eq!(
        damage,
        vec![rect(0, 0, 10, 10), rect(20, 0, 10, 10), rect(40, 0, 10, 10)]
    );
    let drawn = tracker.frame(last.to_vec(), Size::from(SIZE), 9, CLEAR);
    assert_eq!(drawn.damage, whole(), "older than kept");
}

#[test]
fn a_new_size_or_clear_colour_draws_everything() {
    let mut tracker = Tracker::default();
    let elements = [solid(Id::new(), rect(0, 0, 10, 10), 1.0)];
    frame(&mut tracker, &elements);
    let drawn = tracker.frame(elements.to_vec(), Size::from(SIZE), 1, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(drawn.damage, whole());
    let drawn = tracker.frame(
        elements.to_vec(),
        Size::from((50, 50)),
        1,
        [1.0, 1.0, 1.0, 1.0],
    );
    assert_eq!(drawn.damage, vec![rect(0, 0, 50, 50)]);
}

#[test]
fn the_same_element_drawn_twice_is_followed_as_two() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    frame(
        &mut tracker,
        &[
            solid(id, rect(0, 0, 10, 10), 1.0),
            solid(id, rect(50, 50, 10, 10), 1.0),
        ],
    );
    assert_eq!(
        frame(
            &mut tracker,
            &[
                solid(id, rect(0, 0, 10, 10), 1.0),
                solid(id, rect(60, 50, 10, 10), 1.0)
            ]
        )
        .len(),
        2,
        "only the second instance moved"
    );
}

#[test]
fn damage_that_overlaps_is_drawn_over_once() {
    let mut tracker = Tracker::default();
    let moving = Id::new();
    frame(&mut tracker, &[solid(moving, rect(10, 10, 30, 30), 1.0)]);
    let damage = frame(&mut tracker, &[solid(moving, rect(20, 20, 30, 30), 1.0)]);
    for (index, a) in damage.iter().enumerate() {
        for b in &damage[index + 1..] {
            assert!(!a.overlaps(*b), "{a:?} and {b:?} overlap");
        }
    }
    let area: i32 = damage.iter().map(|rect| rect.size.w * rect.size.h).sum();
    assert_eq!(
        area,
        30 * 30 * 2 - 20 * 20,
        "the old and the new place, once"
    );
}

#[test]
fn idle_third_slot_replays_only_accumulated_damage_past_kept_frames() {
    let mut tracker = Tracker::default();
    let bg = Id::new();
    let caret = Id::new();
    let size = Size::from(SIZE);
    // Prime all three swapchain slots once.
    for slot in 0..3 {
        let drawn = tracker.slot_frame(
            vec![
                solid(caret, rect(10, 10, 4, 16), 1.0),
                opaque(solid(bg, rect(0, 0, 100, 100), 0.5)),
            ],
            size,
            slot,
            true,
            CLEAR,
        );
        assert_eq!(drawn.damage, whole());
    }
    // Ping-pong slots 0 and 1 for 12 frames (well past KEPT_FRAMES=4)
    // toggling only the small caret rect.
    for step in 0..12 {
        let slot = step % 2;
        let color = if step % 2 == 0 { 0.2 } else { 0.8 };
        let drawn = tracker.changed_slot_frame(
            vec![
                solid(caret, rect(10, 10, 4, 16), color),
                opaque(solid(bg, rect(0, 0, 100, 100), 0.5)),
            ],
            size,
            slot,
            false,
            CLEAR,
        );
        assert_eq!(drawn.damage, vec![rect(10, 10, 4, 16)]);
    }
    // Acquiring the long-idle third slot (slot 2) redraws only the caret rect.
    let drawn = tracker.changed_slot_frame(
        vec![
            solid(caret, rect(10, 10, 4, 16), 0.9),
            opaque(solid(bg, rect(0, 0, 100, 100), 0.5)),
        ],
        size,
        2,
        false,
        CLEAR,
    );
    assert_eq!(drawn.damage, vec![rect(10, 10, 4, 16)]);
}

#[test]
fn changing_an_elements_hole_or_reach_emits_damage() {
    let mut tracker = Tracker::default();
    let id = Id::new();
    let mut elem = solid(id, rect(0, 0, 40, 40), 1.0);
    elem.hole = Some(rect(10, 10, 20, 20));
    frame(&mut tracker, std::slice::from_ref(&elem));

    let mut resized_hole = elem.clone();
    resized_hole.hole = Some(rect(12, 12, 16, 16));
    assert!(!resized_hole.same_as(&elem));
    assert_eq!(
        frame(&mut tracker, std::slice::from_ref(&resized_hole)),
        vec![rect(0, 0, 40, 40)]
    );

    let mut no_hole = resized_hole.clone();
    no_hole.hole = None;
    assert_eq!(
        frame(&mut tracker, std::slice::from_ref(&no_hole)),
        vec![rect(0, 0, 40, 40)]
    );
    assert_eq!(frame(&mut tracker, std::slice::from_ref(&no_hole)), []);

    let mut with_reach = no_hole.clone();
    with_reach.reach = 8;
    assert!(!with_reach.same_as(&no_hole));
    assert_eq!(
        frame(&mut tracker, std::slice::from_ref(&with_reach)),
        vec![rect(0, 0, 40, 40)]
    );
}

#[test]
fn dual_texture_secondary_history_change_damages_only_affected_region() {
    use crate::{
        geometry::{Buffer, Point, Transform},
        gpu::programs::glass,
        scene::{Content, Draw, History, Input, Sampled, tests::Picture},
    };
    use std::rc::Rc;

    let primary_history = Rc::new(History::default());
    let secondary_history = Rc::new(History::default());
    let id = Id::new();
    let make = || {
        let sampled = |picture: Picture, history: &Rc<History>| Sampled {
            src: Rectangle::from_size(Size::from((f64::from(picture.1.0), f64::from(picture.1.1)))),
            image: picture,
            transform: Transform::Normal,
            content: Some(Content::of(history)),
        };
        Element::new(
            id,
            rect(20, 10, 100, 80),
            Draw::Effect {
                shader: &glass::SHADER,
                params: Rc::from([0u8; 160]),
                input: Input::DualTexture {
                    primary: sampled(Picture(1, (50, 40)), &primary_history),
                    secondary: sampled(Picture(2, (100, 80)), &secondary_history),
                },
            },
        )
    };

    let mut tracker = Tracker::default();
    let output = Size::from((200, 200));
    let _ = tracker.frame(vec![make()], output, 0, CLEAR);
    assert_eq!(
        tracker.frame(vec![make()], output, 1, CLEAR).damage,
        Vec::<Rect>::new()
    );

    secondary_history.changed(vec![Rectangle::<i32, Buffer>::new(
        Point::from((12, 16)),
        Size::from((10, 8)),
    )]);
    let drawn = tracker.frame(vec![make()], output, 1, CLEAR);
    assert_eq!(drawn.damage, vec![rect(32, 26, 10, 8)]);
}

#[test]
fn frame_damage_is_shaped_before_storing_so_scrolled_history_does_not_explode() {
    let mut tracker = Tracker::default();
    let output = Size::from((1000, 800));
    let sidebar = Id::new();
    let bg = Id::new();
    let items: Vec<Id> = (0..180).map(|_| Id::new()).collect();
    let scene_at = |offset: i32| {
        let mut elements = Vec::with_capacity(items.len() + 2);
        for (i, &id) in items.iter().enumerate() {
            let y = 60 + i32::try_from(i).expect("small item index") * 4 + offset;
            elements.push(solid(id, rect(300, y, 650, 12), 0.7));
        }
        elements.push(opaque(solid(sidebar, rect(0, 0, 260, 800), 0.2)));
        elements.push(opaque(solid(bg, rect(0, 0, 1000, 800), 0.1)));
        elements
    };

    let _ = tracker.slot_frame(scene_at(0), output, 0, true, CLEAR);
    let _ = tracker.slot_frame(scene_at(0), output, 1, true, CLEAR);

    let scroll1 = tracker
        .changed_slot_frame(scene_at(8), output, 0, false, CLEAR)
        .damage;
    let last = tracker.last_damage().expect("stored frame damage");
    assert!(
        last.len() <= MAX_RECTS,
        "stored last_damage must be shaped, got {} rects",
        last.len()
    );
    assert!(
        last.iter().all(|r| r.loc.x >= 260),
        "scrolled viewport damage must not spill into untouched sidebar: {last:?}"
    );
    assert!(
        scroll1.iter().all(|r| r.loc.x >= 260),
        "slot 0 scroll damage must exclude untouched sidebar: {scroll1:?}"
    );

    // Frame 2 into slot 1 combines frame 1's stored damage and frame 2's damage;
    // with unshaped history (>256 raw rects), this used to overflow and damage the
    // untouched sidebar / full window.
    let scroll2 = tracker
        .changed_slot_frame(scene_at(16), output, 1, false, CLEAR)
        .damage;
    let last2 = tracker.last_damage().expect("second frame damage");
    assert!(
        last2.len() <= MAX_RECTS,
        "stored second frame damage must be shaped, got {} rects",
        last2.len()
    );
    assert!(
        scroll2.iter().all(|r| r.loc.x >= 260),
        "slot 1 replay damage must stay inside scrolled viewport: {scroll2:?}"
    );
    let summed: i64 = last2
        .iter()
        .map(|r| i64::from(r.size.w) * i64::from(r.size.h))
        .sum();
    assert!(
        summed <= i64::from(700) * i64::from(750),
        "shaped damage area must not exceed scrolled region (got {summed})"
    );
}
