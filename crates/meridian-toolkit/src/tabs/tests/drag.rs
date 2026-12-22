use meridian_canvas::{Channel, Curve, Edit};
use meridian_motion::Spring;
use meridian_text::Typesetter;

use super::super::{TabItem, tab_bar_items};
use super::{assert_tab_bar_glass_count, collect_tab_glass, find_tabs, group_x, sent_opacity};
use crate::{
    draw::{Ids, drawn, drawn_with},
    input::{Fingers, Frame},
    seat::Input,
    tree::{Node, Place},
    view::{Finger, Modifiers, View},
};

#[test]
fn keyed_tabs_spring_shuffle_and_recess_dragged_slot_preserving_width() {
    fn tab_row(node: &Node<usize>) -> &[Node<usize>] {
        &node.children[0].children[0].children[0].children
    }

    let make = |order: &[(&str, u64)], dragged: Option<usize>| -> View<usize> {
        let items = order.iter().map(|&(title, id)| TabItem::new(title).key(id));
        tab_bar_items(items, 0, |i| i, |i| 100 + i)
            .on_move(|i, _| 200 + i, |i| 300 + i)
            .dragged(dragged)
            .into()
    };

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 600.0,
        height: 50.0,
    };
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut root = Node::new(make(&[("Alpha", 10), ("Beta", 20), ("Gamma", 30)], None));
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let initial_groups: Vec<_> = tab_row(&root)
        .iter()
        .map(|n| {
            (
                n.key,
                n.sent.group.as_ref().map(|(id, _)| *id),
                n.place.width,
            )
        })
        .collect();
    assert_eq!(initial_groups.len(), 3);

    let mut gone = Vec::new();
    root.update(
        make(&[("Beta", 20), ("Alpha", 10), ("Gamma", 30)], Some(1)),
        &mut gone,
    );
    edits.clear();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let moved_row = tab_row(&root);
    assert_eq!(
        moved_row[0].sent.group.as_ref().map(|(id, _)| *id),
        initial_groups[1].1,
        "Beta must keep its node and canvas group across reorder"
    );
    assert_eq!(
        moved_row[1].sent.group.as_ref().map(|(id, _)| *id),
        initial_groups[0].1,
        "Alpha must keep its node and canvas group across reorder"
    );
    assert!(
        (moved_row[1].place.width - initial_groups[1].2).abs() < 1e-3,
        "recessed dragged tab slot must preserve exact slot width: got {}, expected {}",
        moved_row[1].place.width,
        initial_groups[1].2
    );

    let beta_group = initial_groups[1].1.expect("beta group");
    let alpha_group = initial_groups[0].1.expect("alpha group");
    let swift = Spring::SWIFT.response as f32;
    for (name, group) in [("Beta", beta_group), ("Alpha", alpha_group)] {
        assert!(
            edits.iter().any(|edit| matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == group
                        && anim.channel == Channel::Translation
                        && matches!(anim.curve, Curve::Spring { response } if (response - swift).abs() < 1e-4)
            )),
            "{name} must glide on Spring::SWIFT Translation after keyed reorder"
        );
    }

    let slot_capsule = &moved_row[1].children[0];
    let slot_face = &slot_capsule.children[0];
    assert!(
        (slot_face.look.opacity - 1.0).abs() < f32::EPSILON,
        "in-bar dragged tab stays visible inside its slot with no phantom placeholder"
    );
}

fn assert_dragged_tab_lens<M>(dragged_pill: &Node<M>, styled: &meridian_style::Style) {
    let expected_shadow = crate::controls::cast(styled.lens().depth);
    assert!(
        matches!(
            &dragged_pill.sent.shadow,
            Some((_, meridian_canvas::NodeData::Shadow(shadow)))
                if (shadow.blur - expected_shadow.blur).abs() < 1e-4
                    && shadow
                        .color
                        .iter()
                        .zip(expected_shadow.color)
                        .all(|(a, b)| (a - b).abs() < 1e-4)
        ),
        "in-bar dragged tab must lift into the drag lens shadow"
    );
    assert!(
        matches!(
            &dragged_pill.sent.group,
            Some((_, meridian_canvas::NodeData::Group(group)))
                if group.scale.x > 1.0 && group.scale.y > 1.0
        ),
        "in-bar dragged tab must keep drag lens lift scale"
    );
}

