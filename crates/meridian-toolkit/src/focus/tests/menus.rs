use super::super::Focus;
use super::Told;
use super::tap;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::tree::Place;
use crate::view::Keystroke;
use crate::view::Keysym;
use crate::view::empty;
use meridian_text::Typesetter;

#[test]
fn menu_key_and_shift_f10_queue_node_owned_context_menu_and_owned_submenu_navigates() {
    let item = empty::<Told>()
        .min_size(100.0, 40.0)
        .focusable(true)
        .autofocus()
        .context_menu(|| {
            crate::menu::menu([vec![
                crate::menu::MenuItem::submenu(
                    "More",
                    [vec![crate::menu::MenuItem::new("Deep", Told::Pressed(9))]],
                ),
                crate::menu::MenuItem::new("Direct", Told::Pressed(1)),
            ]])
        });
    let mut root = drawn(item, 200.0, 100.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    focus.key(
        &mut root,
        &Keystroke {
            keysym: Keysym::F10,
            plain: Keysym::F10,
            text: String::new(),
            modifiers: crate::view::Modifiers {
                shift: true,
                ..Default::default()
            },
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: None,
        },
        &mut typesetter,
        &mut told,
    );
    assert_eq!(focus.pressed.context_menus.len(), 1);
    let menu = focus.pressed.context_menus.remove(0);
    assert!(menu.keyed);
    assert_eq!(menu.touch, None);
    assert!(root.open_context_menu(menu));
    let popover = root.popover.as_mut().expect("context menu opened");
    popover.root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    let mut ids = crate::draw::Ids::default();
    crate::draw::unseen(&mut popover.root, &mut typesetter, &mut ids);
    let mut menu_focus = Focus::default();
    menu_focus.keyboard(true);
    menu_focus.mark(&mut popover.root);

    // Right arrow on "More" opens its cascading submenu popover without telling the app.
    let told = tap(&mut menu_focus, &mut popover.root, Keysym::Right, false);
    assert_eq!(told, []);
    assert_eq!(menu_focus.pressed.opened.len(), 1);
    let open_id = menu_focus.pressed.opened.remove(0);
    assert!(popover.root.open_popover(open_id, true));
}

#[test]
fn inline_submenu_navigates_in_place_on_right_and_left() {
    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let inline_item = empty::<Told>()
        .min_size(100.0, 40.0)
        .focusable(true)
        .autofocus()
        .context_menu(|| {
            crate::menu::menu([vec![
                crate::menu::MenuItem::inline_submenu(
                    "More",
                    [vec![crate::menu::MenuItem::new("Deep", Told::Pressed(9))]],
                ),
                crate::menu::MenuItem::new("Direct", Told::Pressed(1)),
            ]])
        });
    let mut inline_root = drawn(inline_item, 200.0, 100.0);
    let mut inline_focus = Focus::default();
    inline_focus.keyboard(true);
    inline_focus.mark(&mut inline_root);
    let inline_id = crate::input::id_of(&inline_root).expect("root id");
    assert!(
        inline_root.open_context_menu(crate::input::ContextMenuOpen {
            id: inline_id,
            local: (0.0, 0.0),
            keyed: true,
            touch: None,
            builtin_text: false,
        })
    );
    let inline_popover = inline_root.popover.as_mut().expect("inline menu opened");
    inline_popover.root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut inline_popover.root, &mut typesetter, &mut ids);
    let mut inline_menu_focus = Focus::default();
    inline_menu_focus.keyboard(true);
    inline_menu_focus.mark(&mut inline_popover.root);

    let told = tap(
        &mut inline_menu_focus,
        &mut inline_popover.root,
        Keysym::Right,
        false,
    );
    assert_eq!(told, []);
    assert_eq!(inline_menu_focus.pressed.switches.len(), 1);
    let (switch_id, page) = inline_menu_focus.pressed.switches.remove(0);
    assert!(inline_popover.root.switch_stack(switch_id, page));
    inline_popover.root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut inline_popover.root, &mut typesetter, &mut ids);
    inline_menu_focus.mark(&mut inline_popover.root);

    let told = tap(
        &mut inline_menu_focus,
        &mut inline_popover.root,
        Keysym::Left,
        false,
    );
    assert_eq!(told, []);
    assert_eq!(inline_menu_focus.pressed.switches.len(), 1);
    let (back_id, parent) = inline_menu_focus.pressed.switches.remove(0);
    assert!(inline_popover.root.switch_stack(back_id, parent));
}

