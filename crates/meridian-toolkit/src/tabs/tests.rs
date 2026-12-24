mod bar;
mod drag;
mod scroll;

use crate::{
    Role,
    input::{Fingers, Frame},
    seat::Input,
    tree::Node,
    view::{Finger, Key, Modifiers},
};

fn find_y<M>(
    node: &Node<M>,
    parent_y: f32,
    matches: &impl Fn(&crate::access::Access<M>) -> bool,
) -> Option<(f32, f32)> {
    let y = parent_y + node.place.y;
    if node
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .is_some_and(matches)
    {
        return Some((y, node.place.height));
    }
    node.children
        .iter()
        .find_map(|child| find_y(child, y, matches))
}

fn find_tabs<'a, M>(node: &'a Node<M>, parent: Frame, out: &mut Vec<(Frame, &'a Node<M>)>) {
    let frame = parent.of(node);
    if node
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .is_some_and(|a| a.role == Some(Role::Tab))
    {
        out.push((frame, node));
        return;
    }
    for (idx, child) in node.children.iter().enumerate() {
        find_tabs(child, frame.within_child(node, idx), out);
    }
}

fn find_close<M>(node: &Node<M>, parent: Frame) -> Option<(Frame, &Node<M>)> {
    let frame = parent.of(node);
    if node
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .and_then(|a| a.name.as_deref())
        == Some("Close")
    {
        return Some((frame, node));
    }
    node.children
        .iter()
        .enumerate()
        .find_map(|(idx, child)| find_close(child, frame.within_child(node, idx)))
}

fn find_key<M>(node: &Node<M>, target: Key) -> bool {
    node.key == Some(target) || node.children.iter().any(|child| find_key(child, target))
}

fn sent_opacity<M>(node: &Node<M>) -> f32 {
    match node.sent.group.as_ref() {
        Some((_, meridian_canvas::NodeData::Group(group))) => group.opacity,
        _ => panic!("missing sent group"),
    }
}

fn send_tap(
    fingers: &mut Fingers,
    root: &mut Node<usize>,
    by: Finger,
    (x, y): (f32, f32),
    now: std::time::Instant,
) -> Vec<usize> {
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    fingers.take(
        root,
        &Input::Down {
            by,
            x,
            y,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.take(root, &Input::Up { by }, now, now, &mut told, &mut lifts);
    told
}

fn send_move(
    fingers: &mut Fingers,
    root: &mut Node<usize>,
    (x, y): (f32, f32),
    now: std::time::Instant,
) {
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    fingers.take(
        root,
        &Input::Moved {
            by: Finger::Pointer,
            x,
            y,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.mark(root);
}

fn collect_tab_glass<M>(node: &Node<M>, out: &mut Vec<meridian_canvas::Glass>) {
    if let Some((_, meridian_canvas::NodeData::Glass(glass))) = &node.sent.glass {
        out.push(*glass);
    }
    for child in &node.children {
        collect_tab_glass(child, out);
    }
}

fn group_x<M>(node: &Node<M>) -> f32 {
    match node.sent.group.as_ref() {
        Some((_, meridian_canvas::NodeData::Group(group))) => group.translation.x,
        _ => panic!("missing sent group"),
    }
}

fn assert_tab_bar_glass_count<M>(
    root: &Node<M>,
    styled: &meridian_style::Style,
    expected: usize,
    context: &str,
) {
    let mut sent_glass = Vec::new();
    collect_tab_glass(root, &mut sent_glass);
    assert_eq!(sent_glass.len(), expected, "{context}");
    if expected > 0 {
        let expected_frost =
            crate::view::widget::material::surface_glass(styled, meridian_style::Tier::Bar).frost;
        for glass in &sent_glass {
            assert_eq!(glass.frost, expected_frost);
            assert!(glass.frost > 0);
            assert!(!glass.behind_window);
        }
    }
}

#[test]
fn style_tab_face_on_glass_reads_glass_dark_ink_not_scheme() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::view::{Fill, Look, Paint};

    let light_on_dark = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    })
    .for_glass_polarity(false);
    let dark_on_light = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    })
    .for_glass_polarity(true);

    let mut dark_backdrop_look = Look::default();
    super::style_tab_face(&mut dark_backdrop_look, &light_on_dark, true, true);
    assert_eq!(
        dark_backdrop_look.fill,
        Some(Fill::Paint(Paint::Foreground(0.14)))
    );

    let mut bright_backdrop_look = Look::default();
    super::style_tab_face(&mut bright_backdrop_look, &dark_on_light, true, true);
    assert_eq!(
        bright_backdrop_look.fill,
        Some(Fill::Paint(Paint::Foreground(0.12)))
    );
}