fn assert_in_bar_tab_drag(app_glass: bool) {
    use std::time::{Duration, Instant};

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 600.0,
        height: 50.0,
    };
    let styled = meridian_style::Style::new(meridian_style::Choices {
        app: true,
        glass: true,
        glass_apps: app_glass,
        ..meridian_style::Choices::default()
    });
    let make = |dragged: Option<usize>| -> View<usize> {
        let items = [
            TabItem::new("Alpha").key(10_u64),
            TabItem::new("Beta").key(20_u64),
            TabItem::new("Gamma").key(30_u64),
        ];
        let bar: View<usize> = tab_bar_items(items, 0, |i| i, |i| 100 + i)
            .on_move(|i, _| 200 + i, |i| 300 + i)
            .dragged(dragged)
            .on_detach(|i| 400 + i)
            .into();
        bar.styled_in(&styled)
    };
    let mut root = Node::new(make(None));
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let expected_glass = if app_glass { 3 } else { 0 };
    assert_tab_bar_glass_count(
        &root,
        &styled,
        expected_glass,
        "tab_bar at rest must emit Tier::Bar glass per tab iff app_glass is on",
    );

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let start = (tabs[0].0.x + 24.0, tabs[0].0.y + 14.0);
    let initial_x = group_x(&root.children[0].children[0].children[0].children[0]);

    let mut fingers = Fingers::default();
    let t0 = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: start.0,
            y: start.1,
            keys: Modifiers::default(),
        },
        t0,
        t0,
        &mut told,
        &mut lifts,
    );
    fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: start.0 + 70.0,
            y: start.1,
        },
        t0 + Duration::from_millis(16),
        t0 + Duration::from_millis(16),
        &mut told,
        &mut lifts,
    );
    assert_eq!(lifts.len(), 0, "in-bar drag must not detach early");
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    root.update(make(Some(0)), &mut Vec::new());
    root.allocate(area, &mut typesetter);
    fingers.mark(&mut root);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let tab_row = &root.children[0].children[0].children[0];
    let dragged_slot = &tab_row.children[0];
    let dragged_pill = &dragged_slot.children[0];
    let dragged_face = &dragged_pill.children[0];
    let dragged_group = dragged_slot.sent.group.as_ref().map(|(id, _)| *id);
    assert_eq!(tab_row.sent.children.last().copied(), dragged_group);
    assert!((sent_opacity(dragged_slot) - 1.0).abs() < f32::EPSILON);
    assert!((sent_opacity(dragged_face) - 1.0).abs() < f32::EPSILON);
    assert!(group_x(dragged_slot) > initial_x + 40.0);

    assert_tab_bar_glass_count(&root, &styled, expected_glass, "in-bar drag glass count");
    if app_glass {
        assert_dragged_tab_lens(dragged_pill, &styled);
    }

    assert_tab_tear_off_is_solid(&mut fingers, &mut root, &styled, start, t0);
}

fn assert_tab_tear_off_is_solid(
    fingers: &mut Fingers,
    root: &mut Node<usize>,
    styled: &meridian_style::Style,
    start: (f32, f32),
    t0: std::time::Instant,
) {
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    let when = t0 + std::time::Duration::from_millis(32);
    let moved = Input::Moved {
        by: Finger::Pointer,
        x: start.0 + 70.0,
        y: start.1 + 72.0,
    };
    fingers.take(root, &moved, when, when, &mut told, &mut lifts);
    assert_eq!(lifts.len(), 1, "crossing tear-off threshold must lift");
    let preview = (lifts[0].icon)(&lifts[0].lifting).styled_in(styled);
    let preview_root = drawn(preview, 220.0, 50.0);
    let mut preview_glass = Vec::new();
    collect_tab_glass(&preview_root, &mut preview_glass);
    assert_eq!(preview_glass.len(), 0, "tear-off preview must stay solid");
}

#[test]
fn in_bar_tab_drag_translates_actual_tab_with_frosted_glass_and_solid_tear_off() {
    assert_in_bar_tab_drag(true);
    assert_in_bar_tab_drag(false);
}
