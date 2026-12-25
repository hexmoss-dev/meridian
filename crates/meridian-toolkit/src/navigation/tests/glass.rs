use crate::view::View;
use crate::view::empty;
use meridian_style::Choices;
use meridian_style::Style;

type ViewBuilder = fn() -> View<()>;

fn view_emits_glass(view: View<()>, style: &Style) -> bool {
    use meridian_canvas::{Edit, NodeData};
    let edits = crate::draw::drawn_edits(view.styled_in(style), 480.0, 320.0);
    edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Node {
                node: NodeData::Glass(_),
                ..
            }
        )
    })
}

fn take_popover<M>(view: View<M>) -> Option<View<M>> {
    if let Some(popover) = view.popover {
        return Some(*popover.root);
    }
    if let crate::view::Kind::Overlay(children)
    | crate::view::Kind::Boxed(crate::view::Boxed { children, .. })
    | crate::view::Kind::Form(_, children) = view.kind
    {
        return children.into_iter().find_map(take_popover);
    }
    None
}

fn floating_app_glass_cases() -> [(&'static str, ViewBuilder); 13] {
    use crate::{Insets, label};
    [
        ("capsule", || super::super::capsule([empty::<()>()])),
        ("pill", || {
            super::super::pill(label("Title"), Insets::x(10.0))
        }),
        ("floating_surface", || {
            super::super::floating_surface(label("Filter"), Insets::all(6.0))
        }),
        ("floating_circle", || {
            super::super::floating_circle(label("Rec"), 48.0)
        }),
        ("floating_icon_button", || {
            super::super::floating_icon_button("camera-switch-symbolic", "Switch Camera")
        }),
        ("action_pill", || {
            super::super::action_pill([super::super::PillAction::new(
                "user-trash-symbolic",
                "Delete",
                Some(()),
            )])
        }),
        ("menu", || {
            crate::menu([vec![crate::MenuItem::new("Copy", ())]])
        }),
        ("popover_card", || crate::popover_card(label("Choice"))),
        ("search_bar", || {
            crate::search_bar(true, crate::search_entry("", "Find", |_| ()))
        }),
        ("toast", || crate::toast("Saved", ()).into()),
        ("banner", || crate::banner("Offline").into()),
        ("touch_bar", || {
            crate::focus::build_touch_bar_view(&[
                crate::focus::TextAction::Copy,
                crate::focus::TextAction::Paste,
            ])
        }),
        ("combo_popup", || {
            let row: View<()> = crate::combo_row("Choice", ["One", "Two"], 0, |_| ()).into();
            take_popover(row).expect("combo_row popup")
        }),
    ]
}

#[test]
fn app_glass_wires_floating_chrome_and_overlays_while_keeping_cards_and_dialogs_solid() {
    use crate::label;
    use meridian_style::Scheme;

    let floating_cases = floating_app_glass_cases();
    let solid_surfaces: [(&str, ViewBuilder); 3] = [
        ("card_list", || {
            crate::card_list([crate::list_row("Item")]).into()
        }),
        ("dialog", || {
            crate::dialog("Settings", (), label("Body"))
                .no_scrim()
                .into()
        }),
        ("alert", || {
            crate::alert("Delete?")
                .body("Cannot undo")
                .answer("Cancel", crate::Answer::Plain, ())
                .no_scrim()
                .into()
        }),
    ];

    for scheme in [Scheme::Light, Scheme::Dark] {
        let app_on = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        let app_off = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: false,
            ..Choices::default()
        });

        for (name, build) in floating_cases {
            assert!(
                view_emits_glass(build(), &app_on),
                "{name} must emit glass when app_glass() is ON ({scheme:?})"
            );
            assert!(
                !view_emits_glass(build(), &app_off),
                "{name} must emit zero glass when app_glass() is OFF ({scheme:?})"
            );
        }
        for (name, build) in solid_surfaces {
            let root = build().styled_in(&app_on);
            assert!(
                root.look.glass.is_none(),
                "{name} sheet itself must stay solid even when app_glass() is ON ({scheme:?})"
            );
        }
        assert!(
            !view_emits_glass(crate::card_list([crate::list_row("Item")]).into(), &app_on),
            "card_list rows stay solid ({scheme:?})"
        );
    }
}

