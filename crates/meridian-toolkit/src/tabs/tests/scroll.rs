use super::super::{TabItem, tab_bar, tab_bar_items};
use super::{assert_tab_bar_glass_count, find_y};
use crate::{
    Role, WidgetLayout,
    app_window::{AppWindow, Body, Page, TOOLBAR},
    draw::{drawn, find_scroll},
    navigation::CAPSULE,
    tree::Node,
    view::{Align, Axis, Key, View, empty},
};

#[test]
fn tab_bar_hides_scrollbar_and_aligns_symmetrically_with_toolbar_capsules() {
    let overflowing: View<usize> = tab_bar_items(
        (0..6).map(|i| TabItem::new(format!("Document {i}"))),
        0,
        |i| i,
        |i| 100 + i,
    )
    .on_new_tab(99)
    .into();
    let node = drawn(overflowing, 260.0, 60.0);
    let scrolled = find_scroll(&node).expect("tab list scroll");
    assert!(scrolled.most > 0.0, "tabs should overflow at 260 px");
    assert!(
        !scrolled.has_bar(),
        "TabBar must hide horizontal scrollbar even when overflowing"
    );
    assert!(
        (node.place.height - CAPSULE).abs() < 0.01,
        "TabBar height must equal CAPSULE ({CAPSULE}), got {}",
        node.place.height
    );

    let fractional: View<()> = crate::centered_row(
        empty().min_size(60.0, CAPSULE),
        crate::scroll(
            Axis::Across,
            empty()
                .min_size(120.4, CAPSULE)
                .align(Align::Start, Align::Center),
        )
        .max_content_size(f32::INFINITY),
        empty().min_size(60.0, CAPSULE),
    );
    let centered_node = drawn(fractional, 500.0, CAPSULE);
    let centered_scroll = find_scroll(&centered_node).expect("centered scroll");
    assert!(
        centered_scroll.most.abs() < f32::EPSILON,
        "fractional natural width must not leave spurious scroll overflow, got {}",
        centered_scroll.most
    );

    let _loop = meridian_loop::Loop::new().expect("loop");
    let noop: std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)> = std::rc::Rc::new(|_| {});
    let window = AppWindow::on_run(None, crate::About::default(), &noop);
    let bar = tab_bar_items([TabItem::new("First")], 0, |_| 1_u8, |_| 2_u8).on_new_tab(3);
    let body = Body::page(Page::new(empty::<u8>().expand()).middle(bar));
    let surface = window.managed_window(
        Key::of("main"),
        crate::surface::WindowOptions::default(),
        body,
        noop,
        std::rc::Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 700.0, 400.0);
    let (tab_y, tab_h) = find_y(&root, 0.0, &|a| a.role == Some(Role::Tab)).expect("tab");
    let (menu_y, menu_h) =
        find_y(&root, 0.0, &|a| a.name.as_deref() == Some("Window Menu")).expect("window menu");
    assert!(
        (tab_y - menu_y).abs() < 0.01 && (tab_h - menu_h).abs() < 0.01,
        "tab ({tab_y}, {tab_h}) must align with Window Menu ({menu_y}, {menu_h})"
    );
    let (list_y, list_h) =
        find_y(&root, 0.0, &|a| a.role == Some(Role::TabList)).expect("tab list");
    assert!(
        list_y + list_h <= TOOLBAR + 0.01,
        "tab list ({list_y}..{}) must stay within TOOLBAR ({TOOLBAR})",
        list_y + list_h
    );
}

fn assert_glass_tab_face(
    face: &Node<usize>,
    style: &meridian_style::Style,
    scheme: meridian_style::Scheme,
    chosen: bool,
) {
    use crate::view::Paint;
    use meridian_style::Scheme;

    if chosen {
        let (fill, hover, pressed) = match scheme {
            Scheme::Light => (0.12, 0.16, 0.20),
            Scheme::Dark => (0.14, 0.18, 0.22),
        };
        assert_eq!(face.look.fill, Some(Paint::Foreground(fill).into()));
        assert_eq!(face.look.hovered, Some(Paint::Foreground(hover).into()));
        assert_eq!(face.look.pressed, Some(Paint::Foreground(pressed).into()));
        assert_eq!(face.look.border, Some((1.0, style.inset().rim.into())));
    } else {
        assert_eq!(face.look.fill, None);
        assert_eq!(face.look.hovered, Some(Paint::Foreground(0.08).into()));
        assert_eq!(face.look.pressed, Some(Paint::Foreground(0.14).into()));
        assert_eq!(face.look.border, None);
    }
}

fn assert_glass_tab_bar(scheme: meridian_style::Scheme, shadows: bool) {
    use crate::view::Glass;
    use crate::view::widget::material::surface_glass;
    use meridian_style::{Choices, Style, Tier};

    let style = Style::new(Choices {
        app: true,
        scheme,
        glass: true,
        glass_apps: true,
        shadows,
        ..Choices::default()
    });
    let bar = View::from(
        tab_bar(
            ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"],
            1,
            |i| i,
            |i| 10 + i,
        )
        .on_new_tab(99),
    )
    .styled_in(&style);
    let root = drawn(bar, 1100.0, 50.0);

    let expected_glass = Glass::for_tier(&style, Tier::Bar);
    let expected_tokens = surface_glass(&style, Tier::Bar);
    let expected_shadow = shadows.then(|| crate::controls::cast(style.shadows.bar));

    let tab_pills = &root.children[0].children[0].children[0].children;
    assert_eq!(tab_pills.len(), 5);
    for (index, pill) in tab_pills.iter().enumerate() {
        assert_eq!(pill.look.glass, Some(expected_glass));
        assert_eq!(pill.look.fill, Some(expected_tokens.fill.into()));
        assert_eq!(
            pill.look.foreground,
            Some(expected_tokens.foreground.into())
        );
        assert_eq!(pill.look.border, None);
        assert_eq!(pill.look.box_shadow, expected_shadow);
        assert_eq!(pill.look.held_lens, None);
        assert_glass_tab_face(&pill.children[0], &style, scheme, index == 1);
    }

    let new_tab = &root.children[1];
    assert_eq!(new_tab.look.glass, Some(expected_glass));
    assert_eq!(new_tab.look.fill, Some(expected_tokens.fill.into()));
    assert_eq!(
        new_tab.look.foreground,
        Some(expected_tokens.foreground.into())
    );
    assert_eq!(new_tab.look.border, None);
    assert_eq!(new_tab.look.box_shadow, expected_shadow);

    assert_tab_bar_glass_count(&root, &style, 6, "5 tabs + new-tab button glass");
}

