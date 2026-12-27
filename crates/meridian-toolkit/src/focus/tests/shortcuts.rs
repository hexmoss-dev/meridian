use super::super::Focus;
use super::Told;
use super::buttons;
use super::struck;
use super::tap;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::input::id_of;
use crate::view::Keystroke;
use crate::view::Keysym;
use crate::view::Modifiers;
use crate::view::View;
use crate::view::empty;
use crate::view::entry;
use meridian_text::Typesetter;

#[test]
fn a_shortcut_is_taken_with_nothing_focused_but_not_from_under_a_modal_view() {
    let page = |modal: bool| -> View<Told> {
        let deep = crate::column![
            empty()
                .min_size(10.0, 10.0)
                .shortcut("Escape", Told::Pressed(1))
        ];
        let over = modal.then(|| {
            empty()
                .min_size(10.0, 10.0)
                .on_press(Told::Pressed(2))
                .modal()
        });
        crate::overlay![deep, ..over].into()
    };
    for modal in [false, true] {
        let mut root = drawn(page(modal), 10.0, 30.0);
        let mut focus = Focus::default();
        let told = tap(&mut focus, &mut root, Keysym::Escape, false);
        let expected = if modal {
            vec![]
        } else {
            vec![Told::Pressed(1)]
        };
        assert_eq!(told, expected, "modal: {modal}");
    }
}

#[test]
fn a_shortcut_of_a_view_holding_the_focus_is_told_past_a_text_field() {
    let view: View<Told> = crate::column![
        entry("").on_input(Told::Typed),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
    ]
    .shortcut("<Control>q", Told::Pressed(9))
    .into();
    let mut root = drawn(view, 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    let control_q = |pressed| Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        ..struck(Keysym::q, pressed, false)
    };
    let mut typesetter = Typesetter::default();
    for focused in [false, true] {
        if focused {
            tap(&mut focus, &mut root, Keysym::Tab, false);
        }
        let mut told = Vec::new();
        for pressed in [true, false] {
            focus.key(&mut root, &control_q(pressed), &mut typesetter, &mut told);
        }
        assert_eq!(told, [Told::Pressed(9)], "focused: {focused}");
    }
    assert_eq!(tap(&mut focus, &mut root, Keysym::w, false), []);
}

#[test]
fn enter_and_space_held_with_alt_or_control_strike_shortcuts_not_the_focused_view() {
    let view: View<Told> = crate::column![empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),]
        .shortcut("<Alt>Return", Told::Pressed(8))
        .shortcut("<Control>space", Told::Pressed(9))
        .into();
    let mut root = drawn(view, 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    let mut typesetter = Typesetter::default();
    let mut held = |keysym, modifiers| {
        let mut told = Vec::new();
        for pressed in [true, false] {
            let keystroke = Keystroke {
                modifiers,
                ..struck(keysym, pressed, false)
            };
            focus.key(&mut root, &keystroke, &mut typesetter, &mut told);
        }
        told
    };
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    assert_eq!(held(Keysym::Return, alt), [Told::Pressed(8)]);
    assert_eq!(held(Keysym::space, control), [Told::Pressed(9)]);
    assert_eq!(
        held(Keysym::Return, Modifiers::default()),
        [Told::Pressed(0)]
    );
}

#[test]
fn keys_go_to_the_focused_view_then_out_through_what_it_is_in() {
    let view = crate::column![
        empty()
            .min_size(10.0, 10.0)
            .autofocus()
            .on_key(|keystroke| {
                (keystroke.pressed && keystroke.keysym == Keysym::a)
                    .then(|| Told::Typed("a".to_owned()))
            }),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
    ]
    .on_key(|keystroke| {
        (keystroke.pressed && keystroke.keysym == Keysym::Escape)
            .then(|| Told::Typed("escape".to_owned()))
    });
    let mut root = drawn(view, 10.0, 20.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::a, false),
        [Told::Typed("a".to_owned())]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Escape, false),
        [Told::Typed("escape".to_owned())]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(tap(&mut focus, &mut root, Keysym::a, false), []);
    assert_eq!(
        focus.node,
        id_of(&root.children[1]),
        "Tab went on from the view that took the focus by itself"
    );
}

