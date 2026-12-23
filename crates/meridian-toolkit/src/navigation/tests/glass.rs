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

fn floating_app_glass_cases() -> [(&'static str, ViewBuilder); 11] {
    use crate::{Insets, label};
    [
        ("capsule", || super::super::capsule([empty::<()>()])),
        ("pill", || {
            super::super::pill(label("Title"), Insets::x(10.0))
        }),
        ("floating_surface", || {
            super::super::floating_surface(label("Filter"), Insets::all(6.0))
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
