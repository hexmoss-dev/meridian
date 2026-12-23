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
