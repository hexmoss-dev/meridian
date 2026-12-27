use super::super::Focus;
use super::Told;
use super::buttons;
use super::focused;
use super::tap;
use crate::Widget;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::WidgetLook;
use crate::draw::drawn;
use crate::input::id_of;
use crate::tree::Node;
use crate::tree::Place;
use crate::tree::Shown;
use crate::view::Axis;
use crate::view::Key;
use crate::view::Keysym;
use crate::view::View;
use crate::view::column;
use crate::view::empty;
use crate::view::entry;
use crate::view::scroll;
use meridian_text::Typesetter;
use std::time::Instant;

#[test]
fn tab_goes_round_the_views_that_take_the_focus_and_enter_presses_it() {
    let mut root = drawn(buttons(), 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert_eq!(tap(&mut focus, &mut root, Keysym::Return, false), []);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::space, false),
        [Told::Pressed(1)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, true);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
}

#[test]
fn a_modal_view_keeps_the_focus_until_it_goes() {
    let dialog = |modal: bool| {
        let sheet = crate::column![
            empty().min_size(10.0, 10.0).on_press(Told::Pressed(2)),
            empty().min_size(10.0, 10.0).on_press(Told::Pressed(3)),
        ];
        crate::column![
            empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
            empty().min_size(10.0, 10.0).on_press(Told::Pressed(1)),
            if modal { sheet.modal() } else { sheet },
        ]
    };
    let mut root = drawn(dialog(false), 10.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    root.update(dialog(true).into(), &mut Vec::new());
    focus.mark(&mut root);
    assert_eq!(focus.node, None, "the focus left what is under the dialog");
    let pressed = |focus: &mut Focus, root: &mut Node<Told>| {
        tap(focus, root, Keysym::Tab, false);
        tap(focus, root, Keysym::Return, false)
    };
    assert_eq!(pressed(&mut focus, &mut root), [Told::Pressed(2)]);
    assert_eq!(pressed(&mut focus, &mut root), [Told::Pressed(3)]);
    assert_eq!(pressed(&mut focus, &mut root), [Told::Pressed(2)]);
    root.update(dialog(false).into(), &mut Vec::new());
    focus.mark(&mut root);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)],
        "back where it was"
    );
}

