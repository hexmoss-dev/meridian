use super::super::Focus;
use super::Told;
use super::struck;
use super::tap;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::input::id_of;
use crate::tree::Shown;
use crate::view::Keystroke;
use crate::view::Keysym;
use crate::view::Modifiers;
use crate::view::View;
use crate::view::empty;
use meridian_text::Typesetter;
use std::time::Instant;

#[test]
fn keys_step_a_grid_by_cells_rows_pages_and_ends() {
    use super::super::step_to;
    let step = |at, key| step_to(at, key, 4, 10, 2);
    assert_eq!(step(None, Keysym::Down), Some(0), "from none, the first");
    assert_eq!(step(None, Keysym::End), Some(9));
    assert_eq!(step(Some(5), Keysym::Left), Some(4));
    assert_eq!(step(Some(0), Keysym::Left), Some(0));
    assert_eq!(step(Some(9), Keysym::Right), Some(9));
    assert_eq!(step(Some(5), Keysym::Up), Some(1));
    assert_eq!(step(Some(1), Keysym::Up), Some(1));
    assert_eq!(step(Some(5), Keysym::Down), Some(9));
    assert_eq!(
        step(Some(6), Keysym::Down),
        Some(9),
        "short of a cell below"
    );
    assert_eq!(step(Some(9), Keysym::Down), Some(9));
    assert_eq!(step(Some(6), Keysym::Home), Some(0));
    assert_eq!(step(Some(1), Keysym::End), Some(9));
    assert_eq!(step(Some(1), Keysym::Page_Down), Some(9));
    assert_eq!(step(Some(9), Keysym::Page_Up), Some(1));
    assert_eq!(step(Some(1), Keysym::a), None);
    assert_eq!(step_to(Some(1), Keysym::Left, 1, 10, 2), None, "a list");
    assert_eq!(step_to(None, Keysym::Down, 4, 0, 2), None, "nothing in it");
}

#[test]
fn the_menu_key_opens_the_menu_of_the_cell_the_keys_are_on() {
    let grid = |at| -> View<Told> {
        crate::column![
            crate::lazy_grid(2, 4, (10.0, 10.0), |cell| {
                let cell = u8::try_from(cell).unwrap_or(u8::MAX);
                empty().on_secondary_press(move |_, _| Told::Pressed(cell))
            })
            .on_step(at, |to, keys| Told::Stepped(to, keys.shift))
            .on_secondary_press(|_, _| Told::Pressed(9))
            .min_size(20.0, 60.0),
        ]
        .into()
    };
    let mut root = drawn(grid(Some(3)), 20.0, 60.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Menu, false),
        [Told::Pressed(3)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::F10, true),
        [Told::Pressed(3)],
        "Shift+F10 too"
    );
    let mut root = drawn(grid(None), 20.0, 60.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Menu, false),
        [Told::Pressed(9)],
        "no cell: what is in the grid's middle"
    );
}

#[test]
fn control_with_a_page_key_goes_on_from_a_grid_to_the_shortcuts() {
    let view: View<Told> = crate::column![
        crate::lazy_grid(2, 4, (10.0, 10.0), |_| empty())
            .on_step(Some(0), |to, keys| Told::Stepped(to, keys.shift)),
    ]
    .shortcut("<Control>Page_Down", Told::Pressed(7))
    .into();
    let mut root = drawn(view, 20.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    for pressed in [true, false] {
        let control_page = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            ..struck(Keysym::Page_Down, pressed, false)
        };
        focus.key(&mut root, &control_page, &mut typesetter, &mut told);
    }
    assert_eq!(told, [Told::Pressed(7)]);
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Page_Down, false),
        [Told::Stepped(2, false)],
        "alone, it pages"
    );
}

#[test]
fn a_grid_the_keys_step_in_is_one_stop_for_tab() {
    let view: View<Told> = crate::column![
        crate::lazy_grid(2, 4, (10.0, 10.0), |at| {
            empty().on_press(Told::Pressed(u8::try_from(at).unwrap_or(u8::MAX)))
        })
        .on_step(Some(1), |to, keys| Told::Stepped(to, keys.shift)),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(9)),
    ]
    .into();
    let mut root = drawn(view, 20.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[0]), "the grid, not a cell");
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Down, false),
        [Told::Stepped(3, false)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Left, true),
        [Told::Stepped(0, true)]
    );
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(focus.node, id_of(&root.children[1]), "past its cells");
    let mut typesetter = Typesetter::default();
    focus.pressed(
        &mut root,
        (15.0, 15.0),
        false,
        false,
        Instant::now(),
        &mut typesetter,
    );
    assert_eq!(focus.node, id_of(&root.children[0].children[3]), "a cell");
    tap(&mut focus, &mut root, Keysym::Tab, false);
    assert_eq!(
        focus.node,
        id_of(&root.children[1]),
        "from a cell, past them"
    );
}

#[test]
fn lazy_grid_page_keys_with_zero_cell_height_do_not_overflow() {
    let view: View<Told> = crate::scroll(
        crate::Axis::Down,
        crate::lazy_grid(2, 10, (10.0, 0.0), |_| empty())
            .on_step(Some(2), |to, keys| Told::Stepped(to, keys.shift)),
    )
    .into();
    let mut root = drawn(view, 100.0, 100.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    tap(&mut focus, &mut root, Keysym::Tab, false);

    // `lazy_grid` clamps cell height to >= 1.0, so a 100 px viewport fits all rows.
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Page_Down, false),
        [Told::Stepped(9, false)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Page_Up, false),
        [Told::Stepped(0, false)]
    );

    // Even if a zero cell height reaches layout directly, `stepped` falls back to 1 row.
    if let Shown::LazyGrid(lazy) = &mut root.children[0].shown {
        lazy.cell[1] = 0.0;
    }
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Page_Down, false),
        [Told::Stepped(4, false)]
    );
    assert_eq!(
        tap(&mut focus, &mut root, Keysym::Page_Up, false),
        [Told::Stepped(0, false)]
    );
    assert_eq!(
        super::super::step_to(Some(2), Keysym::Page_Down, 2, 10, usize::MAX),
        Some(9)
    );
    assert_eq!(
        super::super::step_to(Some(2), Keysym::Page_Up, 2, 10, usize::MAX),
        Some(0)
    );
}
