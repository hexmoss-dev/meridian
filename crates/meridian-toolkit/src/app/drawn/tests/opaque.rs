use meridian_canvas::Color;
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

use crate::{
    WidgetLayout,
    app::drawn::{WindowOpaqueContext, window_opaque_region},
    tree::{Node, Place},
    view::{Glass, View, WidgetLook, empty},
};

fn opaque_ctx(
    content: (i32, i32, i32, i32),
    square_window: bool,
    window_corners: u32,
) -> WindowOpaqueContext {
    WindowOpaqueContext {
        shows: true,
        fading: false,
        content,
        square_window,
        window_corners,
        blurs_behind_window: true,
    }
}

#[test]
fn opaque_window_emits_full_rect_when_square_and_inscribed_cross_when_rounded() {
    let style = Style::new(Choices::default());
    let root = Node::new(
        empty::<()>()
            .background(Color::from([0.1, 0.1, 0.1, 1.0]))
            .styled_in(&style),
    );

    // Fullscreen/maximized/tiled window covers its full content rect.
    assert_eq!(
        window_opaque_region(&root, &style, opaque_ctx((0, 0, 1280, 720), true, 0)),
        Some(vec![(0, 0, 1280, 720)])
    );

    // Floating window (with optional client-side shadow offset) shrinks inside rounded corners.
    let floating = window_opaque_region(&root, &style, opaque_ctx((24, 24, 600, 400), false, 0))
        .expect("floating opaque window produces inscribed rects");
    assert_eq!(floating.len(), 2);
    for &(x, y, w, h) in &floating {
        assert!(x >= 24 && y >= 24);
        assert!(x + w <= 624 && y + h <= 424);
        assert!(w > 0 && h > 0);
    }
    assert!(
        floating.iter().all(|&r| r != (24, 24, 600, 400)),
        "rounded floating window must not claim corner pixels as opaque"
    );

    // Floating window shrunk smaller than its corner radii clears opaque region.
    assert_eq!(
        window_opaque_region(&root, &style, opaque_ctx((0, 0, 16, 16), false, 20)),
        None
    );
}

#[test]
fn transparent_fading_and_behind_window_glass_windows_clear_opaque_region() {
    let style = Style::new(Choices::default());
    let ctx = opaque_ctx((0, 0, 800, 600), true, 0);

    // Missing fill or translucent fill clears opaque region.
    let no_fill = Node::new(empty::<()>().styled_in(&style));
    assert_eq!(window_opaque_region(&no_fill, &style, ctx), None);

    let translucent = Node::new(
        empty::<()>()
            .background(Color::from([0.1, 0.1, 0.1, 0.85]))
            .styled_in(&style),
    );
    assert_eq!(window_opaque_region(&translucent, &style, ctx), None);

    // Reduced root opacity or fading or hidden clears opaque region.
    let faded_root = Node::new(
        empty::<()>()
            .background(Color::from([0.1, 0.1, 0.1, 1.0]))
            .opacity(0.9)
            .styled_in(&style),
    );
    assert_eq!(window_opaque_region(&faded_root, &style, ctx), None);

    let opaque_root = Node::new(
        empty::<()>()
            .background(Color::from([0.1, 0.1, 0.1, 1.0]))
            .styled_in(&style),
    );
    assert_eq!(
        window_opaque_region(
            &opaque_root,
            &style,
            WindowOpaqueContext {
                fading: true,
                ..ctx
            },
        ),
        None
    );
    assert_eq!(
        window_opaque_region(
            &opaque_root,
            &style,
            WindowOpaqueContext {
                shows: false,
                ..ctx
            },
        ),
        None
    );

    // Visible behind-window glass descendant (docked glass sidebar) clears opaque region.
    let glass_sidebar: View<()> = crate::row![
        empty().glass(Glass::for_sidebar(&style)),
        empty().background(Color::from([0.2, 0.2, 0.2, 1.0])),
    ]
    .background(Color::from([0.1, 0.1, 0.1, 1.0]))
    .into();
    let glass_root = Node::new(glass_sidebar.styled_in(&style));
    assert_eq!(window_opaque_region(&glass_root, &style, ctx), None);

    // Intra-window glass (`behind_window: false`) over an opaque root stays opaque.
    let intra_glass: View<()> =
        crate::row![empty().glass(Glass::frosted(2, meridian_canvas::Contrast::Dark))]
            .background(Color::from([0.1, 0.1, 0.1, 1.0]))
            .into();
    let intra_root = Node::new(intra_glass.styled_in(&style));
    assert_eq!(
        window_opaque_region(&intra_root, &style, ctx),
        Some(vec![(0, 0, 800, 600)])
    );
}

