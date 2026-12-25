use super::super::*;
use super::{CLEAR, SIZE, frame, opaque, solid, whole};
use crate::scene::tests::{Picture, rect};

#[test]
fn what_is_hidden_under_an_opaque_element_is_not_drawn_nor_damages() {
    let mut tracker = Tracker::default();
    let (top, under) = (Id::new(), Id::new());
    let cover = opaque(solid(top, rect(0, 0, 50, 50), 1.0));
    frame(
        &mut tracker,
        &[cover.clone(), solid(under, rect(10, 10, 10, 10), 1.0)],
    );
    assert_eq!(
        frame(
            &mut tracker,
            &[cover.clone(), solid(under, rect(10, 10, 10, 10), 0.2)]
        ),
        []
    );
    let alone = [cover];
    let drawn = tracker.frame(alone.to_vec(), Size::from(SIZE), 0, CLEAR);
    assert_eq!(drawn.draws.len(), 1);
    assert!(
        drawn
            .clear
            .iter()
            .all(|rect| rect.intersection(rect_cover()).is_none())
    );
}

fn rect_cover() -> Rect {
    rect(0, 0, 50, 50)
}

#[test]
fn an_opaque_element_gone_uncovers_what_it_hid() {
    let mut tracker = Tracker::default();
    let (top, under) = (Id::new(), Id::new());
    let below = solid(under, rect(10, 10, 10, 10), 1.0);
    frame(
        &mut tracker,
        &[opaque(solid(top, rect(0, 0, 50, 50), 1.0)), below.clone()],
    );
    let damage = frame(&mut tracker, &[below]);
    assert_eq!(damage, vec![rect(0, 0, 50, 50)]);
}

#[test]
fn each_element_is_drawn_bottom_first_only_where_damaged_and_visible() {
    let mut tracker = Tracker::default();
    let (top, under) = (Id::new(), Id::new());
    let cover = opaque(solid(top, rect(0, 0, 50, 100), 1.0));
    let below = solid(under, rect(0, 0, 100, 100), 0.5);
    let both = [cover, below];
    let drawn = tracker.frame(both.to_vec(), Size::from(SIZE), 0, CLEAR);
    assert_eq!(drawn.draws.len(), 2);
    assert_eq!(drawn.draws[0].0.id, under);
    assert_eq!(drawn.draws[0].1, [rect(50, 0, 50, 100)]);
    assert_eq!(drawn.draws[1].0.id, top);
}

#[test]
fn an_element_with_a_hole_is_drawn_only_around_it() {
    let mut tracker = Tracker::default();
    let mut rim = solid(Id::new(), rect(0, 0, 100, 100), 1.0);
    rim.hole = Some(rect(10, 10, 80, 80));
    let drawn = tracker.frame(vec![rim], Size::from(SIZE), 0, CLEAR);
    let (_, rects) = &drawn.draws[0];
    let covered: i32 = rects.iter().map(|rect| rect.size.w * rect.size.h).sum();
    assert_eq!(covered, 100 * 100 - 80 * 80, "{rects:?}");
    assert!(
        rects
            .iter()
            .all(|drawn| drawn.intersection(rect(10, 10, 80, 80)).is_none())
    );
}

#[test]
fn a_clipped_element_shows_damages_and_hides_only_within_its_clip() {
    let mut tracker = Tracker::default();
    let (top, under) = (Id::new(), Id::new());
    let clipped =
        |color| opaque(solid(top, rect(10, 10, 40, 40), color)).clipped(rect(30, 30, 50, 50));
    let below = solid(under, rect(0, 0, 100, 100), 0.5);
    frame(&mut tracker, &[clipped(1.0), below.clone()]);
    assert_eq!(
        frame(&mut tracker, &[clipped(0.2), below.clone()]),
        vec![rect(30, 30, 20, 20)]
    );
    let drawn = tracker.frame(vec![clipped(0.2), below], Size::from(SIZE), 0, CLEAR);
    let (_, over) = &drawn.draws[1];
    assert_eq!(*over, [rect(30, 30, 20, 20)]);
    let (_, under_drawn) = &drawn.draws[0];
    assert!(
        under_drawn
            .iter()
            .all(|rect| rect.intersection(rect_hidden()).is_none())
    );
    let shown: i32 = under_drawn
        .iter()
        .map(|rect| rect.size.w * rect.size.h)
        .sum();
    assert_eq!(shown, 100 * 100 - 20 * 20);
}

