use super::*;
use crate::{
    About, Body, app_window::AppWindowMessage, draw::drawn, navigation, navigation::PillAction,
    surface::WindowOptions, tree::Node, view::Key,
};

fn noop_run() -> Rc<dyn Fn(AppWindowMessage)> {
    Rc::new(|_| {})
}

fn find_key<M>(node: &Node<M>, target: Key) -> Option<(&Node<M>, f32, f32)> {
    if node.key == Some(target) {
        return Some((node, node.place.x, node.place.y));
    }
    for child in &node.children {
        if let Some((found, x, y)) = find_key(child, target) {
            return Some((found, node.place.x + x, node.place.y + y));
        }
    }
    None
}

fn layout_page(page: Page<()>) -> Node<()> {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::page(page),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    drawn(surface.into_root(), 800.0, 600.0)
}

fn assert_margins(root: &Node<()>, expected_bottom_clearance: f32) {
    let (toolbar, _, _) = find_key(root, Key::of("toolbar")).expect("toolbar node");
    let (content, x, y) = find_key(root, Key::of("content")).expect("content node");
    let right = 800.0 - (x + content.place.width);
    let top = y - toolbar.place.height;
    let bottom = 600.0 - (y + content.place.height);
    assert!((x - 16.0).abs() < 0.5, "left margin lost: {x}");
    assert!((right - 16.0).abs() < 0.5, "right margin lost: {right}");
    assert!((top - 16.0).abs() < 0.5, "top margin lost: {top}");
    assert!(
        (bottom - (16.0 + expected_bottom_clearance)).abs() < 0.5,
        "bottom margin mismatch: {bottom} vs {}",
        16.0 + expected_bottom_clearance
    );
}

#[test]
fn static_page_body_preserves_content_margins() {
    let plain = layout_page(
        Page::new(empty().expand().margin(Insets::all(16.0)).key("content")).title("Logs"),
    );
    assert_margins(&plain, 0.0);

    let with_pill = layout_page(
        Page::new(empty().expand().margin(Insets::all(16.0)).key("content"))
            .title("Logs")
            .action_pill([PillAction::new("user-trash-symbolic", "Delete", Some(()))]),
    );
    assert_margins(&with_pill, navigation::PILL + navigation::PILL_BOTTOM);
}

#[test]
fn overlay_page_body_preserves_content_margins() {
    let root = layout_page(
        Page::new(empty().expand().margin(Insets::all(16.0)).key("content"))
            .title("Logs")
            .toolbar_hidden(false)
            .action_pill([PillAction::new("user-trash-symbolic", "Delete", Some(()))]),
    );
    assert_margins(&root, navigation::PILL + navigation::PILL_BOTTOM);
}