#[test]
fn laid_out_child_page_and_sidebar_split_cover_window_opaquely() {
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let content = Place {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let ctx = opaque_ctx((0, 0, 800, 600), true, 0);

    // Unfilled outer wrapper with a full-window opaque child (like `Body::page`).
    let page_view: View<()> = crate::overlay![
        empty()
            .expand()
            .background(Color::from([0.12, 0.12, 0.12, 1.0]))
    ]
    .into();
    let mut page_root = Node::new(page_view.styled_in(&style));
    page_root.allocate_root(content, &mut typesetter);
    assert_eq!(
        window_opaque_region(&page_root, &style, ctx),
        Some(vec![(0, 0, 800, 600)])
    );

    // Horizontal split of adjacent opaque panes (like non-glass `Body::sidebar`).
    let split_view: View<()> = crate::row![
        empty()
            .min_size(240.0, 0.0)
            .background(Color::from([0.1, 0.1, 0.1, 1.0])),
        empty()
            .expand()
            .background(Color::from([0.15, 0.15, 0.15, 1.0])),
    ]
    .into();
    let mut split_root = Node::new(split_view.styled_in(&style));
    split_root.allocate_root(content, &mut typesetter);
    assert_eq!(
        window_opaque_region(&split_root, &style, ctx),
        Some(vec![(0, 0, 800, 600)])
    );

    // Leaving a transparent strip between panes must not report an opaque region.
    let gapped_view: View<()> = crate::row![
        empty()
            .min_size(240.0, 0.0)
            .background(Color::from([0.1, 0.1, 0.1, 1.0])),
        empty().min_size(12.0, 0.0),
        empty()
            .expand()
            .background(Color::from([0.15, 0.15, 0.15, 1.0])),
    ]
    .into();
    let mut gapped_root = Node::new(gapped_view.styled_in(&style));
    gapped_root.allocate_root(content, &mut typesetter);
    assert_eq!(window_opaque_region(&gapped_root, &style, ctx), None);

    // An opaque root inset by a transparent outer margin must not mark the
    // transparent margin strip as opaque.
    let mut margined_root = Node::new(
        empty::<()>()
            .margin(crate::Insets::all(24.0))
            .background(Color::from([1.0, 1.0, 1.0, 1.0]))
            .styled_in(&style),
    );
    margined_root.allocate_root(content, &mut typesetter);
    assert_eq!(window_opaque_region(&margined_root, &style, ctx), None);
}

#[test]
fn behind_window_glass_fallback_stays_opaque_when_compositor_has_no_blur() {
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let content = Place {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let blur_off = WindowOpaqueContext {
        blurs_behind_window: false,
        ..opaque_ctx((0, 0, 800, 600), true, 0)
    };
    let blur_on = opaque_ctx((0, 0, 800, 600), true, 0);

    let glass_split: View<()> = crate::row![
        empty()
            .min_size(240.0, 0.0)
            .glass(Glass::for_sidebar(&style)),
        empty()
            .expand()
            .background(Color::from([0.15, 0.15, 0.15, 1.0])),
    ]
    .into();
    let mut split_root = Node::new(glass_split.styled_in(&style));
    split_root.allocate_root(content, &mut typesetter);
    assert_eq!(window_opaque_region(&split_root, &style, blur_on), None);
    assert_eq!(
        window_opaque_region(&split_root, &style, blur_off),
        Some(vec![(0, 0, 800, 600)])
    );

    let fading_glass = Glass {
        opacity: 0.5,
        ..Glass::for_sidebar(&style)
    };
    let translucent_split: View<()> = crate::row![
        empty().min_size(240.0, 0.0).glass(fading_glass),
        empty()
            .expand()
            .background(Color::from([0.15, 0.15, 0.15, 1.0])),
    ]
    .into();
    let mut fading_root = Node::new(translucent_split.styled_in(&style));
    fading_root.allocate_root(content, &mut typesetter);
    assert_eq!(
        window_opaque_region(&fading_root, &style, blur_off),
        None,
        "translucent behind-window glass fallback without an opaque backing must not claim opacity"
    );
}