fn rect_hidden() -> Rect {
    rect(30, 30, 20, 20)
}

#[test]
fn too_many_rectangles_become_the_one_around_them() {
    let rects: Vec<Rect> = (0..40).map(|x| rect(x * 2, 0, 1, 1)).collect();
    assert_eq!(shaped(rects, rect(0, 0, 100, 100)), vec![rect(0, 0, 79, 1)]);
    let nested = vec![rect(0, 0, 10, 10), rect(2, 2, 3, 3)];
    assert_eq!(
        shaped(nested, rect(0, 0, 100, 100)),
        vec![rect(0, 0, 10, 10)]
    );
}

#[test]
fn any_number_of_rectangles_become_the_one_around_them_at_once() {
    let rects: Vec<Rect> = (0..100_000)
        .map(|at| rect(at % 1000 * 2, at / 1000 * 2, 1, 1))
        .collect();
    let started = std::time::Instant::now();
    let shaped = shaped(rects, rect(0, 0, 4000, 4000));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(shaped, vec![rect(0, 0, 1999, 199)]);
}

#[test]
fn thousands_of_small_opaque_elements_are_compared_at_once() {
    let mut tracker = Tracker::default();
    let elements: Vec<Element<Picture>> = (0..5000)
        .map(|at| opaque(solid(Id::new(), rect(at % 50 * 2, at / 50, 1, 1), 1.0)))
        .collect();
    let started = std::time::Instant::now();
    assert_eq!(frame(&mut tracker, &elements), whole());
    assert_eq!(frame(&mut tracker, &elements), Vec::new());
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn large_window_background_still_culls_occluded_elements_after_small_opaque_cap() {
    let mut tracker = Tracker::default();
    let size = Size::from((1000, 800));
    let mut elements: Vec<Element<Picture>> = (0..80)
        .map(|i| {
            opaque(solid(
                Id::new(),
                rect((i % 10) * 30 + 10, (i / 10) * 30 + 10, 20, 20),
                0.8,
            ))
        })
        .collect();
    let top_window = Id::new();
    let hidden_window = Id::new();
    let wallpaper = Id::new();
    elements.push(opaque(solid(top_window, rect(0, 0, 1000, 800), 0.2)));
    elements.push(opaque(solid(hidden_window, rect(0, 0, 1000, 800), 0.4)));
    elements.push(opaque(solid(wallpaper, rect(0, 0, 1000, 800), 0.6)));
    let drawn = tracker.frame(elements, size, 0, CLEAR);
    assert!(
        drawn.draws.iter().any(|(el, _)| el.id == top_window),
        "top window background must be drawn"
    );
    assert!(
        !drawn.draws.iter().any(|(el, _)| el.id == hidden_window),
        "occluded window below 80 small opaque widgets must stay culled"
    );
    assert!(
        !drawn.draws.iter().any(|(el, _)| el.id == wallpaper),
        "wallpaper below top opaque window must stay culled"
    );
    assert_eq!(
        tracker.last_opaque.len(),
        1,
        "large opaque window cover must prune all smaller rects it contains"
    );
}

fn crowd(count: usize) -> Vec<Element<Picture>> {
    (0..count)
        .map(|at| {
            let at = i32::try_from(at).unwrap();
            solid(Id::new(), rect(at % 90, at / 90 % 90, 10, 10), 1.0)
        })
        .collect()
}

#[test]
fn thousands_of_elements_restacked_are_compared_at_once() {
    let mut tracker = Tracker::default();
    let mut elements = crowd(20_000);
    frame(&mut tracker, &elements);
    elements.reverse();
    let started = std::time::Instant::now();
    let damage = frame(&mut tracker, &elements);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "compared in {:?}",
        started.elapsed()
    );
    assert_eq!(damage, [rect(0, 0, 99, 99)]);
}

