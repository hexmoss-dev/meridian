mod card_list;
mod indicators;
mod slider;

use meridian_canvas::{Edit, NodeData};
use meridian_style::{Choices, Scheme, Style};

use crate::{
    WidgetLayout, WidgetLook,
    draw::drawn_edits,
    view::{View, empty},
};

fn style(glass: bool) -> Style {
    Style::new(Choices {
        scheme: Scheme::Dark,
        glass,
        shadows: true,
        ..Choices::default()
    })
}

fn nodes(edits: &[Edit]) -> Vec<&NodeData> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node { node, .. } => Some(node),
            _ => None,
        })
        .collect()
}

fn rectangles(edits: &[Edit]) -> Vec<meridian_canvas::Rectangle> {
    nodes(edits)
        .into_iter()
        .filter_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(*rectangle),
            _ => None,
        })
        .collect()
}

fn corners_drawn(
    (width, height): (f32, f32),
    radius: impl FnOnce(View<()>) -> View<()>,
    corner_scale: f32,
    simple: bool,
) -> [f32; 4] {
    let style = Style::new(Choices {
        corner_scale,
        simple_corners: simple,
        ..Choices::default()
    });
    let view = radius(empty::<()>().background([1.0; 4])).styled_in(&style);
    rectangles(&drawn_edits(view, width, height))[0].radii
}

fn app_style(app_glass: bool, scheme: Scheme) -> Style {
    Style::new(Choices {
        scheme,
        app: true,
        glass: true,
        glass_apps: app_glass,
        ..Choices::default()
    })
}

fn glass_nodes(edits: &[Edit]) -> Vec<meridian_canvas::Glass> {
    nodes(edits)
        .into_iter()
        .filter_map(|node| match node {
            NodeData::Glass(glass) => Some(*glass),
            _ => None,
        })
        .collect()
}

fn collect_live_glass<M>(node: &crate::tree::Node<M>, out: &mut Vec<meridian_canvas::Glass>) {
    if let Some((_, NodeData::Glass(glass))) = &node.sent.glass {
        out.push(*glass);
    }
    for child in &node.children {
        collect_live_glass(child, out);
    }
}

fn collect_scales<M>(node: &crate::tree::Node<M>, out: &mut Vec<(f32, f32)>) {
    if let Some((_, NodeData::Group(group))) = &node.sent.group {
        out.push((group.scale.x, group.scale.y));
    }
    for child in &node.children {
        collect_scales(child, out);
    }
}

fn live_glass_of<M>(node: &crate::tree::Node<M>) -> Vec<meridian_canvas::Glass> {
    let mut live = Vec::new();
    collect_live_glass(node, &mut live);
    live
}

fn feed_input<M: Clone + 'static>(
    fingers: &mut crate::input::Fingers,
    root: &mut crate::tree::Node<M>,
    input: &crate::seat::Input,
    when: std::time::Instant,
    told: &mut Vec<M>,
) {
    fingers.take(root, input, when, when, told, &mut Vec::new());
}

fn assert_lens_count<M>(root: &crate::tree::Node<M>, app_glass: bool, context: &str) {
    let live = live_glass_of(root);
    assert_eq!(live.len(), usize::from(app_glass), "{context}");
    if app_glass {
        assert_eq!(live[0].frost, 0, "{context}: frost must be 0");
    }
}

fn scrolled_lens_page() -> (
    crate::tree::Node<u8>,
    crate::tree::Place,
    meridian_text::Typesetter,
    crate::draw::Ids,
) {
    use crate::{
        draw::{Ids, drawn_with},
        rows::{Toggle, switch_row, toggle_group},
        tree::{Node, Place},
        view::{Axis, scroll},
    };

    let styled = app_style(true, Scheme::Light);
    let page = crate::column![
        empty().min_size(320.0, 48.0),
        switch_row("Notifications", true, 1_u8).min_size(320.0, 44.0),
        super::slider(0.5, |_, _| 2_u8).min_size(320.0, 40.0),
        toggle_group(
            [
                Toggle::text("Day", 3_u8),
                Toggle::text("Week", 4_u8),
                Toggle::text("Month", 5_u8),
            ],
            Some(0),
        )
        .min_size(320.0, 40.0),
        empty().min_size(320.0, 600.0),
    ]
    .spacing(8.0);
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 360.0,
        height: 260.0,
    };
    let mut root = Node::new(View::from(scroll(Axis::Down, page)).styled_in(&styled));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(live_glass_of(&root).len(), 0, "page at rest must be solid");
    (root, area, typesetter, ids)
}

fn scrolled_slider_page(
    initial: f32,
) -> (
    crate::tree::Node<(f32, bool)>,
    crate::tree::Place,
    meridian_text::Typesetter,
    crate::draw::Ids,
) {
    use crate::{
        draw::{Ids, drawn_with},
        tree::{Node, Place},
        view::{Axis, scroll},
    };

    let styled = app_style(true, Scheme::Light);
    let page = crate::column![
        empty().min_size(320.0, 100.0),
        super::slider(initial, |value, held| (value, held)).min_size(320.0, 40.0),
        empty().min_size(320.0, 600.0),
    ]
    .spacing(8.0);
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 360.0,
        height: 260.0,
    };
    let mut root = Node::new(View::from(scroll(Axis::Down, page)).styled_in(&styled));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    (root, area, typesetter, ids)
}