#[test]
fn space_on_a_view_it_does_not_press_goes_on_to_the_shortcuts() {
    let view: View<Told> = crate::column![
        crate::lazy_grid(2, 4, (10.0, 10.0), |_| empty())
            .on_step(None, |to, keys| Told::Stepped(to, keys.shift)),
    ]
    .shortcut("space", Told::Pressed(7))
    .shortcut("<Control>space", Told::Pressed(8))
    .into();
    let mut root = drawn(view, 20.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[0]));
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::space, false),
        [Told::Pressed(7)]
    );
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    for pressed in [true, false] {
        let control_space = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            ..struck(Keysym::space, pressed, false)
        };
        focus.key(&mut root, &control_space, &mut typesetter, &mut told);
    }
    assert_eq!(told, [Told::Pressed(8)]);
}

#[test]
fn on_key_direct_consumes_keystrokes_before_on_key_and_shortcuts() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(u32, Option<Keysym>)>::new()));
    let seen_cb = std::rc::Rc::clone(&seen);
    let view: View<Told> = empty()
        .min_size(10.0, 10.0)
        .focusable(true)
        .on_key_direct(move |k| {
            seen_cb.borrow_mut().push((k.keycode, k.latin_keysym));
            k.keysym != Keysym::F1
        })
        .on_key(|_| Some(Told::Pressed(1)))
        .shortcut("<Control>q", Told::Pressed(2));
    let mut root = drawn(view, 10.0, 10.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    seen.borrow_mut().clear();
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let ks = Keystroke {
        keysym: Keysym::q,
        plain: Keysym::q,
        text: "q".to_owned(),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        pressed: true,
        repeat: false,
        keycode: 16,
        latin_keysym: Some(Keysym::q),
    };
    focus.key(&mut root, &ks, &mut typesetter, &mut told);
    assert!(
        told.is_empty(),
        "direct key handler must suppress message emission"
    );
    assert_eq!(*seen.borrow(), vec![(16, Some(Keysym::q))]);
}

#[test]
fn modal_blocks_unhandled_keys_from_reaching_background_handlers() {
    let modal: View<Told> =
        crate::column![empty().min_size(20.0, 20.0).on_press(Told::Pressed(1)),]
            .modal()
            .into();
    let page: View<Told> = crate::overlay![
        empty().min_size(100.0, 100.0).on_press(Told::Pressed(0)),
        modal,
    ]
    .on_key(|keystroke| keystroke.pressed.then_some(Told::Pressed(99)))
    .into();
    let mut root = drawn(page, 200.0, 200.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    let told = tap(&mut focus, &mut root, Keysym::a, false);
    assert!(
        told.is_empty(),
        "unhandled keys must not leak past modal into background on_key: {told:?}"
    );
}

#[test]
fn unhandled_navigation_keys_fall_through_to_shortcuts_outside_arrow_containers() {
    let with_shortcuts = |view: View<Told>| {
        view.shortcut("Home", Told::Pressed(10))
            .shortcut("End", Told::Pressed(11))
            .shortcut("Up", Told::Pressed(12))
            .shortcut("Down", Told::Pressed(13))
    };

    // No arrowable container: shortcuts fire whether focus is absent or on a plain button.
    let mut root = drawn(with_shortcuts(buttons()), 10.0, 30.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Home, false),
        [Told::Pressed(10)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::End, false),
        [Told::Pressed(11)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Up, false),
        [Told::Pressed(12)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Down, false),
        [Told::Pressed(13)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Home, false),
        [Told::Pressed(10)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::End, false),
        [Told::Pressed(11)]
    );

    // Focus outside an arrowable list still triggers shortcuts; focus inside keeps arrow nav.
    let mixed: View<Told> = crate::column![
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(99)),
        buttons().arrow_navigation(),
    ]
    .into();
    let mut root = drawn(with_shortcuts(mixed), 10.0, 50.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Home, false),
        [Told::Pressed(10)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Down, false),
        [Told::Pressed(13)]
    );

    // Tab into the arrowable list: arrow/Home/End stay owned by the list.
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(tap(&mut focus, &mut root, Keysym::Home, false), []);
    assert_eq!(tap(&mut focus, &mut root, Keysym::End, false), []);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(1)]
    );
    assert_eq!(tap(&mut focus, &mut root, Keysym::Up, false), []);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Return, false),
        [Told::Pressed(0)]
    );

    // Hidden stack page with arrow navigation must not capture shortcuts on the visible page.
    let stacked: View<Told> = crate::stack(
        0,
        [empty().min_size(10.0, 10.0), buttons().arrow_navigation()],
    )
    .into();
    let mut root = drawn(with_shortcuts(stacked), 10.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Home, false),
        [Told::Pressed(10)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::End, false),
        [Told::Pressed(11)]
    );
}