#[test]
fn many_elements_restacked_damage_every_overlap_of_those_swapped() {
    let elements = crowd(400);
    let shown: Vec<Shown> = (0..elements.len())
        .map(|at| Shown {
            at,
            key: (elements[at].id, 0),
            counts: (None, None),
            visible: 0..0,
        })
        .collect();
    // The hundred at the bottom came to the top, every seventh shown
    // for the first time.
    let was: Vec<Option<usize>> = (0..elements.len())
        .map(|at| (at % 7 != 3).then_some((at + 300) % 400))
        .collect();
    let damage = reordered(&was, &elements, &shown);
    for (above, top) in elements.iter().enumerate() {
        for (below, under) in elements.iter().enumerate().skip(above + 1) {
            let (Some(top_was), Some(under_was)) = (was[above], was[below]) else {
                continue;
            };
            if under_was > top_was {
                continue;
            }
            let Some(overlap) = top.geometry.intersection(under.geometry) else {
                continue;
            };
            assert!(
                damage
                    .iter()
                    .any(|rect| rect.intersection(overlap) == Some(overlap)),
                "{overlap:?} of {above} over {below} not in {damage:?}"
            );
        }
    }
}

#[test]
fn tracker_reuses_visible_pool_across_culling_holes_reordering_and_removal() {
    let mut tracker = Tracker::default();
    let size = Size::from(SIZE);
    let top_id = Id::new();
    let mid_id = Id::new();
    let bg_id = Id::new();

    let mut rim = solid(top_id, rect(10, 10, 40, 40), 1.0);
    rim.hole = Some(rect(20, 20, 20, 20));
    let mid = opaque(solid(mid_id, rect(15, 15, 30, 30), 0.7));
    let bg = opaque(solid(bg_id, rect(0, 0, 100, 100), 0.2));

    let first = tracker.frame(vec![rim.clone(), mid.clone(), bg.clone()], size, 0, CLEAR);
    assert_eq!(first.damage, whole());
    assert_eq!(first.draws.len(), 3);
    assert_eq!(first.clear, []);
    let bg_area: i32 = first.draws[0].1.iter().map(|r| r.size.w * r.size.h).sum();
    assert_eq!(bg_area, 100 * 100 - 30 * 30);
    let rim_area: i32 = first.draws[2].1.iter().map(|r| r.size.w * r.size.h).sum();
    assert_eq!(rim_area, 40 * 40 - 20 * 20);
    let pool_len = tracker.visible_pool.len();
    let pool_cap = tracker.visible_pool.capacity();
    assert!(pool_len > 0);

    for _ in 0..5 {
        let idle =
            tracker.changed_frame(vec![rim.clone(), mid.clone(), bg.clone()], size, 1, CLEAR);
        assert!(idle.is_empty());
        assert_eq!(tracker.visible_pool.len(), pool_len);
        assert_eq!(tracker.visible_pool.capacity(), pool_cap);
    }

    let swapped = tracker.frame(vec![mid.clone(), rim.clone(), bg.clone()], size, 1, CLEAR);
    assert_ne!(swapped.damage, []);
    assert!(
        swapped
            .damage
            .iter()
            .all(|r| r.overlaps(rect(15, 15, 30, 30)))
    );

    let removed = tracker.frame(vec![bg], size, 1, CLEAR);
    assert_ne!(removed.damage, []);
    assert_eq!(removed.draws.len(), 1);
    assert_eq!(tracker.visible_pool.len(), 1);
    assert_eq!(tracker.visible_pool.capacity(), pool_cap);
}

