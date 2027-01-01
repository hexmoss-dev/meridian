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

fn icon_colors(edits: &[Edit]) -> Vec<meridian_canvas::Color> {
    nodes(edits)
        .into_iter()
        .filter_map(|node| match node {
            NodeData::Icon(icon) => Some(icon.palette[0]),
            _ => None,
        })
        .collect()
}

fn on_surface(child: View<()>, bg: crate::view::Paint, fg: crate::view::Paint) -> View<()> {
    crate::overlay![child].background(bg).foreground(fg).into()
}

fn assert_control_contrast_for_style(style: &Style, label: &str) {
    use meridian_style::contrast_ratio;

    use crate::{CheckState, check, check_state, draw::drawn_edits_in_style, paint, radio, slider};

    let accent = style.accent.background;
    let on_accent = style.accent.foreground;
    let draw = |child, bg, fg| drawn_edits_in_style(on_surface(child, bg, fg), style, 200.0, 120.0);

    let card_checked = draw(check(true), paint::CARD, paint::ON_CARD);
    assert!(
        rectangles(&card_checked).iter().any(|r| r.color == accent),
        "{label}: check(true) on CARD must keep accent fill"
    );
    assert_eq!(icon_colors(&card_checked), vec![on_accent]);

    let card_slider = draw(slider(0.5, |_, _| ()), paint::CARD, paint::ON_CARD);
    assert!(rectangles(&card_slider).iter().any(|r| r.color == accent));

    let accent_checked = draw(check(true), paint::ACCENT, paint::ON_ACCENT);
    assert!(
        rectangles(&accent_checked)
            .iter()
            .any(|r| r.rect.width == super::RADIO && r.color == on_accent),
        "{label}: check(true) on ACCENT must swap disc fill to ON_ACCENT"
    );
    assert_eq!(icon_colors(&accent_checked), vec![accent]);

    let mixed_rects = rectangles(&draw(
        check_state(CheckState::Mixed),
        paint::ACCENT,
        paint::ON_ACCENT,
    ));
    assert!(
        mixed_rects
            .iter()
            .any(|r| r.rect.width == super::RADIO && r.color == on_accent)
            && mixed_rects
                .iter()
                .any(|r| r.rect.width == super::CHECK_DASH_WIDTH && r.color == accent),
        "{label}: check_state(Mixed) on ACCENT must invert disc and dash"
    );

    let radio_rects = rectangles(&draw(radio(true), paint::ACCENT, paint::ON_ACCENT));
    assert!(
        radio_rects
            .iter()
            .any(|r| r.rect.width == super::RADIO && r.color == on_accent)
            && radio_rects
                .iter()
                .any(|r| r.rect.width == super::RADIO_DOT && r.color == accent),
        "{label}: radio(true) on ACCENT must invert disc and dot"
    );

    let ring = |bg, fg| {
        rectangles(&draw(check(false), bg, fg))
            .into_iter()
            .find_map(|r| r.border)
            .expect("unchecked ring")
    };
    assert!((ring(paint::CARD, paint::ON_CARD).color[3] - super::RADIO_RING).abs() < 1e-4);
    assert!(ring(paint::ACCENT, paint::ON_ACCENT).color[3] >= 0.5);

    let accent_slider = draw(slider(0.5, |_, _| ()), paint::ACCENT, paint::ON_ACCENT);
    assert!(
        rectangles(&accent_slider)
            .iter()
            .any(|r| r.rect.height <= 8.0 && r.color == on_accent)
            && contrast_ratio(on_accent, accent) >= 3.0,
        "{label}: slider active fill on ACCENT must adapt to ON_ACCENT"
    );
}

#[test]
fn check_radio_and_slider_adapt_contrast_on_accent_surfaces_and_preserve_cards() {
    for scheme in [Scheme::Dark, Scheme::Light] {
        for preset in meridian_accent::NAMED {
            let style = Style::new(Choices {
                scheme,
                accent: preset.color,
                ..Choices::default()
            });
            assert_control_contrast_for_style(&style, &format!("{scheme:?} {}", preset.name));
        }
    }
}