fn undo_redo_container(field: View<Told>) -> View<Told> {
    crate::column![field]
        .shortcut("<Control>z", Told::Pressed(1))
        .shortcut("<Control><Shift>z", Told::Pressed(2))
        .shortcut("<Control>y", Told::Pressed(3))
        .into()
}

fn tap_ctrl(
    focus: &mut Focus,
    root: &mut crate::tree::Node<Told>,
    keysym: Keysym,
    shift: bool,
) -> Vec<Told> {
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    for pressed in [true, false] {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                control: true,
                shift,
                ..Modifiers::default()
            },
            ..struck(keysym, pressed, shift)
        };
        focus.key(root, &keystroke, &mut typesetter, &mut told);
    }
    told
}

#[test]
fn focused_editable_entry_consumes_empty_undo_and_redo_shortcuts() {
    let mut root = drawn(
        undo_redo_container(entry("hello").on_input(Told::Typed).into()),
        100.0,
        30.0,
    );
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[0]));

    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::z, false), []);
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::z, true), []);
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::y, false), []);

    let mut typesetter = Typesetter::default();
    let mut typed = Vec::new();
    let exclam = Keystroke {
        text: "!".to_owned(),
        ..struck(Keysym::exclam, true, false)
    };
    focus.key(&mut root, &exclam, &mut typesetter, &mut typed);
    assert_eq!(typed, [Told::Typed("!".to_owned())]);

    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::z, false),
        [Told::Typed("hello".to_owned())]
    );
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::z, false), []);
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::z, true),
        [Told::Typed("!".to_owned())]
    );
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::z, true), []);
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::y, false), []);
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::z, false),
        [Told::Typed("hello".to_owned())]
    );
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::y, false),
        [Told::Typed("!".to_owned())]
    );
    assert_eq!(tap_ctrl(&mut focus, &mut root, Keysym::y, false), []);
}

