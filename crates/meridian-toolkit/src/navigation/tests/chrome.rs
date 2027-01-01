use super::super::Crumb;
use super::super::capsule;
use super::super::path_bar;
use crate::view::View;
use crate::view::WidgetInput;
use crate::view::empty;
use meridian_style::Choices;
use meridian_style::Style;

#[test]
fn bars_over_a_page_are_glass_casting_the_bars_shadow() {
    let style = Style::new(Choices {
        glass: true,
        shadows: true,
        ..Choices::default()
    });
    let crumb = Crumb {
        icon: None,
        name: "Home".to_owned(),
        open: (),
    };
    let bars: [View<()>; 2] = [capsule([empty::<()>()]), path_bar(vec![crumb])];
    for bar in bars {
        let look = bar.styled_in(&style).look;
        assert!(look.glass.is_some());
        assert_eq!(
            look.box_shadow,
            Some(crate::controls::cast(style.shadows.bar))
        );
    }
}

#[test]
fn bars_over_a_page_without_glass_are_in_a_sidebar_s_shade() {
    let style = Style::new(Choices {
        glass: false,
        shadows: true,
        ..Choices::default()
    });
    let crumb = Crumb {
        icon: None,
        name: "Home".to_owned(),
        open: (),
    };
    let bars: [View<()>; 2] = [capsule([empty::<()>()]), path_bar(vec![crumb])];
    for bar in bars {
        let look = bar.styled_in(&style).look;
        assert_eq!(look.fill, Some(style.sidebar.background.into()));
        assert_eq!(
            look.box_shadow,
            Some(crate::controls::cast(style.shadows.bar))
        );
    }
}