#[test]
fn up_down_home_and_end_move_the_focus_within_what_has_the_arrows() {
    let mut root = drawn(buttons().arrow_navigation(), 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Down, false);
    focus.mark(&mut root);
    assert_eq!(focused(&root), [true, false, false]);
    tap(&mut focus, &mut root, Keysym::Down, false);
    tap(&mut focus, &mut root, Keysym::Down, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
    tap(&mut focus, &mut root, Keysym::Up, false);
    tap(&mut focus, &mut root, Keysym::Up, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );
    tap(&mut focus, &mut root, Keysym::End, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
    tap(&mut focus, &mut root, Keysym::Home, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );

    let mut root = drawn(buttons(), 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Down, false);
    assert_eq!(tap(&mut focus, &mut root, Keysym::Return, false), []);
}

#[test]
fn the_scroll_view_the_keyboard_moves_the_focus_in_shows_it() {
    let buttons = (0..10).map(|at| empty().min_size(10.0, 10.0).on_press(Told::Pressed(at)));
    let mut root = drawn(
        scroll(Axis::Down, column(buttons)).arrow_navigation(),
        10.0,
        30.0,
    );
    let mut focus = Focus::default();
    focus.keyboard(true);
    let mut moved = |keysym, times| {
        for _ in 0..times {
            tap(&mut focus, &mut root, keysym, false);
        }
        let whole = Place {
            width: 10.0,
            height: 30.0,
            ..Place::default()
        };
        focus.allocate(&mut root, whole, &mut Typesetter::default());
        match &root.shown {
            Shown::Scroll(scrolled) => scrolled.offset,
            _ => unreachable!("a scroll view"),
        }
    };
    assert_eq!(moved(Keysym::Down, 5), 20.0, "the fifth at the bottom");
    assert_eq!(moved(Keysym::Up, 1), 20.0, "the fourth in sight already");
    assert_eq!(moved(Keysym::Up, 3), 0.0, "the first at the top");
}

#[test]
fn a_view_kept_from_the_focus_pressed_leaves_it_where_it_was() {
    let view = crate::column![
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
        empty()
            .min_size(10.0, 10.0)
            .on_press(Told::Pressed(1))
            .focusable(false),
    ]
    .on_press(Told::Pressed(2));
    let mut root = drawn(view, 10.0, 20.0);
    let mut focus = Focus::default();
    let mut typesetter = Typesetter::default();
    focus.pressed(
        &mut root,
        (5.0, 5.0),
        false,
        false,
        Instant::now(),
        &mut typesetter,
    );
    focus.pressed(
        &mut root,
        (5.0, 15.0),
        false,
        false,
        Instant::now(),
        &mut typesetter,
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );
}

#[test]
fn the_focus_shows_once_it_came_by_the_keyboard() {
    let mut root = drawn(buttons(), 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.pressed(
        &mut root,
        (5.0, 25.0),
        true,
        false,
        Instant::now(),
        &mut Typesetter::default(),
    );
    focus.mark(&mut root);
    assert_eq!(focused(&root), [false, false, false]);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    focus.mark(&mut root);
    assert_eq!(focused(&root), [true, false, false]);
    focus.keyboard(false);
    focus.mark(&mut root);
    assert_eq!(focused(&root), [false, false, false]);
}

#[test]
fn an_insensitive_view_loses_the_focus_and_takes_it_back_once_sensitive() {
    let typed = |sensitive| {
        crate::column![
            empty()
                .min_size(10.0, 10.0)
                .autofocus()
                .enabled(sensitive)
                .on_key(|keystroke| {
                    (keystroke.pressed && keystroke.keysym == Keysym::a)
                        .then(|| Told::Typed("a".to_owned()))
                })
        ]
    };
    let mut root = drawn(typed(true), 10.0, 10.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    assert_eq!(focus.node, id_of(&root.children[0]));
    root.update(typed(false).into(), &mut Vec::new());
    focus.mark(&mut root);
    assert_eq!(focus.node, None);
    assert_eq!(tap(&mut focus, &mut root, Keysym::a, false), []);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, None, "Tab skips it");
    root.update(typed(true).into(), &mut Vec::new());
    focus.mark(&mut root);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::a, false),
        [Told::Typed("a".to_owned())]
    );
}

#[test]
fn a_view_showing_the_focus_within_it_shows_it_for_what_is_in_it() {
    let pill = crate::column![
        crate::row![
            entry::<Told>("text").autofocus(),
            empty().min_size(10.0, 10.0)
        ]
        .focus_within(),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
    ];
    let mut root = drawn(pill, 100.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let ringed = &root.children[0];
    assert!(ringed.touched.focused);
    assert!(!ringed.children[0].touched.focused, "no ring of its own");
    assert!(ringed.children[0].touched.typing, "its caret shows");
    tap(&mut focus, &mut root, Keysym::Tab, false);
    focus.mark(&mut root);
    assert!(!root.children[0].touched.focused);
    assert!(root.children[1].touched.focused);
}

#[test]
fn a_view_asking_for_the_focus_hands_it_to_the_first_in_it_taking_it() {
    let form = crate::column![
        empty::<Told>()
            .min_size(10.0, 10.0)
            .on_press(Told::Pressed(0)),
        crate::row![
            empty().min_size(10.0, 10.0),
            entry("first"),
            entry("second")
        ]
        .key("form"),
    ];
    let mut root = drawn(form, 200.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    assert!(root.ask_focus_keyed(Key::of("form"), false));
    focus.mark(&mut root);
    assert_eq!(focus.node, id_of(&root.children[1].children[1]));
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[1].children[2]));
}

#[test]
fn tab_from_a_view_not_taking_the_focus_goes_to_the_next_after_it() {
    let form = crate::column![
        empty::<Told>()
            .min_size(10.0, 10.0)
            .on_press(Told::Pressed(0)),
        crate::row![empty().min_size(10.0, 10.0)].autofocus(),
        entry("after"),
    ];
    let mut root = drawn(form, 200.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    assert_eq!(focus.node, id_of(&root.children[1]));
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[2]));
    focus.node = id_of(&root.children[1]);
    tap(&mut focus, &mut root, Keysym::Tab, true);
    assert_eq!(
        focus.node,
        id_of(&root.children[0]),
        "and back, the one before"
    );
}

#[test]
fn views_reading_the_focus_are_told_as_it_comes_and_goes() {
    let view = crate::column![
        crate::row![entry::<Told>("text").autofocus()]
            .on_focus(|focused| Told::Focused(0, focused)),
        empty()
            .min_size(10.0, 10.0)
            .on_press(Told::Pressed(0))
            .on_focus(|focused| Told::Focused(1, focused)),
    ];
    let mut root = drawn(view, 100.0, 40.0);
    let mut focus = Focus::default();
    let mut told = Vec::new();
    focus.tell(&mut root, &mut told);
    assert!(told.is_empty(), "not while the surface lacks the keyboard");
    focus.keyboard(true);
    focus.tell(&mut root, &mut told);
    assert_eq!(told, [Told::Focused(0, true)]);
    told.clear();
    focus.tell(&mut root, &mut told);
    assert!(told.is_empty(), "told once");
    tap(&mut focus, &mut root, Keysym::Tab, false);
    focus.tell(&mut root, &mut told);
    assert_eq!(told, [Told::Focused(0, false), Told::Focused(1, true)]);
    told.clear();
    focus.keyboard(false);
    focus.tell(&mut root, &mut told);
    assert_eq!(told, [Told::Focused(1, false)]);
}