#[test]
fn tracker_view_tracks_tight_damage_skips_offscreen_and_resets_cleanly() {
    let mut tracker = Tracker::default();
    let size = Size::from(SIZE);
    let inside_id = Id::new();
    let outside_id = Id::new();
    let view = View::normalized((25.0, 25.0).into(), 2.0, size).expect("2x centered view");

    let inside = opaque(solid(inside_id, rect(40, 40, 10, 10), 1.0));
    let outside = opaque(solid(outside_id, rect(0, 0, 10, 10), 0.5));
    let first = tracker.changed_frame_view(
        vec![inside.clone(), outside.clone()],
        size,
        0,
        CLEAR,
        Some(view),
    );
    assert_eq!(first.damage, whole());
    assert_eq!(
        first.draws.len(),
        1,
        "off-viewport element should be culled"
    );

    // Changing only an element outside the magnified viewport causes zero GPU work.
    let outside_changed = opaque(solid(outside_id, rect(0, 0, 12, 12), 0.7));
    let idle = tracker.changed_frame_view(
        vec![inside.clone(), outside_changed.clone()],
        size,
        1,
        CLEAR,
        Some(view),
    );
    assert!(
        idle.is_empty(),
        "off-viewport change should produce empty damage: {:?}",
        idle.damage
    );

    // Changing a small element inside the viewport produces tight magnified damage.
    let inside_moved = opaque(solid(inside_id, rect(42, 40, 10, 10), 1.0));
    let partial = tracker.changed_frame_view(
        vec![inside_moved.clone(), outside_changed.clone()],
        size,
        1,
        CLEAR,
        Some(view),
    );
    assert_eq!(partial.damage, [rect(30, 30, 24, 20)]);

    // Resetting back to 1.0x invalidates and redraws full screen cleanly.
    let reset =
        tracker.changed_frame_view(vec![inside_moved, outside_changed], size, 1, CLEAR, None);
    assert_eq!(reset.damage, whole());
}

#[test]
fn tracker_view_keeps_disjoint_damage_separate_and_culls_behind_opaque_viewport() {
    let mut tracker = Tracker::default();
    let size = Size::from((400, 200));
    let view = View::normalized((100.0, 50.0).into(), 4.0, size).expect("4x view");
    let (tl_id, br_id, mid_id, cover_id, behind_id, off_id) = (
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
        Id::new(),
    );
    // 4x view covers source [100..200, 50..100].
    let build = |color: f32| {
        vec![
            solid(mid_id, rect(145, 70, 10, 10), 1.0),
            solid(tl_id, rect(102, 52, 4, 4), color),
            solid(br_id, rect(192, 92, 4, 4), color),
            opaque(solid(cover_id, rect(90, 40, 120, 70), 0.5)),
            opaque(solid(behind_id, rect(0, 0, 400, 200), 0.2)),
            solid(off_id, rect(10, 10, 20, 20), 0.8),
        ]
    };

    let first = tracker.slot_frame_view(build(0.3), size, 0, true, CLEAR, Some(view));
    assert_eq!(first.damage, vec![rect(0, 0, 400, 200)]);
    assert_eq!(
        first.draws.len(),
        4,
        "elements outside or occluded behind the zoomed viewport are culled"
    );
    assert!(
        !first
            .draws
            .iter()
            .any(|(el, _)| el.id == behind_id || el.id == off_id)
    );

    let partial = tracker.changed_slot_frame_view(build(0.9), size, 0, false, CLEAR, Some(view));
    assert_eq!(partial.damage.len(), 2, "disjoint updates stay disjoint");
    let dmg_area: i32 = partial.damage.iter().map(|r| r.size.w * r.size.h).sum();
    assert_eq!(dmg_area, 16 * 16 * 2);
    assert!(
        !partial.draws.iter().any(|(el, _)| el.id == mid_id),
        "unchanged middle element between disjoint rects must not be redrawn"
    );
    let draw_area: i32 = partial
        .draws
        .iter()
        .flat_map(|(_, rs)| rs.iter())
        .map(|r| r.size.w * r.size.h)
        .sum();
    assert_eq!(draw_area, 4 * 4 * 2 * 2);

    // Panning to a shifted view uses the reset path and re-culls for the updated viewport.
    let panned_view = View::normalized((105.0, 52.0).into(), 4.0, size).expect("panned view");
    let panned =
        tracker.changed_slot_frame_view(build(0.9), size, 0, false, CLEAR, Some(panned_view));
    assert_eq!(panned.damage, vec![rect(0, 0, 400, 200)]);
    assert_eq!(panned.draws.len(), 4);
}

