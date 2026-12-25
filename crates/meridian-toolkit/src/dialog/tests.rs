mod alert;
mod focus;
mod sheet;

use meridian_canvas::{Edit, NodeData};
use meridian_style::Style;

use crate::view::View;

fn keyed<M>(node: &crate::tree::Node<M>, key: crate::view::Key) -> Option<&crate::tree::Node<M>> {
    if node.key == Some(key) {
        return Some(node);
    }
    node.children.iter().find_map(|child| keyed(child, key))
}

fn send_alert_key(view: View<u8>, keysym: crate::Keysym, keycode: u32) -> Vec<u8> {
    use crate::{Keystroke, Modifiers, focus::Focus};
    let mut root = crate::draw::drawn(view, 600.0, 400.0);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let keystroke = Keystroke {
        keysym,
        plain: keysym,
        latin_keysym: Some(keysym),
        keycode,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
        text: String::new(),
    };
    let mut told = Vec::new();
    focus.key(&mut root, &keystroke, &mut typesetter, &mut told);
    told
}

fn click_surface<M: Clone + 'static>(
    fingers: &mut crate::input::Fingers,
    root: &mut crate::tree::Node<M>,
    (x, y): (f32, f32),
) -> Vec<M> {
    let now = std::time::Instant::now();
    let mut told = Vec::new();
    for input in [
        crate::seat::Input::Down {
            by: crate::Finger::Pointer,
            x,
            y,
            keys: crate::view::Modifiers::default(),
        },
        crate::seat::Input::Up {
            by: crate::Finger::Pointer,
        },
    ] {
        fingers.take(root, &input, now, now, &mut told, &mut Vec::new());
    }
    told
}

fn center_of<M>(root: &crate::tree::Node<M>, name: &'static str) -> (f32, f32) {
    let id = keyed(root, crate::view::Key::of(name))
        .and_then(crate::input::id_of)
        .expect("keyed node");
    let (node, frame) =
        crate::input::find(root, id, crate::input::Frame::SURFACE).expect("framed node");
    (
        frame.x + node.place.width / 2.0,
        frame.y + node.place.height / 2.0,
    )
}

struct SheetSurface {
    place: crate::tree::Place,
    has_glass: bool,
    fill: Option<[f32; 4]>,
    shadow: Option<(f32, f32, [f32; 4])>,
}

fn render_sheet_surface(style: &Style, surface_width: f32) -> SheetSurface {
    let view: View<()> = super::dialog("Preferences", (), crate::view::empty())
        .width(400.0)
        .no_scrim()
        .into();
    let mut node = crate::tree::Node::new(view.styled_in(style));
    let mut typesetter = meridian_text::Typesetter::default();
    let place = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: surface_width,
        height: 600.0,
    };
    node.allocate_root(place, &mut typesetter);
    let mut edits = Vec::new();
    crate::draw::drawn_with(
        &mut node,
        &mut typesetter,
        &mut crate::draw::Ids::default(),
        &mut edits,
    );
    let has_glass = edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Node {
                node: NodeData::Glass(_),
                ..
            }
        )
    });
    let fill = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            node: NodeData::Rectangle(rect),
            ..
        } => Some(rect.color),
        _ => None,
    });
    let shadow = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            node: NodeData::Shadow(shadow),
            ..
        } => Some((shadow.offset.y, shadow.blur, shadow.color)),
        _ => None,
    });
    SheetSurface {
        place: node.place,
        has_glass,
        fill,
        shadow,
    }
}

fn framed_place<M>(root: &crate::tree::Node<M>, key: crate::view::Key) -> (f32, f32, f32, f32) {
    fn walk<M>(
        node: &crate::tree::Node<M>,
        key: crate::view::Key,
        ox: f32,
        oy: f32,
    ) -> Option<(f32, f32, f32, f32)> {
        let x = ox + node.place.x;
        let y = oy + node.place.y;
        if node.key == Some(key) {
            return Some((x, y, node.place.width, node.place.height));
        }
        for child in &node.children {
            if !node.shown.shows(child) {
                continue;
            }
            if let Some(found) = walk(child, key, x, y) {
                return Some(found);
            }
        }
        None
    }
    walk(root, key, 0.0, 0.0).expect("keyed node in tree")
}

fn laid_out_root<M: 'static>(
    view: View<M>,
    style: &Style,
    width: f32,
    height: f32,
) -> crate::tree::Node<M> {
    let mut node = crate::tree::Node::new(view.styled_in(style));
    let mut typesetter = meridian_text::Typesetter::default();
    node.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        &mut typesetter,
    );
    node
}
