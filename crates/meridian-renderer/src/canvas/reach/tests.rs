use std::num::NonZeroU32;

use meridian_canvas::{Edit, Point as At, Rectangle as Filled};

use super::*;

fn id(number: u32) -> NodeId {
    NodeId(NonZeroU32::new(number).expect("non-zero node id"))
}

fn model_with(group: Group, rect: Rect) -> Model {
    let mut model = Model::default();
    let mut effects = Vec::new();
    for edit in [
        Edit::Node {
            id: id(1),
            node: NodeData::Group(group),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Filled {
                rect,
                radii: [0.0; 4],
                color: [1.0, 0.0, 0.0, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2)],
        },
        Edit::Root(Some(id(1))),
    ] {
        model.tree.apply(edit, &mut effects).expect("edit applied");
    }
    model
}

#[test]
fn turned_group_reach_covers_rotated_corners() {
    let group = Group {
        translation: At { x: 160.0, y: 120.0 },
        pivot: At { x: 0.0, y: 0.0 },
        turn: 90.0,
        ..Group::default()
    };
    let rect = Rect {
        x: -40.0,
        y: -100.0,
        width: 40.0,
        height: 40.0,
    };
    let model = model_with(group, rect);
    let reach = Reach::new(&model, Instant::now())
        .of(id(1))
        .expect("turned group reach");
    assert!((reach.x - 219.0).abs() <= 1.5, "got {reach:?}");
    assert!((reach.y - 79.0).abs() <= 1.5, "got {reach:?}");
    assert!((reach.width - 42.0).abs() <= 1.5, "got {reach:?}");
    assert!((reach.height - 42.0).abs() <= 1.5, "got {reach:?}");

    let stretched = Group {
        scale: At { x: 2.0, y: 1.0 },
        pivot: At { x: 0.0, y: 0.0 },
        turn: 90.0,
        ..Group::default()
    };
    let square = Rect {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let stretched_model = model_with(stretched, square);
    let stretched_reach = Reach::new(&stretched_model, Instant::now())
        .of(id(1))
        .expect("stretched turned group reach");
    assert!(
        stretched_reach.height >= 20.0,
        "non-uniform scale must apply before rotation: {stretched_reach:?}"
    );
}

fn moving_model(start: Instant) -> Model {
    use meridian_canvas::{Animation, Channel, Curve};

    use super::super::model::Pace;

    let mut bytes = Vec::new();
    for edit in [
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(3),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 40.0,
                    height: 30.0,
                },
                radii: [0.0; 4],
                color: [1.0, 0.0, 0.0, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Children {
            group: id(2),
            children: vec![id(3)],
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2)],
        },
        Edit::Root(Some(id(1))),
        Edit::Animate(Animation {
            node: id(2),
            channel: Channel::Translation,
            target: [50.0, 25.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Spring { response: 0.3 },
            cookie: 0,
        }),
    ] {
        edit.write(&mut bytes);
    }
    let mut model = Model::default();
    let (started, refused) = model.apply(&bytes, start, Pace::default());
    assert!(started && refused.is_none());
    model
}

#[test]
fn moving_group_reach_memoizes_within_frame_without_writing_static_cache() {
    use std::time::Duration;

    let start = Instant::now();
    let mid = start + Duration::from_millis(50);
    let model = moving_model(start);
    let reach = Reach::new(&model, mid);
    let first_root = reach.of(id(1));
    let second_root = reach.of(id(1));
    let first_child = reach.of(id(2));
    let second_child = reach.of(id(2));

    let fresh = Reach::new(&model, mid);
    assert!(first_root.is_some());
    assert_eq!(first_root, second_root);
    assert_eq!(first_child, second_child);
    assert_eq!(first_root, fresh.of(id(1)));
    assert_eq!(first_child, fresh.of(id(2)));
    assert_eq!(reach.moving_reach.borrow().get(&id(1)), Some(&first_root));
    assert_eq!(reach.moving_reach.borrow().get(&id(2)), Some(&first_child));
    assert!(!reach.moving_reach.borrow().contains_key(&id(3)));

    let static_cached = |n| model.tree.get(id(n)).expect("node").attached.reach.get();
    assert!(static_cached(1).is_none());
    assert!(static_cached(2).is_none());
    assert!(static_cached(3).is_some());
}