#[test]
fn view_switcher_active_tab_does_not_nest_glass_inside_capsule() {
    fn find_keyed<M>(
        node: &crate::tree::Node<M>,
        target: crate::view::Key,
    ) -> Option<&crate::tree::Node<M>> {
        if node.key == Some(target) {
            return Some(node);
        }
        node.children
            .iter()
            .find_map(|child| find_keyed(child, target))
    }

    let app_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let switcher = super::super::view_switcher(["All", "Recent", "Starred"], 1, |idx| idx);
    let root = crate::draw::drawn_in_style(switcher, &app_on, 400.0, 60.0);
    assert!(root.look.glass.is_some(), "switcher capsule uses app glass");
    for idx in 0_usize..3 {
        let tab = find_keyed(&root, crate::view::Key::of(idx)).expect("tab");
        assert!(
            tab.look.glass.is_none(),
            "tab {idx} inside switcher_capsule must not nest glass"
        );
        assert!(tab.look.box_shadow.is_none());
    }
}

#[test]
fn floating_circle_and_icon_button_share_bar_glass_shadow_and_circular_radii() {
    use meridian_canvas::Contrast;
    use meridian_style::Tier;

    let glass_shadow = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let glass_no_shadow = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: false,
        ..Choices::default()
    });
    let solid_shadow = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: false,
        shadows: true,
        ..Choices::default()
    });

    let circle = super::super::floating_circle(empty::<()>(), 48.0).styled_in(&glass_shadow);
    let bar = glass_shadow.app_glass_surface(Tier::Bar);
    let glass = circle.look.glass.expect("floating_circle glass");
    assert_eq!(glass.frost, bar.frost);
    assert_eq!(glass.contrast, Contrast::Adaptive);
    assert_eq!(circle.look.fill, Some(bar.fill.into()));
    assert!(circle.look.border.is_none());
    assert!(circle.look.box_shadow.is_some());
    assert_eq!(
        circle.layout.least.map(f32::to_bits),
        [48.0_f32.to_bits(); 2]
    );
    assert_eq!(circle.look.radii.map(f32::to_bits), [24.0_f32.to_bits(); 4]);

    let no_shadow = super::super::floating_circle(empty::<()>(), 48.0).styled_in(&glass_no_shadow);
    assert!(no_shadow.look.glass.is_some());
    assert!(no_shadow.look.box_shadow.is_none());

    let solid = super::super::floating_circle(empty::<()>(), 48.0).styled_in(&solid_shadow);
    assert!(solid.look.glass.is_none());
    assert_eq!(
        solid.look.fill,
        Some(solid_shadow.sidebar.background.into())
    );
    assert_eq!(
        solid.look.border,
        Some((1.0, solid_shadow.sidebar.rim.into()))
    );
    assert!(solid.look.box_shadow.is_some());

    let btn = super::super::floating_icon_button::<()>("camera-switch-symbolic", "Switch Camera")
        .styled_in(&glass_shadow);
    assert!(btn.look.glass.is_some());
    assert!(btn.look.hovered.is_some() && btn.look.hovered != btn.look.fill);
    assert!(btn.look.pressed.is_some() && btn.look.pressed != btn.look.hovered);
    assert_eq!(
        btn.handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.role),
        Some(crate::access::Role::Button)
    );

    let solid_btn =
        super::super::floating_icon_button::<()>("camera-switch-symbolic", "Switch Camera")
            .styled_in(&solid_shadow);
    assert!(solid_btn.look.glass.is_none());
    assert_eq!(
        solid_btn.look.border,
        Some((1.0, solid_shadow.sidebar.rim.into()))
    );
    assert!(solid_btn.look.hovered.is_some() && solid_btn.look.hovered != solid_btn.look.fill);
    assert!(solid_btn.look.pressed.is_some() && solid_btn.look.pressed != solid_btn.look.hovered);

    // Circular controls keep full circular radii across all corner scales.
    for scale in [0.0_f32, 0.5, 1.0, 1.5, 2.0] {
        let scaled = Style::new(Choices {
            app: true,
            corner_scale: scale,
            ..Choices::default()
        });
        let view = super::super::floating_circle(empty::<()>(), 48.0).styled_in(&scaled);
        assert_eq!(
            view.look.drawn_radii(48.0, 48.0).map(f32::to_bits),
            [24.0_f32.to_bits(); 4]
        );
    }
}
