use std::{cell::RefCell, rc::Rc};

use meridian_text::Typesetter;

use super::{TextInput, Told};
use crate::{
    WidgetInput, WidgetLayout,
    draw::drawn,
    entry::{Composed, Preedit, Secret},
    focus::Focus,
    view::{ImeEvent, ImeHandle, TextPurpose, View, empty},
};

#[test]
fn custom_text_input_receives_ime_events_and_cursor_rect_without_messages() {
    let events = Rc::new(RefCell::new(Vec::<ImeEvent>::new()));
    let events_cb = Rc::clone(&events);
    let handle = ImeHandle::new();
    handle.set_cursor_rect(12.0, 24.0, 8.0, 16.0);
    let view: View<()> = empty().min_size(100.0, 40.0).focusable(true).text_input(
        TextPurpose::Terminal,
        handle.clone(),
        move |ev| {
            events_cb.borrow_mut().push(ev);
        },
    );
    let mut root = drawn(view, 100.0, 40.0);
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert!(focus.pressed(
        &mut root,
        (10.0, 10.0),
        false,
        false,
        std::time::Instant::now(),
        &mut Typesetter::default()
    ));

    let (id, direct, place) = focus.custom_ime(&mut root).expect("custom ime");
    assert_eq!(direct.purpose, TextPurpose::Terminal);
    let told = Told::of_custom(direct.purpose, &direct.handle, place);
    assert_eq!(told.caret, (12, 24, 8, 16));

    handle.set_cursor_rect(20.0, 24.0, 8.0, 16.0);
    let told2 = Told::of_custom(direct.purpose, &direct.handle, place);
    assert_eq!(told2.caret, (20, 24, 8, 16));

    let mut ti = TextInput {
        told: Some((id, told2)),
        custom: Some(direct.on_ime),
        ..TextInput::default()
    };
    let composed = Composed {
        delete: (1, 0),
        commit: Some(Secret::from("a")),
        preedit: Some(Preedit {
            text: Secret::from("b"),
            caret: Some(0..1),
        }),
    };
    assert!(ti.deliver_custom(&mut root, &focus, composed, true));
    ti.forget(&mut root, &mut Typesetter::default());

    assert_eq!(
        *events.borrow(),
        vec![
            ImeEvent::DeleteSurrounding {
                before: 1,
                after: 0
            },
            ImeEvent::Commit("a".to_owned()),
            ImeEvent::Preedit {
                text: "b".to_owned(),
                cursor: Some(0..1),
            },
            ImeEvent::Disabled,
        ]
    );
}

#[test]
fn numbered_multiline_entry_ime_cursor_rectangle_includes_gutter_width() {
    let view: View<()> = crate::view::entry("abcdefghij\nklmnopqrst")
        .multiline()
        .line_numbers()
        .min_size(300.0, 80.0)
        .into();
    let mut root = drawn(view, 300.0, 80.0);
    let mut typesetter = Typesetter::default();
    let mut focus = Focus::default();
    focus.keyboard(true);
    assert!(focus.pressed(
        &mut root,
        (10.0, 10.0),
        false,
        false,
        std::time::Instant::now(),
        &mut typesetter,
    ));
    let (_, field, place) = focus.field(&mut root).expect("focused entry");
    let gutter = field.gutter_width(&mut typesetter);
    assert!(gutter > 0.0, "expected nonzero line-number gutter");
    let (caret_x, _, _) = field.caret(&mut typesetter);
    let expected_x =
        (place.frame.x + (gutter + caret_x - field.scroll) * place.frame.scale).round() as i32;
    let told = Told::of(field, place, &mut typesetter);
    assert_eq!(
        told.caret.0, expected_x,
        "IME cursor rectangle x must include line-number gutter ({gutter})"
    );
}