#[test]
fn floating_tabs_use_tier_bar_app_glass_in_dark_and_light_schemes_with_crisp_states() {
    for scheme in [meridian_style::Scheme::Dark, meridian_style::Scheme::Light] {
        for shadows in [true, false] {
            assert_glass_tab_bar(scheme, shadows);
        }
    }
}

fn assert_solid_tab_bar(
    scheme: meridian_style::Scheme,
    glass: bool,
    glass_apps: bool,
    shadows: bool,
) {
    use crate::view::Paint;
    use meridian_style::{Choices, Style};

    let style = Style::new(Choices {
        app: true,
        scheme,
        glass,
        glass_apps,
        shadows,
        ..Choices::default()
    });
    let bar = View::from(tab_bar(["Alpha", "Beta"], 0, |i| i, |i| 10 + i).on_new_tab(99))
        .styled_in(&style);
    let root = drawn(bar, 600.0, 50.0);

    let expected_shadow = shadows.then(|| crate::controls::cast(style.shadows.bar));
    let tab_pills = &root.children[0].children[0].children[0].children;
    assert_eq!(tab_pills.len(), 2);
    for (index, pill) in tab_pills.iter().enumerate() {
        assert_eq!(pill.look.glass, None);
        assert_eq!(pill.look.fill, Some(style.sidebar.background.into()));
        assert_eq!(pill.look.foreground, Some(style.sidebar.foreground.into()));
        assert_eq!(pill.look.border, Some((1.0, style.sidebar.rim.into())));
        assert_eq!(pill.look.box_shadow, expected_shadow);
        assert_eq!(pill.look.held_lens, None);

        let face = &pill.children[0];
        let (fill, hover, pressed) = if index == 0 {
            (Some(Paint::Foreground(0.10).into()), 0.14, 0.18)
        } else {
            (None, 0.06, 0.12)
        };
        assert_eq!(face.look.fill, fill);
        assert_eq!(face.look.hovered, Some(Paint::Foreground(hover).into()));
        assert_eq!(face.look.pressed, Some(Paint::Foreground(pressed).into()));
        assert_eq!(face.look.border, None);
    }

    assert_tab_bar_glass_count(&root, &style, 0, "solid fallback emits zero glass");
}

#[test]
fn floating_tabs_fall_back_to_solid_surface_and_rim_when_app_glass_off() {
    for scheme in [meridian_style::Scheme::Dark, meridian_style::Scheme::Light] {
        for (glass, glass_apps) in [(true, false), (false, true)] {
            for shadows in [true, false] {
                assert_solid_tab_bar(scheme, glass, glass_apps, shadows);
            }
        }
    }
}

#[test]
fn vertical_wheel_scrolls_overflowing_tab_bar_even_over_vertical_page() {
    use std::time::Instant;

    use crate::{
        WidgetLayout,
        input::Fingers,
        seat::Input,
        tree::Shown,
        view::{Align, Axis, Finger, Modifiers, ScrollSource, empty, scroll},
    };

    let tabs = (0..8).map(|i| format!("Document {i}"));
    let bar: View<usize> = tab_bar(tabs, 0, |i| i, |i| 100 + i).into();
    let overlaid: View<usize> = crate::overlay![
        scroll(Axis::Down, empty().min_size(260.0, 600.0)),
        bar.align(Align::Fill, Align::Start),
    ]
    .into();
    let mut root = drawn(overlaid, 260.0, 200.0);

    let read_offset = |node: &crate::tree::Node<usize>| match &node.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => panic!("expected scroll node"),
    };
    let page_offset = |root: &crate::tree::Node<usize>| read_offset(&root.children[0]);
    let tab_offset = |root: &crate::tree::Node<usize>| read_offset(&root.children[1].children[0]);

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 80.0,
            y: 20.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.take(
        &mut root,
        &Input::Scroll {
            dx: 0.0,
            dy: 1.0,
            notches: true,
            keys: Modifiers::default(),
            source: ScrollSource::Wheel,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(
        tab_offset(&root) > 0.0,
        "vertical wheel over overflowing TabBar must scroll horizontally"
    );
    assert!(
        page_offset(&root).abs() < f32::EPSILON,
        "vertical wheel over overlaid TabBar must not scroll the vertical page behind it"
    );

    let after_vertical = tab_offset(&root);
    fingers.take(
        &mut root,
        &Input::Scroll {
            dx: 1.0,
            dy: 0.0,
            notches: true,
            keys: Modifiers::default(),
            source: ScrollSource::Wheel,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(
        tab_offset(&root) > after_vertical,
        "horizontal wheel must continue scrolling overflowing TabBar"
    );
}
