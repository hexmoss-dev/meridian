use std::num::NonZeroU32;

use meridian_canvas::{
    Animation, Border, Cap, Channel, Curve, Decoder, Edit, Effect, FillRule, Icon, Image, ImageId,
    Invalid, Join, NodeData, NodeId, Paint, Path, PathElement, Point, Rect, Rectangle, Stroke,
    Transform, Tree,
};

fn id(n: u32) -> NodeId {
    NodeId(NonZeroU32::new(n).expect("not 0"))
}

fn encode(edits: &[Edit]) -> Vec<u8> {
    let mut out = Vec::new();
    for edit in edits {
        edit.write(&mut out);
    }
    out
}

fn decode(bytes: &[u8]) -> Result<Vec<Edit>, meridian_canvas::Malformed> {
    Decoder::new(bytes).collect()
}

const RECT: Rect = Rect {
    x: 4.0,
    y: 8.0,
    width: 120.0,
    height: 48.0,
};

#[test]
fn recolor_channels_roundtrip_on_wire_and_validate_bounds() {
    let cases = [
        (Channel::BorderColor, 7u8, [0.1, 0.2, 0.3, 0.4]),
        (Channel::BottomColor, 8, [0.4, 0.3, 0.2, 0.1]),
        (Channel::SuccessColor, 9, [0.2, 0.8, 0.3, 1.0]),
        (Channel::WarningColor, 10, [0.9, 0.7, 0.1, 1.0]),
        (Channel::ErrorColor, 11, [0.9, 0.2, 0.2, 1.0]),
    ];
    for (channel, byte, target) in cases {
        let edit = Edit::Animate(Animation {
            node: id(1),
            channel,
            target,
            velocity: None,
            curve: Curve::Spring { response: 0.33 },
            cookie: 11,
        });
        let wire = encode(std::slice::from_ref(&edit));
        assert_eq!(wire[0], 5);
        assert_eq!(wire[5], byte, "{channel:?} wire byte mismatch");
        assert_eq!(decode(&wire).expect("decode channel"), [edit]);

        let out_of_bounds = Edit::Animate(Animation {
            node: id(1),
            channel,
            target: [1.5, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Spring { response: 0.33 },
            cookie: 0,
        });
        assert_eq!(
            decode(&encode(std::slice::from_ref(&out_of_bounds)))
                .expect_err("out of bounds share rejected")
                .what,
            "a share is not from 0 to 1"
        );
    }
    assert_eq!(
        Channel::RECOLOR,
        [
            Channel::Color,
            Channel::BorderColor,
            Channel::BottomColor,
            Channel::SuccessColor,
            Channel::WarningColor,
            Channel::ErrorColor,
        ]
    );
}

#[test]
fn rectangle_border_and_bottom_channels_animate_and_detect_option_transitions() {
    let mut tree = Tree::default();
    let mut effects = Vec::new();
    let plain_rect = Rectangle {
        rect: RECT,
        radii: [8.0; 4],
        color: [0.1, 0.1, 0.1, 1.0],
        bottom: None,
        border: None,
    };
    tree.apply(
        Edit::Node {
            id: id(1),
            node: NodeData::Rectangle(plain_rect),
        },
        &mut effects,
    )
    .expect("insert plain rect");
    assert_eq!(
        tree.apply(
            Edit::Animate(Animation {
                node: id(1),
                channel: Channel::BorderColor,
                target: [1.0; 4],
                velocity: None,
                curve: Curve::Spring { response: 0.3 },
                cookie: 0,
            }),
            &mut effects,
        ),
        Err(Invalid::Channel(1))
    );

    effects.clear();
    let adorned = Rectangle {
        bottom: Some([0.2, 0.2, 0.2, 1.0]),
        border: Some(Border {
            width: 1.0,
            color: [0.3, 0.3, 0.3, 1.0],
        }),
        ..plain_rect
    };
    tree.apply(
        Edit::Node {
            id: id(1),
            node: NodeData::Rectangle(adorned),
        },
        &mut effects,
    )
    .expect("add border and bottom");
    assert!(effects.contains(&Effect::Set {
        node: id(1),
        channel: Channel::BorderColor,
    }));
    assert!(effects.contains(&Effect::Set {
        node: id(1),
        channel: Channel::BottomColor,
    }));

    effects.clear();
    tree.apply(
        Edit::Animate(Animation {
            node: id(1),
            channel: Channel::BorderColor,
            target: [0.9, 0.8, 0.7, 0.5],
            velocity: None,
            curve: Curve::Spring { response: 0.3 },
            cookie: 1,
        }),
        &mut effects,
    )
    .expect("animate border color");
    tree.apply(
        Edit::Animate(Animation {
            node: id(1),
            channel: Channel::BottomColor,
            target: [0.8, 0.7, 0.6, 0.9],
            velocity: None,
            curve: Curve::Spring { response: 0.3 },
            cookie: 2,
        }),
        &mut effects,
    )
    .expect("animate bottom color");
    assert_eq!(
        tree.get(id(1)).unwrap().data.channel(Channel::BorderColor),
        Some([0.9, 0.8, 0.7, 0.5])
    );
    assert_eq!(
        tree.get(id(1)).unwrap().data.channel(Channel::BottomColor),
        Some([0.8, 0.7, 0.6, 0.9])
    );

    effects.clear();
    tree.apply(
        Edit::Node {
            id: id(1),
            node: NodeData::Rectangle(plain_rect),
        },
        &mut effects,
    )
    .expect("remove border and bottom");
    assert!(effects.contains(&Effect::Set {
        node: id(1),
        channel: Channel::BorderColor,
    }));
    assert!(effects.contains(&Effect::Set {
        node: id(1),
        channel: Channel::BottomColor,
    }));
}

#[test]
fn icon_palette_and_path_color_channels_animate() {
    let mut tree = Tree::default();
    let mut effects = Vec::new();
    let icon = NodeData::Icon(Icon {
        rect: RECT,
        names: vec!["dialog-information-symbolic".to_owned()],
        palette: [[0.1; 4], [0.2; 4], [0.3; 4], [0.4; 4]],
    });
    let stroked = NodeData::Path(Path {
        elements: vec![PathElement::Move(Point::default())],
        paint: Paint::Stroke(Stroke {
            width: 2.0,
            cap: Cap::Round,
            join: Join::Round,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            color: [0.2, 0.3, 0.4, 1.0],
        }),
    });
    let filled = NodeData::Path(Path {
        elements: vec![PathElement::Move(Point::default())],
        paint: Paint::Fill {
            rule: FillRule::NonZero,
            color: [0.5, 0.6, 0.7, 1.0],
        },
    });
    for (n, node) in [(1, icon), (2, stroked), (3, filled)] {
        tree.apply(Edit::Node { id: id(n), node }, &mut effects)
            .expect("insert node");
    }

    for (channel, expected) in [
        (Channel::SuccessColor, [0.1, 0.9, 0.2, 1.0]),
        (Channel::WarningColor, [0.9, 0.8, 0.1, 1.0]),
        (Channel::ErrorColor, [0.9, 0.1, 0.2, 1.0]),
    ] {
        tree.apply(
            Edit::Animate(Animation {
                node: id(1),
                channel,
                target: expected,
                velocity: None,
                curve: Curve::Spring { response: 0.3 },
                cookie: 0,
            }),
            &mut effects,
        )
        .expect("animate icon palette");
        assert_eq!(
            tree.get(id(1)).unwrap().data.channel(channel),
            Some(expected)
        );
    }

    for path_id in [2u32, 3] {
        let next = [0.9, 0.9, 0.9, 1.0];
        tree.apply(
            Edit::Animate(Animation {
                node: id(path_id),
                channel: Channel::Color,
                target: next,
                velocity: None,
                curve: Curve::Spring { response: 0.3 },
                cookie: 0,
            }),
            &mut effects,
        )
        .expect("animate path color");
        assert_eq!(
            tree.get(id(path_id)).unwrap().data.channel(Channel::Color),
            Some(next)
        );
    }
}

#[test]
fn tinted_image_roundtrips_opcode_28_and_animates_color_channel() {
    let untinted = Edit::Node {
        id: id(1),
        node: NodeData::Image(Image {
            rect: RECT,
            image: ImageId(2),
            source: None,
            radii: [0.0; 4],
            blocks: 0,
            transform: Transform::Normal,
            tint: None,
        }),
    };
    let untinted_wire = encode(std::slice::from_ref(&untinted));
    assert_eq!(untinted_wire[0], 22, "untinted images keep opcode 22");
    assert_eq!(decode(&untinted_wire).expect("decode untinted"), [untinted.clone()]);

    let tinted = Edit::Node {
        id: id(2),
        node: NodeData::Image(Image {
            rect: RECT,
            image: ImageId(2),
            source: None,
            radii: [0.0; 4],
            blocks: 0,
            transform: Transform::Normal,
            tint: Some([0.1, 0.2, 0.3, 0.9]),
        }),
    };
    let tinted_wire = encode(std::slice::from_ref(&tinted));
    assert_eq!(tinted_wire[0], 28, "tinted images use opcode 28");
    assert_eq!(decode(&tinted_wire).expect("decode tinted"), [tinted.clone()]);

    let bad_tint = Edit::Node {
        id: id(2),
        node: NodeData::Image(Image {
            rect: RECT,
            image: ImageId(2),
            source: None,
            radii: [0.0; 4],
            blocks: 0,
            transform: Transform::Normal,
            tint: Some([1.5, 0.0, 0.0, 1.0]),
        }),
    };
    assert_eq!(
        decode(&encode(std::slice::from_ref(&bad_tint)))
            .expect_err("out-of-range tint rejected")
            .what,
        "a share is not from 0 to 1"
    );

    let mut tree = Tree::default();
    let mut effects = Vec::new();
    tree.apply(untinted, &mut effects).expect("insert untinted");
    tree.apply(tinted, &mut effects).expect("insert tinted");

    assert_eq!(
        tree.apply(
            Edit::Animate(Animation {
                node: id(1),
                channel: Channel::Color,
                target: [1.0; 4],
                velocity: None,
                curve: Curve::Spring { response: 0.3 },
                cookie: 0,
            }),
            &mut effects,
        ),
        Err(Invalid::Channel(1))
    );

    let dark_ink = [0.09, 0.1, 0.11, 0.88];
    tree.apply(
        Edit::Animate(Animation {
            node: id(2),
            channel: Channel::Color,
            target: dark_ink,
            velocity: None,
            curve: Curve::Spring { response: 0.3 },
            cookie: 0,
        }),
        &mut effects,
    )
    .expect("animate tinted image color");
    assert_eq!(
        tree.get(id(2)).unwrap().data.channel(Channel::Color),
        Some(dark_ink)
    );
}