#[test]
fn focused_read_only_entry_passes_undo_and_redo_shortcuts() {
    let mut root = drawn(
        undo_redo_container(entry::<Told>("hello").read_only().into()),
        100.0,
        30.0,
    );
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::z, false),
        [Told::Pressed(1)]
    );
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::z, true),
        [Told::Pressed(2)]
    );
    assert_eq!(
        tap_ctrl(&mut focus, &mut root, Keysym::y, false),
        [Told::Pressed(3)]
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RoleArrowAction {
    Radio(usize),
    Tab(usize),
    Outside,
    Shortcut(&'static str),
}

struct RoleArrowProbe {
    received: Vec<RoleArrowAction>,
}

impl crate::surface::Component for RoleArrowProbe {
    type Message = RoleArrowAction;

    fn update(&mut self, msg: RoleArrowAction) {
        self.received.push(msg);
    }

    fn view(&self, _cx: &crate::Context) -> Vec<crate::surface::Surface<RoleArrowAction>> {
        use crate::{
            preferences::{sidebar, sidebar_item},
            rows::{Toggle, toggle_group},
            surface::{WindowOptions, window},
        };

        let radios = toggle_group(
            [
                Toggle::text("Light", RoleArrowAction::Radio(0)),
                Toggle::text("Dark", RoleArrowAction::Radio(1)),
                Toggle::text("Auto", RoleArrowAction::Radio(2)),
            ],
            Some(0),
        );
        let nav = sidebar([(
            empty(),
            vec![
                sidebar_item(
                    "emblem-system-symbolic",
                    "General",
                    true,
                    RoleArrowAction::Tab(0),
                ),
                sidebar_item(
                    "video-display-symbolic",
                    "Display",
                    false,
                    RoleArrowAction::Tab(1),
                ),
                sidebar_item(
                    "help-about-symbolic",
                    "About",
                    false,
                    RoleArrowAction::Tab(2),
                ),
            ],
        )]);
        let outside = crate::button("Outside").on_press(RoleArrowAction::Outside);
        let root = crate::column![radios, nav, outside]
            .shortcut("Left", RoleArrowAction::Shortcut("Left"))
            .shortcut("Right", RoleArrowAction::Shortcut("Right"))
            .shortcut("Up", RoleArrowAction::Shortcut("Up"))
            .shortcut("Down", RoleArrowAction::Shortcut("Down"));
        vec![window("role-arrows", WindowOptions::default(), root)]
    }
}

#[test]
fn tablist_and_radiogroup_arrow_navigation_stays_focused_only_and_preserves_window_shortcuts() {
    let mut driver = crate::testing::Driver::with_size(600.0, 500.0, |_| RoleArrowProbe {
        received: Vec::new(),
    });

    // With nothing focused, arrow keys fall through to window shortcuts.
    driver.shortcut("Left");
    driver.shortcut("Right");
    driver.shortcut("Up");
    driver.shortcut("Down");
    assert_eq!(
        driver.with(|p| p.received.clone()),
        vec![
            RoleArrowAction::Shortcut("Left"),
            RoleArrowAction::Shortcut("Right"),
            RoleArrowAction::Shortcut("Up"),
            RoleArrowAction::Shortcut("Down"),
        ]
    );

    // Focused inside a RadioGroup: Left/Right/Home/End move across RadioButtons.
    driver.focus("Light");
    driver.shortcut("Right");
    assert_eq!(driver.focused().as_deref(), Some("Dark"));
    driver.shortcut("End");
    assert_eq!(driver.focused().as_deref(), Some("Auto"));
    driver.shortcut("Home");
    assert_eq!(driver.focused().as_deref(), Some("Light"));
    driver.shortcut("Right");
    driver.shortcut("Return");
    assert_eq!(
        driver.with(|p| p.received.last().cloned()),
        Some(RoleArrowAction::Radio(1))
    );

    // Focused inside a vertical TabList sidebar: Up/Down/Home/End move across Tabs.
    driver.focus("General");
    driver.shortcut("Down");
    assert_eq!(driver.focused().as_deref(), Some("Display"));
    driver.shortcut("End");
    assert_eq!(driver.focused().as_deref(), Some("About"));
    driver.shortcut("Up");
    assert_eq!(driver.focused().as_deref(), Some("Display"));
    driver.shortcut("Return");
    assert_eq!(
        driver.with(|p| p.received.last().cloned()),
        Some(RoleArrowAction::Tab(1))
    );

    // Focused on an outside button: Left/Right/Up/Down still hit window shortcuts.
    driver.focus("Outside");
    let before = driver.with(|p| p.received.len());
    driver.shortcut("Right");
    driver.shortcut("Down");
    assert_eq!(
        driver.with(|p| p.received[before..].to_vec()),
        vec![
            RoleArrowAction::Shortcut("Right"),
            RoleArrowAction::Shortcut("Down")
        ]
    );
}
