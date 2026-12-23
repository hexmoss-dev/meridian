use meridian_style::{Choices, Scheme, Style, Tier};
use meridian_text::Typesetter;

use super::{active_glass_bounds, gauge_rect_drifted};
use crate::{
    Align, View, WidgetLayout, WidgetLook, empty, overlay,
    surface::WidgetMaterial,
    tree::{Node, Place},
};

fn layout(view: View<()>, style: &Style, size: (u32, u32)) -> Node<()> {
    let mut view = view;
    view.in_style(style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: size.0 as f32,
            height: size.1 as f32,
        },
        &mut typesetter,
    );
    root
}

#[test]
fn active_glass_bounds_measures_only_visible_shell_glass_panes() {
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    // Full-screen transparent overlay holding a centered 300x200 glass card.
    let card = empty()
        .min_size(300.0, 200.0)
        .part(Tier::Card)
        .align(Align::Center, Align::Center);
    let full: View<()> = overlay![card].into();
    let root = layout(full, &style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((350.0, 300.0, 300.0, 200.0))
    );

    // Hidden (zero-opacity) glass card produces no gauge rect.
    let invisible = empty()
        .min_size(300.0, 200.0)
        .part(Tier::Card)
        .opacity(0.0)
        .align(Align::Center, Align::Center);
    let root = layout(overlay![invisible].into(), &style, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);

    // Plain opaque surface (glass off) produces no gauge rect.
    let opaque = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    });
    let card = empty()
        .min_size(300.0, 200.0)
        .part(Tier::Card)
        .align(Align::Center, Align::Center);
    let root = layout(overlay![card].into(), &opaque, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);
}

#[test]
fn gauge_rect_drifted_transitions_immediately_and_filters_subpixel_jitter() {
    assert!(!gauge_rect_drifted(None, None));
    assert!(gauge_rect_drifted(None, Some((10.0, 20.0, 100.0, 40.0))));
    assert!(gauge_rect_drifted(Some((10.0, 20.0, 100.0, 40.0)), None));
    assert!(!gauge_rect_drifted(
        Some((10.0, 20.0, 100.0, 40.0)),
        Some((11.0, 20.0, 100.0, 41.0))
    ));
    assert!(gauge_rect_drifted(
        Some((10.0, 20.0, 100.0, 40.0)),
        Some((12.0, 20.0, 100.0, 40.0))
    ));
}

#[test]
fn active_glass_bounds_gauges_only_adaptive_floating_panes() {
    use meridian_canvas::Contrast;

    use crate::view::Glass;

    let app_style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let sidebar = empty()
        .min_size(240.0, 800.0)
        .glass(Glass::for_sidebar(&app_style))
        .align(Align::Start, Align::Fill);
    let header = empty()
        .min_size(1000.0, 56.0)
        .glass(Glass::frosted(3, Contrast::None).at_edge([true; 4]))
        .align(Align::Fill, Align::Start);
    let toned = empty()
        .min_size(120.0, 40.0)
        .glass(Glass::frosted(3, Contrast::Dark))
        .align(Align::End, Align::End);
    let lens = empty()
        .min_size(32.0, 24.0)
        .glass(Glass::for_lens(&app_style))
        .align(Align::Start, Align::End);
    let floating_pill = empty()
        .min_size(180.0, 44.0)
        .glass(Glass::for_tier(&app_style, Tier::Bar))
        .align(Align::Center, Align::Center);

    // Non-adaptive panes alone produce no gauge rect.
    let non_adaptive: View<()> = overlay![sidebar, header, toned, lens].into();
    let root = layout(non_adaptive, &app_style, (1000, 800));
    assert_eq!(active_glass_bounds(&root, (1000, 800)), None);

    // Adding an adaptive floating pill gauges strictly that pill's rect.
    let mixed: View<()> = overlay![
        empty()
            .min_size(240.0, 800.0)
            .glass(Glass::for_sidebar(&app_style))
            .align(Align::Start, Align::Fill),
        empty()
            .min_size(1000.0, 56.0)
            .glass(Glass::frosted(3, Contrast::None).at_edge([true; 4]))
            .align(Align::Fill, Align::Start),
        floating_pill,
    ]
    .into();
    let root = layout(mixed, &app_style, (1000, 800));
    assert_eq!(
        active_glass_bounds(&root, (1000, 800)),
        Some((410.0, 378.0, 180.0, 44.0))
    );
}
