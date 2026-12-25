use super::*;
use crate::settings::ButtonLayout;

fn same(one: [f32; 4], other: [f32; 4]) -> bool {
    one.iter()
        .zip(other)
        .all(|(one, other)| (one - other).abs() < 1e-6)
}

fn grey([red, green, blue, _]: [f32; 4]) -> bool {
    (red - green).abs() < 0.01 && (green - blue).abs() < 0.01
}

fn layout(width: i32, active: f32, buttons: [f32; 3]) -> BarLayout {
    BarLayout {
        width,
        title_width: width,
        active,
        maximized: false,
        can_maximize: true,
        round: 1.0,
        buttons,
    }
}

fn draw_title<'a>(
    titlebar: &'a mut Titlebar,
    look: &Look,
    width: i32,
    title: &str,
    active: f32,
    buttons: [f32; 3],
    typesetter: &Typesetter,
) -> (Paint, Option<DrawnTitle<'a>>) {
    titlebar.set_cached_title(1, title.to_owned());
    titlebar.draw_cached(look, &layout(width, active, buttons), typesetter)
}

#[test]
fn buttons_fit_a_bar_of_the_minimum_width() {
    let look = Look {
        buttons: ButtonLayout::parse("minimize:maximize,close"),
        ..Look::default()
    };
    let width = Titlebar::minimum_width(&look);
    assert_eq!(width, 18 + 14 + 8 + 18 + 14 + 9 + 14 + 8);
    assert_eq!(
        Titlebar::button_at(&look, width, true, 18.0 + 7.0, 20.0),
        Some(WindowButton::Minimize)
    );
    assert_eq!(
        Titlebar::button_at(&look, width, true, f64::from(width) - 18.0 - 7.0, 20.0),
        Some(WindowButton::Close)
    );
}

#[test]
fn a_title_starts_the_bar_and_is_cut_short_before_the_buttons() {
    let long = "A title far too long to be shown whole on a bar this narrow";
    let look = Look::default();
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    let (paint, drawn) = draw_title(&mut titlebar, &look, 300, long, 1.0, [0.0; 3], &typesetter);
    let title = drawn.expect("a title").title;
    let close = f64::from(paint.close.expect("a close button"));
    let end = title.at.x + title.text.size.w;
    assert!(end <= close - 7.0 - TITLE_SPACING, "{end} reaches {close}");
    assert!((title.at.x - SIDES).abs() < 1e-6, "{}", title.at.x);
}

#[test]
fn a_window_without_the_focus_dims_its_buttons_alone() {
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    let mut drawn = |active: f32| {
        let (paint, title) = draw_title(
            &mut titlebar,
            &Look::default(),
            400,
            "Between",
            active,
            [0.0; 3],
            &typesetter,
        );
        let ink = title.expect("a title").color;
        (paint.background, paint.symbols[0][3], ink)
    };
    let (behind, half, in_use) = (drawn(0.0), drawn(0.5), drawn(1.0));
    assert!(behind.1 < half.1 && half.1 < in_use.1, "its buttons");
    assert!(same(behind.0, in_use.0), "the bar itself");
    assert!(same(behind.2, in_use.2), "its title");
}

#[test]
fn a_title_is_written_once_for_a_focus_that_changes() {
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    let mut written = |active: f32| {
        draw_title(
            &mut titlebar,
            &Look::default(),
            400,
            "Once",
            active,
            [0.0; 3],
            &typesetter,
        );
        titlebar.title.as_ref().map(|(written, _)| written.clone())
    };
    assert_eq!(written(0.0), written(0.6));
}

#[test]
fn close_turns_red_under_the_pointer_and_pressed() {
    let look = Look {
        buttons: ButtonLayout::parse(":minimize,maximize,close"),
        colored_window_buttons: false,
        ..Look::default()
    };
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    let mut painted =
        |buttons: [f32; 3]| draw_title(&mut titlebar, &look, 400, "", 1.0, buttons, &typesetter).0;
    let red = Style::new(Choices::default()).destructive;
    let (rest, under, pressed) = (
        painted([0.0; 3]),
        painted([1.0, 1.0, 1.0]),
        painted([2.0, 2.0, 2.0]),
    );
    assert!(grey(rest.fills[0]), "{:?}", rest.fills[0]);
    assert!(same(under.fills[0], premultiplied(red.background)));
    assert!(same(under.symbols[0], premultiplied(red.foreground)));
    assert!(
        pressed.fills[0][0] < under.fills[0][0],
        "close deepens when pressed"
    );
    assert!(same(pressed.symbols[0], premultiplied(red.foreground)));
    for index in [1, 2] {
        assert!(
            under.symbols[index][3] > rest.symbols[index][3],
            "button {index} symbol brightens on hover"
        );
        assert!(
            under.fills[index][3] > rest.fills[index][3],
            "button {index} circle fill tints on hover"
        );
        assert!(
            pressed.fills[index][3] > under.fills[index][3],
            "button {index} circle fill deepens on press"
        );
        assert!(grey(under.fills[index]), "button {index} stays neutral");
        assert!(grey(pressed.fills[index]), "button {index} stays neutral");
    }
}