#[test]
fn reach_scratch_reuses_allocations_and_fast_paths_static_trees() {
    use std::time::Duration;

    let now = Instant::now();
    let static_model = model_with(
        Group::default(),
        Rect {
            x: 4.0,
            y: 8.0,
            width: 32.0,
            height: 24.0,
        },
    );
    let static_reach = Reach::with_scratch(&static_model, now, ReachScratch::default());
    assert!(!static_reach.moves(id(1)));
    assert_eq!(
        static_reach.of(id(1)),
        Reach::new(&static_model, now).of(id(1))
    );
    let scratch = static_reach.into_scratch();
    assert_eq!(scratch.moving.capacity(), 0);
    assert_eq!(scratch.moving_reach.capacity(), 0);

    let animated = moving_model(now);
    let mid = now + Duration::from_millis(50);
    let first = Reach::with_scratch(&animated, mid, scratch);
    let expected = Reach::new(&animated, mid);
    assert_eq!(first.of(id(1)), expected.of(id(1)));
    assert_eq!(first.of(id(2)), expected.of(id(2)));
    assert!(first.moves(id(1)));
    assert!(first.moves(id(2)));
    assert!(!first.moves(id(3)));
    let scratch = first.into_scratch();
    assert!(scratch.moving.is_empty());
    assert!(scratch.moving_reach.is_empty());
    let moving_cap = scratch.moving.capacity();
    let reach_cap = scratch.moving_reach.capacity();
    assert!(moving_cap > 0);
    assert!(reach_cap > 0);

    let later = mid + Duration::from_millis(16);
    let second = Reach::with_scratch(&animated, later, scratch);
    let expected_later = Reach::new(&animated, later);
    assert_eq!(second.of(id(1)), expected_later.of(id(1)));
    assert_eq!(second.of(id(2)), expected_later.of(id(2)));
    let scratch = second.into_scratch();
    assert_eq!(scratch.moving.capacity(), moving_cap);
    assert_eq!(scratch.moving_reach.capacity(), reach_cap);

    let cleared = Reach::with_scratch(&static_model, later, scratch);
    assert!(!cleared.moves(id(1)));
    assert!(!cleared.moves(id(2)));
    assert_eq!(
        cleared.of(id(1)),
        Reach::new(&static_model, later).of(id(1))
    );
}

#[test]
fn reach_queries_handle_max_depth_and_stop_past_limit() {
    use meridian_canvas::{Glass, Sticky};

    let mut model = Model::default();
    let mut effects = Vec::new();
    let depth = u32::try_from(limits::DEPTH).expect("small");
    for n in 1..depth {
        model
            .tree
            .apply(
                Edit::Node {
                    id: id(n),
                    node: NodeData::Group(Group::default()),
                },
                &mut effects,
            )
            .expect("group node");
    }
    model
        .tree
        .apply(
            Edit::Node {
                id: id(depth),
                node: NodeData::Group(Group {
                    sticky: Some(Sticky {
                        top: 0.0,
                        until: 100.0,
                    }),
                    ..Group::default()
                }),
            },
            &mut effects,
        )
        .expect("sticky group at max depth");
    let glass_rect = Rect {
        x: 5.0,
        y: 6.0,
        width: 20.0,
        height: 10.0,
    };
    model
        .tree
        .apply(
            Edit::Node {
                id: id(depth + 1),
                node: NodeData::Glass(Glass {
                    rect: glass_rect,
                    ..Glass::default()
                }),
            },
            &mut effects,
        )
        .expect("leaf glass node");
    for n in 1..=depth {
        model
            .tree
            .apply(
                Edit::Children {
                    group: id(n),
                    children: vec![id(n + 1)],
                },
                &mut effects,
            )
            .expect("chain link");
    }
    model
        .tree
        .apply(Edit::Root(Some(id(1))), &mut effects)
        .expect("root");

    let reach = Reach::new(&model, Instant::now());
    assert_eq!(reach.of_at(id(1), limits::DEPTH + 1), None);
    assert!(!reach.sticks_at(id(1), limits::DEPTH + 1));
    assert!(!reach.has_glass_at(id(1), limits::DEPTH + 1));

    let margin = depth as f32;
    assert_eq!(
        reach.of(id(1)),
        Some(Rect {
            x: glass_rect.x - margin,
            y: glass_rect.y - margin,
            width: glass_rect.width + 2.0 * margin,
            height: glass_rect.height + 2.0 * margin,
        })
    );
    assert!(reach.sticks(id(1)));
    assert!(reach.has_glass(id(1)));
}