#[test]
fn view_switcher_keeps_concentric_outer_corners_across_corner_sizes() {
    use crate::view::{Align, WidgetLayout};
    use meridian_style::{CONTINUOUS, Choices, Style};

    let radii = |corner_scale, simple_corners| {
        let style = Style::new(Choices {
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        let view = super::super::view_switcher(["One", "Two"], 0, |i| i)
            .align(Align::Center, Align::Center)
            .styled_in(&style);
        let node = crate::draw::drawn(view, 300.0, 60.0);
        let outer = node.look.drawn_radii(node.place.width, node.place.height)[0];
        let tab = &node.children[0].children[0];
        let inner = tab.look.drawn_radii(tab.place.width, tab.place.height)[0];
        (outer, inner)
    };

    let outer_half = super::super::CAPSULE / 2.0;
    let expected_gap = super::super::CAPSULE_ROOM / CONTINUOUS;
    assert!(radii(0.0, false).0.abs() < 1e-6);
    assert!((radii(0.5, false).0 - crate::button::REGULAR_RADIUS * 0.5).abs() < 1e-4);
    let (outer, inner) = radii(1.0, false);
    assert!((outer - crate::button::REGULAR_RADIUS).abs() < 1e-4);
    assert!(((outer - inner) - expected_gap).abs() < 1e-4);
    let (simple_outer, simple_inner) = radii(1.0, true);
    assert!((simple_outer - crate::button::REGULAR_RADIUS).abs() < 1e-4);
    assert!(((simple_outer - simple_inner) - super::super::CAPSULE_ROOM).abs() < 1e-4);
    assert!((radii(2.0, false).0 - outer_half / CONTINUOUS).abs() < 1e-4);
    assert!((radii(2.0, true).0 - outer_half).abs() < 1e-4);
}

#[test]
fn action_pill_insets_outer_actions_evenly_for_concentric_corners() {
    use meridian_style::{CONTINUOUS, Choices, Style};

    fn collect<'a, M>(
        node: &'a crate::tree::Node<M>,
        ox: f32,
        oy: f32,
        out: &mut Vec<(f32, f32, &'a crate::tree::Node<M>)>,
    ) {
        if node.handlers.pressable() {
            out.push((ox, oy, node));
        }
        for child in &node.children {
            collect(child, ox + child.place.x, oy + child.place.y, out);
        }
    }

    let style = Style::new(Choices {
        corner_scale: 1.0,
        simple_corners: false,
        ..Choices::default()
    });
    let pill = super::super::action_pill([
        super::super::PillAction::new("document-send-symbolic", "Share", Some(0)),
        super::super::PillAction::new("user-trash-symbolic", "Delete", Some(1)),
    ])
    .styled_in(&style);
    let root = crate::draw::drawn(pill, 460.0, 200.0);

    let mut actions = Vec::new();
    collect(&root, 0.0, 0.0, &mut actions);
    assert_eq!(actions.len(), 2);

    let (first_x, first_y, first_node) = actions[0];
    let (last_x, last_y, last_node) = actions[1];
    let left = first_x;
    let top = first_y;
    let right = root.place.width - (last_x + last_node.place.width);
    let bottom = root.place.height - (last_y + last_node.place.height);
    assert!((left - top).abs() < 0.01, "left={left} top={top}");
    assert!(
        (right - bottom).abs() < 0.01,
        "right={right} bottom={bottom}"
    );
    assert!((top - super::super::CAPSULE_ROOM).abs() < 0.01);

    let outer_r = root.look.drawn_radii(root.place.width, root.place.height)[0];
    let inner_r = first_node
        .look
        .drawn_radii(first_node.place.width, first_node.place.height)[0];
    assert!(
        ((outer_r - inner_r) - top / CONTINUOUS).abs() < 1e-4,
        "outer_r={outer_r} inner_r={inner_r} gap={top}"
    );
}

#[test]
fn navigation_back_button_and_capsule_buttons_follow_corner_presets() {
    use crate::{
        button::icon_button,
        view::{Align, WidgetInput, WidgetLayout, label},
    };
    use meridian_style::{CONTINUOUS, Choices, Style};

    fn find_pressable<M>(node: &crate::tree::Node<M>, ox: f32, oy: f32) -> Option<(f32, f32)> {
        if node.handlers.pressable() {
            return Some((ox, oy));
        }
        node.children
            .iter()
            .find_map(|c| find_pressable(c, ox + c.place.x, oy + c.place.y))
    }

    for (scale, expected_inset) in [(0.0, 3.0), (0.5, 3.0), (1.0, 5.0), (1.5, 8.0), (2.0, 10.0)] {
        let style = Style::new(Choices {
            corner_scale: scale,
            ..Choices::default()
        });
        let nav =
            super::super::navigation([label("One"), label("Two")], |left| left).styled_in(&style);
        let root = crate::draw::drawn(nav, 400.0, 300.0);
        let (bx, by) = find_pressable(&root, 0.0, 0.0).expect("back button");
        // Second page sits at x = 400 in the carousel, scrolled to offset 400 -> screen x = bx.
        assert!(
            (bx - expected_inset).abs() < 0.5 && (by - expected_inset).abs() < 0.5,
            "scale={scale}: back button at ({bx}, {by}), expected ({expected_inset}, {expected_inset})"
        );
    }

    for simple in [false, true] {
        let divisor = if simple { 1.0 } else { CONTINUOUS };
        for scale in [0.5, 1.0, 1.5, 2.0] {
            let style = Style::new(Choices {
                corner_scale: scale,
                simple_corners: simple,
                ..Choices::default()
            });
            let pill_view = super::super::capsule([icon_button("go-previous-symbolic", "Back")
                .on_toolbar()
                .on_press(())])
            .align(Align::Start, Align::Start)
            .styled_in(&style);
            let pill_node = crate::draw::drawn(pill_view, 200.0, 60.0);
            let btn = &pill_node.children[0].children[0];
            let outer_r = pill_node
                .look
                .drawn_radii(pill_node.place.width, pill_node.place.height)[0];
            let inner_r = btn.look.drawn_radii(btn.place.width, btn.place.height)[0];
            assert!(
                ((outer_r - inner_r) - super::super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                "scale={scale} simple={simple}: outer={outer_r} inner={inner_r}"
            );

            let bar_view = super::super::path_bar(vec![
                Crumb {
                    icon: None,
                    name: "Home".to_owned(),
                    open: (),
                },
                Crumb {
                    icon: None,
                    name: "Docs".to_owned(),
                    open: (),
                },
            ])
            .align(Align::Start, Align::Start)
            .styled_in(&style);
            let bar_node = crate::draw::drawn(bar_view, 300.0, 60.0);
            let bar_outer = bar_node
                .look
                .drawn_radii(bar_node.place.width, bar_node.place.height)[0];
            let step = &bar_node.children[0].children[0].children[0];
            let step_inner = step.look.drawn_radii(step.place.width, step.place.height)[0];
            assert!(
                ((bar_outer - step_inner) - super::super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                "path_bar scale={scale} simple={simple}: outer={bar_outer} inner={step_inner}"
            );
        }
    }
}

#[test]
fn navigation_hides_offscreen_lower_pages_from_focus_and_access() {
    use crate::{
        access::{self, Role},
        button,
    };

    let nav = super::super::navigation(
        [
            button("Lower Action").on_press(1),
            button("Top Action").on_press(2),
        ],
        |left| left + 100,
    );
    let mut root = crate::draw::drawn(nav, 400.0, 300.0);
    let update = access::tree(&root, (Role::Window, ""), None, &[]);
    let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(labels.contains(&"Top Action"));
    assert!(
        !labels.contains(&"Lower Action"),
        "off-screen lower navigation page must be hidden from AccessKit: {labels:?}"
    );

    let told = super::super::tab_and_activate(&mut root, 6);
    assert!(told.contains(&2), "top page action must remain focusable");
    assert!(
        !told.contains(&1),
        "off-screen lower navigation page must not be Tab-focusable: {told:?}"
    );
}

#[test]
fn empty_state_pads_horizontally_and_wraps_long_title_at_360px() {
    fn find_label<M>(
        node: &crate::tree::Node<M>,
        left: f32,
        target: &str,
    ) -> Option<(f32, f32, f32)> {
        let x = left + node.place.x;
        if let crate::tree::Shown::Label(text) = &node.shown
            && text.label.text == target
        {
            return Some((x, x + node.place.width, node.place.height));
        }
        node.children
            .iter()
            .find_map(|child| find_label(child, x, target))
    }

    let title = "No Matching Items Found in This Workspace Directory";
    let view = super::super::empty_state::<()>("folder-symbolic", title)
        .description("Try a shorter search term or switch to another folder.");
    let root = crate::draw::drawn(view, 360.0, 400.0);
    let (left, right, height) = find_label(&root, 0.0, title).expect("empty state title");
    assert!(
        left >= 16.0 - 0.5 && right <= 344.0 + 0.5,
        "EmptyState title must keep >= 16 px horizontal padding inside 360 px: left={left} right={right}"
    );
    assert!(
        height > 32.0,
        "long EmptyState title must wrap to multiple lines at 360 px: height={height}"
    );
}

#[test]
fn floating_surface_applies_floating_look_without_toolbar_height_clamp() {
    use crate::WidgetLayout;

    let tall = crate::view::empty::<()>().min_size(120.0, 96.0);
    let surface = super::super::floating_surface(tall, super::super::Insets::all(8.0))
        .align(super::super::Align::Start, super::super::Align::Start);
    let surface_root = crate::draw::drawn(crate::overlay![surface], 300.0, 300.0);
    let surface_node = &surface_root.children[0];
    assert!(
        (surface_node.place.height - 112.0).abs() < 0.5,
        "floating_surface must not clamp height to capsule_height: {}",
        surface_node.place.height
    );

    let clamped = super::super::pill(
        crate::view::empty::<()>().min_size(120.0, 96.0),
        super::super::Insets::all(8.0),
    )
    .align(super::super::Align::Start, super::super::Align::Start);
    let pill_root = crate::draw::drawn(crate::overlay![clamped], 300.0, 300.0);
    let pill_node = &pill_root.children[0];
    assert!(
        (pill_node.place.height - super::super::capsule_height()).abs() < 0.5,
        "pill must remain constrained to capsule_height: {}",
        pill_node.place.height
    );
    assert_eq!(surface_node.look.fill, pill_node.look.fill);
    assert_eq!(surface_node.look.radii, pill_node.look.radii);
    assert!(surface_node.look.fill.is_some());
    assert!(surface_node.look.radii[0] > 0.0);
}

fn assert_capsule_button_geometry(
    make: impl Fn() -> crate::button::Button<()>,
    tier: meridian_style::Density,
    expected_btn: f32,
    expected_capsule: f32,
    expected_radius: f32,
    expected_fill: impl Fn(&Style) -> Option<crate::view::Fill>,
) {
    use crate::{WidgetLayout, view::Align};
    use meridian_style::{CONTINUOUS, Choices};

    for (simple, scale) in [
        (false, 0.5),
        (false, 1.0),
        (false, 1.5),
        (false, 2.0),
        (true, 1.0),
        (true, 2.0),
    ] {
        let divisor = if simple { 1.0 } else { CONTINUOUS };
        let style = Style::new(Choices {
            density: tier,
            corner_scale: scale,
            simple_corners: simple,
            ..Choices::default()
        });
        let pill_view = super::super::capsule([make()])
            .align(Align::Start, Align::Start)
            .styled_in(&style);
        let pill_node = crate::draw::drawn(pill_view, 200.0, 60.0);
        assert!((pill_node.place.height - expected_capsule).abs() < 0.01);
        if (scale - 1.0).abs() < 1e-6 {
            assert!((pill_node.look.radii[0] - expected_radius).abs() < 0.01);
        }
        let btn = &pill_node.children[0].children[0];
        assert!(
            (btn.place.width - expected_btn).abs() < 0.01
                && (btn.place.height - expected_btn).abs() < 0.01,
            "{tier:?} button placed {}x{}, expected {expected_btn}",
            btn.place.width,
            btn.place.height
        );
        assert_eq!(btn.look.fill, expected_fill(&style));
        let outer_r = pill_node
            .look
            .drawn_radii(pill_node.place.width, pill_node.place.height)[0];
        let inner_r = btn.look.drawn_radii(btn.place.width, btn.place.height)[0];
        assert!(
            ((outer_r - inner_r) - super::super::CAPSULE_ROOM / divisor).abs() < 1e-4,
            "{tier:?} scale={scale} simple={simple}: outer={outer_r} inner={inner_r}"
        );
    }
}

#[test]
fn capsule_styles_buttons_across_density_tiers_with_concentric_radii() {
    use crate::{
        button::{Button, icon_button},
        view::{icon, label},
    };
    use meridian_style::Density;

    type CapsuleButtonCase = (fn() -> Button<()>, fn(&Style) -> Option<crate::view::Fill>);
    let variants: [CapsuleButtonCase; 3] = [
        (
            || icon_button("document-edit-symbolic", "Edit").on_press(()),
            |_| None,
        ),
        (
            || {
                icon_button("document-edit-symbolic", "Edit")
                    .suggested()
                    .on_press(())
            },
            |style| Some(style.accent.button.into()),
        ),
        (
            || {
                icon_button("user-trash-symbolic", "Delete")
                    .destructive()
                    .on_press(())
            },
            |style| Some(style.destructive.button.into()),
        ),
    ];
    for (tier, btn, cap, rad) in [
        (Density::Compact, 24.0, 30.0, 8.0),
        (Density::Default, 28.0, 34.0, 9.0),
        (Density::Comfortable, 32.0, 38.0, 10.0),
    ] {
        crate::density::with_density(tier, || {
            for (make, fill) in variants {
                assert_capsule_button_geometry(make, tier, btn, cap, rad, fill);
            }
            let _view = super::super::capsule([empty::<()>()]);
            let _label = super::super::capsule([label::<()>("1/3")]);
            let _icon = super::super::capsule([icon::<()>("emblem-ok-symbolic", 16.0)]);
            let _row = super::super::capsule([crate::row![label::<()>("A")]]);
            let _dropdown = super::super::capsule([crate::dropdown(["A", "B"], 0, |_| ())]);
        });
    }
}

#[test]
fn disabled_action_pill_item_uses_single_insensitive_dimming() {
    let pill = super::super::action_pill([
        super::super::PillAction::new("edit-copy-symbolic", "Copy", None::<()>),
        super::super::PillAction::new("user-trash-symbolic", "Delete", Some(())),
    ]);
    let root = crate::draw::drawn(pill, 300.0, 60.0);
    let row = &root.children[0];
    let disabled = &row.children[0];
    let enabled = &row.children[1];
    assert!(disabled.handlers.insensitive());
    assert_eq!(disabled.look.opacity, 1.0);
    assert!(!enabled.handlers.insensitive());
    assert_eq!(enabled.look.opacity, 1.0);
}

#[test]
fn action_pill_clearance_matches_rendered_pill_and_scales_with_context_and_safe_area() {
    use std::cell::Cell;

    use crate::{App, Body, Context, Page, WidgetLayout, testing::AppDriver};

    struct PillApp {
        selecting: bool,
        observed_clearance: Cell<f32>,
        observed_live: Cell<f32>,
    }

    impl App for PillApp {
        type Message = bool;

        fn update(&mut self, selecting: bool) {
            self.selecting = selecting;
        }

        fn body(&self, cx: &Context) -> Body<bool> {
            let live = cx.bottom_clearance();
            self.observed_live.set(live);
            let bottom = if self.selecting {
                Page::action_pill_clearance(cx)
            } else {
                live
            };
            self.observed_clearance.set(bottom);
            let list = crate::scroll(crate::Axis::Down, empty().min_size(200.0, 900.0))
                .scroll_insets(crate::toolbar_height(cx.style().corner_scale), bottom)
                .expand();
            let mut page = Page::new(list).title("Tracks").under_toolbar();
            if self.selecting {
                page = page.action_pill([super::super::PillAction::new(
                    "user-trash-symbolic",
                    "Remove",
                    Some(false),
                )]);
            }
            Body::page(page)
        }
    }

    let standard =
        super::super::PILL + super::super::PILL_BOTTOM + crate::app_window::BOTTOM_BAR_INSET;
    assert!((Page::action_pill_clearance_for(0.0) - standard).abs() < 1e-4);
    assert!((Page::action_pill_clearance_for(18.0) - (standard + 18.0)).abs() < 1e-4);
    assert!((Page::action_pill_clearance_for(-12.0) - standard).abs() < 1e-4);
    assert!((Page::action_pill_clearance_for(f32::NAN) - standard).abs() < 1e-4);
    assert!((Page::action_pill_clearance_for(f32::INFINITY) - standard).abs() < 1e-4);

    // Rendered action_pill sits at [H - (PILL + PILL_BOTTOM) .. H - PILL_BOTTOM],
    // leaving BOTTOM_BAR_INSET (12 px) breathing room below action_pill_clearance.
    let pill = super::super::action_pill([super::super::PillAction::new(
        "user-trash-symbolic",
        "Delete",
        Some(()),
    )]);
    let page_h = 400.0;
    let root = crate::draw::drawn(crate::overlay![pill].expand(), 460.0, page_h);
    let pill_node = &root.children[0];
    let rendered_footprint = page_h - pill_node.place.y;
    assert!(
        (rendered_footprint - (super::super::PILL + super::super::PILL_BOTTOM)).abs() < 0.5,
        "rendered pill footprint {rendered_footprint} vs {}",
        super::super::PILL + super::super::PILL_BOTTOM
    );
    assert!(
        (Page::action_pill_clearance_for(0.0)
            - rendered_footprint
            - crate::app_window::BOTTOM_BAR_INSET)
            .abs()
            < 0.5
    );

    let default_cx = Context::of(&Style::new(Choices {
        corner_scale: 1.0,
        ..Choices::default()
    }));
    assert!((Page::action_pill_clearance(&default_cx) - standard).abs() < 1e-4);

    let large_corner_cx = Context::of(&Style::new(Choices {
        corner_scale: 3.0,
        ..Choices::default()
    }));
    let expected_large_corner =
        super::super::PILL + super::super::PILL_BOTTOM + crate::app_window::window_inset(3.0);
    assert!((Page::action_pill_clearance(&large_corner_cx) - expected_large_corner).abs() < 1e-4);

    // Curved-display or taller live bottom_clearance wins without double-counting.
    let mut curved_cx = Context::of(&Style::new(Choices::default()));
    curved_cx.window = Some(crate::app::WindowFacts {
        bottom_clearance: 108.0,
        ..crate::app::WindowFacts::default()
    });
    assert!((Page::action_pill_clearance(&curved_cx) - 108.0).abs() < 1e-4);

    // Live AppDriver check: frame 0 entering selection mode (cx.bottom_clearance == 0)
    // and settled frame 1 (cx.bottom_clearance == 84) both compute the exact same clearance.
    let mut driver = AppDriver::with_size(480.0, 500.0, |_| PillApp {
        selecting: false,
        observed_clearance: Cell::new(0.0),
        observed_live: Cell::new(0.0),
    });
    assert_eq!(driver.with(|app| app.observed_clearance.get()), 0.0);

    driver.send(true);
    assert!(
        (driver.with(|app| app.observed_live.get()) - standard).abs() < 0.5,
        "live cx.bottom_clearance must settle at {standard}, got {}",
        driver.with(|app| app.observed_live.get())
    );
    assert!(
        (driver.with(|app| app.observed_clearance.get()) - standard).abs() < 0.5,
        "Page::action_pill_clearance must stay at {standard} without double counting, got {}",
        driver.with(|app| app.observed_clearance.get())
    );

    driver.send(false);
    assert_eq!(driver.with(|app| app.observed_clearance.get()), 0.0);
}