#[test]
fn explicit_focus_request_is_not_overwritten_on_modal_exit() {
    let page = |show_modal: bool| -> View<Told> {
        let base = crate::column![
            empty()
                .min_size(10.0, 10.0)
                .on_press(Told::Pressed(0))
                .key("first"),
            empty()
                .min_size(10.0, 10.0)
                .on_press(Told::Pressed(1))
                .key("second"),
        ];
        let over = show_modal.then(|| {
            crate::overlay![
                empty()
                    .min_size(10.0, 10.0)
                    .on_press(Told::Pressed(2))
                    .autofocus()
            ]
            .modal()
            .key("sheet")
        });
        crate::overlay![base, ..over].into()
    };

    let mut root = Node::new(page(false));
    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let bounds = Place {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut focus = Focus::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    focus.allocate(&mut root, bounds, &mut typesetter);
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );

    // Open modal while first button holds focus.
    root.update(page(true), &mut Vec::new());
    focus.allocate(&mut root, bounds, &mut typesetter);
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
    focus.tell(&mut root, &mut told);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(2)]
    );

    // Close modal and explicitly request focus on the second button.
    root.update(page(false), &mut Vec::new());
    focus.allocate(&mut root, bounds, &mut typesetter);
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
    assert!(root.ask_focus_keyed(crate::view::Key::of("second"), false));
    focus.tell(&mut root, &mut told);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)],
        "explicit focus request must win over restored pre-modal focus"
    );
    assert!(
        focus.modals.is_empty(),
        "pre-modal focus stack must be drained on modal exit"
    );
}

#[test]
fn awaits_drawing_does_not_loop_forever_when_node_budget_skips_focusable() {
    let view: View<Told> = crate::column![
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(1)),
    ]
    .into();
    let mut root = Node::new(view);
    assert!(super::super::awaits_drawing(&root));

    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    ids.fill_to_limit();
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
    assert!(
        !super::super::awaits_drawing(&root),
        "budget-skipped focusable children must not leave awaits_drawing permanently true"
    );
}

#[test]
fn nested_modals_restore_focus_per_level_and_preserve_chained_replacement() {
    let page = |modal_one: bool, modal_two: bool| -> View<Told> {
        let base = crate::column![
            empty()
                .min_size(10.0, 10.0)
                .on_press(Told::Pressed(0))
                .key("main-0"),
            empty()
                .min_size(10.0, 10.0)
                .on_press(Told::Pressed(1))
                .key("main-1"),
        ];
        let first = modal_one.then(|| {
            crate::overlay![crate::column![
                empty()
                    .min_size(10.0, 10.0)
                    .on_press(Told::Pressed(10))
                    .key("m1-0"),
                empty()
                    .min_size(10.0, 10.0)
                    .on_press(Told::Pressed(11))
                    .key("m1-1"),
            ]]
            .modal()
            .key("modal-1")
        });
        let second = modal_two.then(|| {
            crate::overlay![
                empty()
                    .min_size(10.0, 10.0)
                    .on_press(Told::Pressed(20))
                    .autofocus()
                    .key("m2-0")
            ]
            .modal()
            .key("modal-2")
        });
        crate::overlay![base, ..first, ..second].into()
    };

    let bounds = Place {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut root = Node::new(page(false, false));
    let mut typesetter = Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    let mut told = Vec::new();
    let mut sync = |focus: &mut Focus, root: &mut Node<Told>, view: Option<View<Told>>| {
        if let Some(view) = view {
            root.update(view, &mut Vec::new());
        }
        focus.allocate(root, bounds, &mut typesetter);
        crate::draw::unseen(root, &mut typesetter, &mut ids);
        focus.tell(root, &mut told);
    };

    // Focus main-1 before opening Modal 1.
    sync(&mut focus, &mut root, None);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );

    // Open Modal 1 and move focus to m1-1.
    sync(&mut focus, &mut root, Some(page(true, false)));
    tap(&mut focus, &mut root, Keysym::Tab, false);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(11)]
    );

    // Open Modal 2 over Modal 1.
    sync(&mut focus, &mut root, Some(page(true, true)));
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(20)]
    );

    // Close Modal 2 -> focus returns to m1-1 inside Modal 1.
    sync(&mut focus, &mut root, Some(page(true, false)));
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(11)]
    );

    // Replace Modal 1 directly with Modal 2 in one frame -> closing Modal 2 restores main-1.
    sync(&mut focus, &mut root, Some(page(false, true)));
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(20)]
    );
    sync(&mut focus, &mut root, Some(page(false, false)));
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
}