#[test]
fn colored_buttons_paint_active_hover_press_and_mute_when_unfocused() {
    let look = Look {
        buttons: ButtonLayout::parse(":minimize,maximize,close"),
        colored_window_buttons: true,
        ..Look::default()
    };
    assert!(look.colored_window_buttons);
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    let mut painted = |active: f32, buttons: [f32; 3]| {
        draw_title(&mut titlebar, &look, 400, "", active, buttons, &typesetter).0
    };
    let rest = painted(1.0, [0.0; 3]);
    let hovered = painted(1.0, [1.0; 3]);
    let pressed = painted(1.0, [2.0; 3]);
    let unfocused = painted(0.0, [0.0; 3]);
    let unfocused_hovered = painted(0.0, [1.0; 3]);

    for (index, tokens) in [CLOSE, MAXIMIZE, MINIMIZE].into_iter().enumerate() {
        assert!(same(rest.fills[index], premultiplied(tokens.fill)));
        assert!(same(rest.rims[index], premultiplied(tokens.rim)));
        assert!(same(rest.symbols[index], premultiplied(tokens.ink_rest)));

        assert!(same(hovered.fills[index], premultiplied(tokens.fill)));
        assert!(same(hovered.rims[index], premultiplied(tokens.rim)));
        assert!(same(
            hovered.symbols[index],
            premultiplied(tokens.ink_hover)
        ));

        assert!(same(pressed.fills[index], premultiplied(tokens.pressed)));
        assert!(same(pressed.rims[index], premultiplied(tokens.rim)));
        assert!(same(
            pressed.symbols[index],
            premultiplied(tokens.ink_hover)
        ));

        assert!(grey(unfocused.fills[index]), "{:?}", unfocused.fills[index]);
        assert!(same(
            unfocused_hovered.fills[index],
            premultiplied(tokens.fill)
        ));
        assert!(same(
            unfocused_hovered.symbols[index],
            premultiplied(tokens.ink_hover)
        ));
    }
}

#[test]
fn the_middle_of_the_bar_is_no_button() {
    let look = Look::default();
    assert_eq!(Titlebar::button_at(&look, 400, true, 200.0, 20.0), None);
}

#[test]
fn non_maximizable_titlebar_omits_maximize_button_slot() {
    let look = Look {
        buttons: ButtonLayout::parse(":minimize,maximize,close"),
        ..Look::default()
    };
    assert!(Titlebar::button_area(&look, 400, true, WindowButton::Maximize).is_some());
    assert_eq!(
        Titlebar::button_area(&look, 400, false, WindowButton::Maximize),
        None
    );
    let close =
        Titlebar::button_area(&look, 400, false, WindowButton::Close).expect("close button slot");
    let minimize = Titlebar::button_area(&look, 400, false, WindowButton::Minimize)
        .expect("minimize button slot");
    assert_eq!(
        Titlebar::button_at(
            &look,
            400,
            false,
            close.loc.x + close.size.w / 2.0,
            close.loc.y + close.size.h / 2.0,
        ),
        Some(WindowButton::Close)
    );
    assert_eq!(
        Titlebar::button_at(
            &look,
            400,
            false,
            minimize.loc.x + minimize.size.w / 2.0,
            minimize.loc.y + minimize.size.h / 2.0,
        ),
        Some(WindowButton::Minimize)
    );
}

#[test]
fn cached_title_tracks_metadata_generation_and_keeps_layout_at_target_width() {
    let look = Look::default();
    let typesetter = Typesetter::default();
    let mut titlebar = Titlebar::default();
    assert!(!titlebar.has_title_generation(1));
    titlebar.set_cached_title(1, "Animated Resize Window Title".to_owned());
    assert!(titlebar.has_title_generation(1));
    assert!(!titlebar.has_title_generation(2));

    let mut first_ptr = None;
    for width in (320..=620).step_by(30) {
        let layout = BarLayout {
            width,
            title_width: 620,
            active: 1.0,
            maximized: false,
            can_maximize: true,
            round: 1.0,
            buttons: [0.0; 3],
        };
        let (_, shown) = titlebar.draw_cached(&look, &layout, &typesetter);
        let drawn = shown.expect("title shown");
        let (slot_start, slot_end) = drawn.slot;
        assert!(slot_end > slot_start);
        let ptr = std::ptr::from_ref(drawn.title);
        if let Some(expected) = first_ptr {
            assert_eq!(
                ptr, expected,
                "target-width layout must stay cached at width={width}"
            );
        } else {
            first_ptr = Some(ptr);
        }
    }
}
