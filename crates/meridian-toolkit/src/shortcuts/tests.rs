use super::*;
use crate::access::{self, Role};
use crate::tree::{Node, Place};
use meridian_text::Typesetter;

#[test]
fn keycaps_renders_key_ranges_with_en_dash() {
    let view = keycaps::<()>(&["<Alt>1..9".to_owned()]);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    node.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 40.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut node, &mut typesetter, &mut crate::draw::Ids::default());
    let update = access::tree(&node, (Role::Window, ""), None, &[]);
    let texts: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.value()).collect();
    assert_eq!(texts, ["Alt", "1", "–", "9"]);
}

#[test]
fn keycaps_renders_all_four_accelerators_without_truncation() {
    let accels: Vec<String> = ["Left", "Right", "Up", "Down"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let view = keycaps::<()>(&accels);
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    node.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 80.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut node, &mut typesetter, &mut crate::draw::Ids::default());
    let update = access::tree(&node, (Role::Window, ""), None, &[]);
    let texts: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.value()).collect();
    let caps: Vec<&str> = texts.into_iter().filter(|t| *t != "/").collect();
    assert_eq!(
        caps.len(),
        4,
        "all four directional keycaps must render: {caps:?}"
    );
}

#[test]
fn shortcuts_dialog_wraps_multi_keycap_rows_without_clipping_at_360px() {
    fn collect_label_bounds<M>(node: &Node<M>, left: f32, out: &mut Vec<(String, f32, f32)>) {
        let x = left + node.place.x;
        if let crate::tree::Shown::Label(text) = &node.shown {
            out.push((text.label.text.clone(), x, x + node.place.width));
        }
        for child in &node.children {
            collect_label_bounds(child, x, out);
        }
    }

    let sections = [ShortcutSection {
        title: "Navigation".to_owned(),
        shortcuts: vec![
            (
                "Move Selection".to_owned(),
                ["Left", "Right", "Up", "Down"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            ),
            (
                "Redo Last Action".to_owned(),
                ["<Control><Shift>z", "<Control>y", "<Alt>BackSpace"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            ),
        ],
    }];
    let mut node = Node::new(shortcuts_dialog(&sections, ()));
    let mut typesetter = Typesetter::default();
    node.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 600.0,
        },
        &mut typesetter,
    );
    let mut labels = Vec::new();
    collect_label_bounds(&node, 0.0, &mut labels);
    for expected in ["←", "→", "↑", "↓", "Y", "Z"] {
        assert!(
            labels.iter().any(|(text, _, _)| text == expected),
            "expected keycap {expected:?} in dialog: {labels:?}"
        );
    }
    let clipped: Vec<_> = labels
        .iter()
        .filter(|(_, left, right)| *left < -0.5 || *right > 360.5)
        .collect();
    assert_eq!(
        clipped,
        Vec::<&(String, f32, f32)>::new(),
        "no keycap label may clip past 360 px width: {labels:?}"
    );
}