#[test]
fn tracker_pools_draw_rects_across_elements_and_reuses_pool_across_frames() {
    let mut tracker = Tracker::default();
    let size = Size::from((200, 200));
    let ids: Vec<Id> = (0..32).map(|_| Id::new()).collect();
    let build = |shade: f32| -> Vec<Element<Picture>> {
        ids.iter()
            .enumerate()
            .map(|(i, &id)| {
                let col = i32::try_from(i % 8).expect("col");
                let row = i32::try_from(i / 8).expect("row");
                solid(id, rect(col * 20, row * 20, 12, 12), shade)
            })
            .collect()
    };

    let first = tracker.frame(build(0.4), size, 0, CLEAR);
    assert_eq!(first.draws.len(), 32);
    let pool_base = first.draws[0].1.as_ptr();
    for pair in first.draws.windows(2) {
        let end = pair[0].1.as_ptr().wrapping_add(pair[0].1.len());
        assert_eq!(
            end,
            pair[1].1.as_ptr(),
            "per-element draw rects must share one contiguous pool on Tracker"
        );
    }

    let second = tracker.frame(build(0.8), size, 0, CLEAR);
    assert_eq!(second.draws.len(), 32);
    assert_eq!(
        second.draws[0].1.as_ptr(),
        pool_base,
        "Tracker must reuse its draw-rect pool across frames without reallocating"
    );
}

#[test]
fn tracker_reuses_held_scratch_and_drops_culled_held_immediately() {
    use std::cell::Cell;
    use std::os::fd::BorrowedFd;
    use std::rc::Rc;

    struct Tracked(Rc<Cell<bool>>);
    impl meridian_vulkan::Fenced for Tracked {
        fn fenced(&self, _: BorrowedFd<'_>) -> bool {
            true
        }
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    let mut tracker = Tracker::default();
    let size = Size::from(SIZE);
    let top_dropped = Rc::new(Cell::new(false));
    let culled_dropped = Rc::new(Cell::new(false));

    let cover_id = Id::new();
    let mut cover = opaque(solid(cover_id, rect(0, 0, 100, 100), 1.0));
    cover.held = Some(Held::new(Tracked(Rc::clone(&top_dropped))));
    let mut hidden = solid(Id::new(), rect(10, 10, 20, 20), 0.5);
    hidden.held = Some(Held::new(Tracked(Rc::clone(&culled_dropped))));

    let drawn = tracker.frame(vec![cover, hidden], size, 0, CLEAR);
    assert_eq!(drawn.held.len(), 1);
    assert!(!top_dropped.get(), "visible held must stay alive in Drawn");
    assert!(
        culled_dropped.get(),
        "culled held must drop immediately without remaining in held_scratch"
    );
    drop(drawn);
    assert!(top_dropped.get());
    let warm_cap = tracker.held_scratch.capacity();
    assert!(warm_cap >= 2);
    assert!(tracker.held_scratch.is_empty());

    let idle_dropped = Rc::new(Cell::new(false));
    let mut same = opaque(solid(cover_id, rect(0, 0, 100, 100), 1.0));
    same.held = Some(Held::new(Tracked(Rc::clone(&idle_dropped))));
    let idle = tracker.changed_frame(vec![same], size, 1, CLEAR);
    assert!(idle.is_empty());
    assert!(
        idle_dropped.get(),
        "unchanged frame must drop unused held immediately"
    );
    assert_eq!(tracker.held_scratch.capacity(), warm_cap);
}

#[test]
fn tracker_frame_within_clips_damage_draws_and_clear_to_within() {
    let mut tracker = Tracker::default();
    let size = Size::from((200, 200));
    let within = rect(50, 50, 100, 100);
    let inside_id = Id::new();
    let outside_id = Id::new();
    let elements = vec![
        solid(inside_id, rect(40, 60, 40, 40), 0.5),
        solid(outside_id, rect(0, 0, 20, 20), 0.5),
    ];

    let (drawn, skipped) = tracker.frame_within(elements, size, 0, CLEAR, within);
    assert!(skipped);
    assert_eq!(drawn.damage, vec![within]);
    assert_eq!(drawn.draws.len(), 1);
    assert_eq!(drawn.draws[0].0.id, inside_id);
    assert_eq!(drawn.draws[0].1, [rect(50, 60, 30, 40)]);
    assert_eq!(drawn.clear, vec![within]);
}
