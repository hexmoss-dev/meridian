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

fn assert_dragged_tab_flat<M>(dragged_pill: &Node<M>) {
    assert_eq!(
        dragged_pill.look.held_lens, None,
        "in-bar dragged tab must not attach a held drag lens"
    );
    assert!(
        dragged_pill.sent.shadow.is_none(),
        "in-bar dragged tab must not emit a drop shadow"
    );
    assert!(
        matches!(
            &dragged_pill.sent.group,
            Some((_, meridian_canvas::NodeData::Group(group)))
                if (group.scale.x - 1.0).abs() < 1e-4 && (group.scale.y - 1.0).abs() < 1e-4
        ),
        "in-bar dragged tab must stay at 1.0 scale with no popup zoom"
    );
}

fn assert_in_bar_tab_drag(app_glass: bool, motion_style: meridian_motion::MotionStyle) {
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
        motion_style,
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
    assert_dragged_tab_flat(dragged_pill);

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
    assert!(
        preview_root.sent.shadow.is_none(),
        "tear-off preview must not cast a drop shadow"
    );
}

#[test]
fn in_bar_tab_drag_stays_flat_across_all_motion_presets_with_solid_tear_off() {
    for style in [
        meridian_motion::MotionStyle::DepthPeel,
        meridian_motion::MotionStyle::MagneticFan,
        meridian_motion::MotionStyle::StackLift,
    ] {
        assert_in_bar_tab_drag(true, style);
        assert_in_bar_tab_drag(false, style);
    }
}

#[test]
fn overflowing_tab_bar_in_bar_drag_edge_scrolls_horizontally() {
    use std::time::{Duration, Instant};

    use crate::draw::find_scroll;

    let items = (0..6).map(|i| TabItem::new(format!("Document {i}")).key(i));
    let bar: View<usize> = tab_bar_items(items, 0, |i| i, |i| 100 + i)
        .on_move(|i, _| 200 + i, |i| 300 + i)
        .into();
    let mut root = drawn(bar, 260.0, 50.0);
    assert!(
        find_scroll(&root).expect("tab scroll").most > 100.0,
        "tab bar must overflow at 260 px"
    );

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let start = (tabs[0].0.x + 24.0, tabs[0].0.y + 14.0);

    let mut fingers = Fingers::default();
    let mut now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: start.0,
            y: start.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    // Drag near the right viewport edge of the 260 px bar.
    fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 250.0,
            y: start.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let next = fingers.tick(&mut root, now, &mut told);
    assert!(next.is_some(), "right edge must arm horizontal auto-scroll");

    now += Duration::from_millis(300);
    let _ = fingers.tick(&mut root, now, &mut told);
    let scrolled_right = find_scroll(&root).expect("tab scroll").offset;
    assert!(
        scrolled_right > 40.0,
        "in-bar drag near right edge must scroll overflowing tab bar right: {scrolled_right}"
    );

    // Drag back near the left edge and confirm it scrolls left toward tab 0.
    fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 8.0,
            y: start.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.tick(&mut root, now, &mut told);
    now += Duration::from_millis(500);
    let _ = fingers.tick(&mut root, now, &mut told);
    let scrolled_left = find_scroll(&root).expect("tab scroll").offset;
    assert!(
        scrolled_left < scrolled_right,
        "in-bar drag near left edge must scroll back toward tab 0: {scrolled_left} vs {scrolled_right}"
    );
}

#[test]
fn pinned_tabs_block_in_bar_and_carried_drops_before_them() {
    use std::time::Instant;

    use crate::view::{Carry, DragData, DropAction, DropPhase};

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Show(usize),
        Close(usize),
        Drag(usize, crate::DragPhase),
        Over(usize),
    }

    let items = [
        TabItem::new("Pinned").pinned(true).key(1_u64),
        TabItem::new("Alpha").key(2_u64),
        TabItem::new("Beta").key(3_u64),
    ];
    let bar: View<Msg> = tab_bar_items(items, 1, Msg::Show, Msg::Close)
        .on_move(Msg::Drag, Msg::Over)
        .into();
    let mut root = drawn(bar, 600.0, 50.0);

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let pinned_left = (tabs[0].0.x + 8.0, tabs[0].0.y + 14.0);
    let pinned_right = (
        tabs[0].0.x + tabs[0].1.place.width - 8.0,
        tabs[0].0.y + 14.0,
    );
    let beta_mid = (
        tabs[2].0.x + tabs[2].1.place.width / 2.0,
        tabs[2].0.y + 14.0,
    );

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());

    // Drag unpinned Beta left onto the left half of the pinned tab.
    for input in [
        Input::Down {
            by: Finger::Pointer,
            x: beta_mid.0,
            y: beta_mid.1,
            keys: Modifiers::default(),
        },
        Input::Moved {
            by: Finger::Pointer,
            x: pinned_left.0,
            y: pinned_left.1,
        },
    ] {
        fingers.take(&mut root, &input, now, now, &mut told, &mut lifts);
    }
    assert!(
        !told.contains(&Msg::Over(0)),
        "in-bar drag must not emit Over(0) before a pinned tab: {told:?}"
    );
    fingers.take(
        &mut root,
        &Input::Up {
            by: Finger::Pointer,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    told.clear();

    // Carried drop over the pinned tab's left half must be refused without falling
    // through to tabs_scroll; its right half still accepts drops at index 1.
    let over_pinned_left = Carry {
        carried: DragData::Internal("meridian-toolkit-tab".to_owned()),
        phase: DropPhase::Over,
        action: DropAction::Move,
        x: pinned_left.0,
        y: pinned_left.1,
    };
    assert!(
        !fingers
            .carried(&root, &over_pinned_left, now, &mut told)
            .taken
    );
    assert_eq!(told, []);

    let over_pinned_right = Carry {
        x: pinned_right.0,
        y: pinned_right.1,
        ..over_pinned_left
    };
    assert!(
        fingers
            .carried(&root, &over_pinned_right, now, &mut told)
            .taken
    );
    assert_eq!(told, [Msg::Over(1)]);
}

#[test]
fn tab_bar_active_indicator_glides_between_tabs_while_staying_flat_and_glassless() {
    let make = |shown: usize| -> View<usize> {
        tab_bar_items(
            [
                TabItem::new("A").key(1_u64),
                TabItem::new("Very Long Document Title").key(2_u64),
                TabItem::new("Notes").key(3_u64),
            ],
            shown,
            |i| i,
            |i| 10 + i,
        )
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
    let mut edits = Vec::new();
    let mut root = Node::new(make(0));
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let overlay = &root.children[0].children[0];
    let indicator = &overlay.children[1];
    assert_eq!(
        indicator.key,
        Some(crate::view::Key::of("tab-active-indicator"))
    );
    assert!(indicator.look.glass.is_none() && indicator.look.box_shadow.is_none());
    let indicator_id = indicator
        .sent
        .group
        .as_ref()
        .map(|(id, _)| *id)
        .expect("indicator group");
    let x0 = indicator.place.x;

    edits.clear();
    root.update(make(2), &mut Vec::new());
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let indicator = &root.children[0].children[0].children[1];
    assert!(
        indicator.place.x > x0 + 100.0,
        "indicator must track newly selected tab's x coordinate: x0={x0}, next={}",
        indicator.place.x
    );
    let quick = Spring::QUICK.response as f32;
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == indicator_id
                    && anim.channel == Channel::Translation
                    && matches!(anim.curve, Curve::Spring { response } if (response - quick).abs() < 1e-4)
        )),
        "switching active tab must glide active indicator on Spring::QUICK: {edits:?}"
    );
}