#[test]
fn menu_arrow_navigation_wraps_at_ends() {
    let view = crate::menu::menu([vec![
        crate::menu::MenuItem::new("First", Told::Pressed(1)),
        crate::menu::MenuItem::new("Second", Told::Pressed(2)),
        crate::menu::MenuItem::new("Third", Told::Pressed(3)),
    ]]);
    let mut root = drawn(view, 220.0, 200.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.settle(&mut root);
    // Starts autofocused on First; pressing Up wraps to Third.
    tap(&mut focus, &mut root, Keysym::Up, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        vec![Told::Pressed(3)]
    );
    // Pressing Down from Third wraps back to First.
    tap(&mut focus, &mut root, Keysym::Down, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        vec![Told::Pressed(1)]
    );
}

fn step_on_left_right(keystroke: &crate::Keystroke) -> Option<Told> {
    if !keystroke.pressed {
        return None;
    }
    match keystroke.keysym {
        Keysym::Left => Some(Told::Pressed(100)),
        Keysym::Right => Some(Told::Pressed(101)),
        _ => None,
    }
}

fn apply_inline_switch(
    focus: &mut Focus,
    root: &mut crate::tree::Node<Told>,
    typesetter: &mut Typesetter,
    ids: &mut crate::draw::Ids,
) {
    assert_eq!(focus.pressed.switches.len(), 1);
    let (switch_id, page) = focus.pressed.switches.remove(0);
    assert!(root.switch_stack(switch_id, page));
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 220.0,
            height: 200.0,
        },
        typesetter,
    );
    crate::draw::unseen(root, typesetter, ids);
    focus.mark(root);
}

#[test]
fn menu_on_key_left_right_yields_to_cascading_submenu() {
    let cascading = crate::density::with_inline_submenus(false, || {
        crate::menu::menu([vec![
            crate::menu::MenuItem::submenu(
                "More",
                [vec![crate::menu::MenuItem::new("Deep", Told::Pressed(9))]],
            ),
            crate::menu::MenuItem::new("Direct", Told::Pressed(1)),
        ]])
        .on_key(step_on_left_right)
    });
    let mut root = drawn(cascading, 220.0, 200.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);

    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Right, false),
        vec![],
        "Right on cascading submenu row opens submenu without stepping"
    );
    assert_eq!(focus.pressed.opened.len(), 1);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Left, false),
        vec![Told::Pressed(100)],
        "Left on root menu steps to previous top-level menu"
    );
}

#[test]
fn menu_on_key_left_right_yields_to_inline_submenu() {
    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut inline = crate::menu::menu([vec![
        crate::menu::MenuItem::inline_submenu(
            "More",
            [vec![crate::menu::MenuItem::new("Deep", Told::Pressed(9))]],
        ),
        crate::menu::MenuItem::new("Direct", Told::Pressed(1)),
    ]])
    .on_key(step_on_left_right);
    inline.in_style(&meridian_style::Style::new(
        meridian_style::Choices::default(),
    ));
    let mut root = crate::tree::Node::new(inline);
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 220.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);

    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Right, false),
        vec![],
        "Right on inline submenu row enters submenu without stepping"
    );
    apply_inline_switch(&mut focus, &mut root, &mut typesetter, &mut ids);

    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Left, false),
        vec![],
        "Left inside inline submenu returns to parent page without stepping"
    );
    apply_inline_switch(&mut focus, &mut root, &mut typesetter, &mut ids);

    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Left, false),
        vec![Told::Pressed(100)],
        "Left back on root menu steps to previous top-level menu"
    );
}
