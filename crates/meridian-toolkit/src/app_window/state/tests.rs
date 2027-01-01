use std::rc::Rc;

use crate::{
    WidgetLayout,
    about::About,
    app_window::{AppWindow, AppWindowMessage, Body, Page},
    dialog::TOAST_BOTTOM,
    draw::drawn,
    sender::ToastAsk,
    surface::WindowOptions,
    tree::Node,
    view::{Key, empty},
};

fn noop_run() -> Rc<dyn Fn(AppWindowMessage)> {
    Rc::new(|_| {})
}

fn find_key<M>(node: &Node<M>, target: Key) -> Option<(&Node<M>, f32)> {
    if node.key == Some(target) {
        return Some((node, node.place.y));
    }
    for child in &node.children {
        if let Some((found, y)) = find_key(child, target) {
            return Some((found, node.place.y + y));
        }
    }
    None
}

fn rendered_toast_bottom(body: Body<()>) -> (f32, f32) {
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.show_toast(ToastAsk {
        target: None,
        text: "Saved".to_owned(),
        action: None,
        above_modal: false,
    });
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 800.0, 600.0);
    let (toast, toast_y) = find_key(&root, Key::of(("app-toast", 1_u64))).expect("toast node");
    (
        toast.layout.margin.bottom,
        600.0 - (toast_y + toast.place.height),
    )
}

#[test]
fn body_toast_bottom_offsets_active_toast_and_sanitizes_invalid_values() {
    let _loop = meridian_loop::Loop::new().expect("loop");

    let (default_margin, default_gap) =
        rendered_toast_bottom(Body::page(Page::new(empty().expand())));
    assert!((default_margin - TOAST_BOTTOM).abs() < f32::EPSILON);
    assert!((default_gap - TOAST_BOTTOM).abs() < 0.5);

    let (raised_margin, raised_gap) =
        rendered_toast_bottom(Body::page(Page::new(empty().expand())).toast_bottom(96.0));
    assert!((raised_margin - 96.0).abs() < f32::EPSILON);
    assert!((raised_gap - 96.0).abs() < 0.5);

    let (clamped_margin, clamped_gap) =
        rendered_toast_bottom(Body::page(Page::new(empty().expand())).toast_bottom(-12.0));
    assert!(clamped_margin.abs() < f32::EPSILON);
    assert!(clamped_gap.abs() < 0.5);

    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (fallback_margin, fallback_gap) =
            rendered_toast_bottom(Body::page(Page::new(empty().expand())).toast_bottom(invalid));
        assert!((fallback_margin - TOAST_BOTTOM).abs() < f32::EPSILON);
        assert!((fallback_gap - TOAST_BOTTOM).abs() < 0.5);
    }
}

#[test]
fn general_shortcut_section_merges_with_localized_built_in_title() {
    use crate::shortcuts::ShortcutSection;

    let localized = "Общие";
    let mut merged = vec![ShortcutSection {
        title: localized.to_owned(),
        shortcuts: vec![("Выход".to_owned(), vec!["<Control>q".to_owned()])],
    }];
    let incoming = ShortcutSection {
        title: "General".to_owned(),
        shortcuts: vec![("Save".to_owned(), vec!["<Control>s".to_owned()])],
    };
    super::merge_shortcut_section_for(&mut merged, &incoming, localized);
    assert_eq!(
        merged.len(),
        1,
        "English 'General' must merge into localized General section: {merged:?}"
    );
    assert_eq!(merged[0].title, localized);
    assert_eq!(merged[0].shortcuts.len(), 2);
}

#[test]
fn floating_sidebar_and_info_widths_clamp_to_leave_visible_scrim_strip() {
    fn find_side_panel<M>(
        node: &crate::tree::Node<M>,
        target: Key,
    ) -> Option<&crate::tree::Node<M>> {
        if matches!(node.shown, crate::tree::Shown::SidePanel(_))
            && let Some(panel) = node.children.last()
            && panel.key == Some(target)
        {
            return Some(panel);
        }
        node.children
            .iter()
            .find_map(|child| find_side_panel(child, target))
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(240.0, 600.0));
    win.update(AppWindowMessage::Sidebar);

    let body = Body::<()>::sidebar(empty().expand(), Page::new(empty().expand()).title("Home"))
        .info(empty().expand())
        .sidebar_width(280.0, 320.0)
        .info_width(280.0, 320.0);
    let surface = win.managed_window(
        Key::of("narrow-clamp"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 240.0, 600.0);
    let expected_max = (240.0 - super::MIN_SCRIM_GAP).max(0.0);

    let sidebar = find_side_panel(&root, Key::of("sidebar")).expect("sidebar panel");
    let info = find_side_panel(&root, Key::of("info")).expect("info panel");
    assert!(
        (sidebar.place.width - expected_max).abs() < 0.5,
        "floating sidebar width {} must clamp to {expected_max} to keep scrim strip visible",
        sidebar.place.width
    );
    assert!(
        (info.place.width - expected_max).abs() < 0.5,
        "floating info width {} must clamp to {expected_max} to keep scrim strip visible",
        info.place.width
    );

    // Floating panel width clamps directly in layout without forcing a view rebuild.
    assert!(
        !win.update_changed(AppWindowMessage::Sized(260.0, 600.0)),
        "same-breakpoint narrow resize updates floating panel width in layout without rebuild"
    );
    let mut root = root;
    let mut typesetter = meridian_text::Typesetter::default();
    root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 260.0,
            height: 600.0,
        },
        &mut typesetter,
    );
    let wider_max = (260.0 - super::MIN_SCRIM_GAP).max(0.0);
    let sidebar = find_side_panel(&root, Key::of("sidebar")).expect("resized sidebar");
    let info = find_side_panel(&root, Key::of("info")).expect("resized info");
    assert!(
        (sidebar.place.width - wider_max).abs() < 0.5,
        "expected sidebar width {wider_max} at 260, got {:?}",
        sidebar.place
    );
    assert!(
        (info.place.width - wider_max).abs() < 0.5,
        "expected info width {wider_max} at 260, got {:?}",
        info.place
    );

    // Docked wide sidebar is not clamped by the floating scrim strip rule.
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    let wide_surface = win.managed_window(
        Key::of("wide-docked"),
        WindowOptions::default(),
        Body::<()>::sidebar(empty().expand(), Page::new(empty().expand()).title("Home"))
            .sidebar_width(280.0, 320.0),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let wide_root = drawn(wide_surface.into_root(), 1100.0, 600.0);
    let wide_sidebar = find_side_panel(&wide_root, Key::of("sidebar")).expect("wide sidebar");
    assert!((wide_sidebar.place.width - 280.0).abs() < 0.5);
}
