use std::{cell::Cell, rc::Rc};

use meridian_locale::tr;
use meridian_loop::bus;

use super::{Answer, Dialog, Kind, Properties};
use crate::overlay::{Button, Card, CountingCard, Field, Message, Overlay, Said};

#[test]
fn reasking_resets_revealed_and_cancel_gives_up_while_waiting() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let answers = Rc::new(Cell::new(0usize));
    let gave_up = Rc::new(Cell::new(false));
    let answered = Rc::clone(&answers);
    let given_up = Rc::clone(&gave_up);
    let dialog = Dialog::new(
        asking,
        move |answer| {
            if matches!(answer, Answer::Yes { .. }) {
                answered.set(answered.get() + 1);
            }
        },
        move || given_up.set(true),
    );

    let mut props = Properties::default();
    props.update(bus::Properties::from([(
        "message".to_owned(),
        bus::owned("Unlock".to_owned()),
    )]));
    dialog.ask(Kind::Password, &props);
    driver.settle();

    driver.press(&tr!("show-text"));
    assert!(dialog.form.borrow().revealed[0]);

    dialog.ask(Kind::Password, &props);
    driver.settle();
    assert!(
        !dialog.form.borrow().revealed[0],
        "re-asking must reset revealed password visibility"
    );

    driver.type_into(&tr!("password"), "hunter2");
    driver.press(&tr!("continue"));
    driver.settle();
    assert_eq!(answers.get(), 1);

    driver.press(&tr!("cancel"));
    driver.settle();
    assert!(
        gave_up.get(),
        "Cancel while waiting on client must invoke on_give_up"
    );
}

#[test]
fn dialog_input_and_cancel_rebuild_overlay_once_and_skip_noops() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let dialog = Dialog::new(asking.clone(), |_| {}, || {});
    let views = Rc::new(Cell::new(0));
    let shown = asking.show(CountingCard::wrap(
        Rc::clone(&dialog) as Rc<dyn Card>,
        Rc::clone(&views),
    ));
    dialog.form.borrow_mut().shown = Some(shown);
    dialog.ask(Kind::Password, &Properties::default());
    driver.settle();

    let before = views.get();
    driver.send(Message::Said(
        shown,
        Said::Typed(Field::Password, meridian_toolkit::Secret::from("x")),
    ));
    assert_eq!(views.get() - before, 1);

    let before = views.get();
    driver.send(Message::Said(shown, Said::Picked(0)));
    driver.send(Message::Said(
        shown,
        Said::Focused(Field::Confirmation, false),
    ));
    assert_eq!(views.get(), before);

    let before = views.get();
    driver.send(Message::Said(shown, Said::Pressed(Button::Cancel)));
    assert_eq!(
        views.get() - before,
        1,
        "answering a dialog should rebuild once without extra Changed messages"
    );
}

#[test]
fn properties_update_ignores_unknown_and_oversized_keys() {
    let mut props = Properties::default();
    props.update(bus::Properties::from([
        ("title".to_owned(), bus::owned("Unlock".to_owned())),
        ("unknown-key".to_owned(), bus::owned("junk".to_owned())),
        ("description".to_owned(), bus::owned("x".repeat(8192))),
        ("password-new".to_owned(), bus::owned(true)),
    ]));
    assert_eq!(props.text("title"), "Unlock");
    assert!(props.flag("password-new"));
    assert!(
        !props.0.contains_key("unknown-key"),
        "unknown prompt properties must be ignored"
    );
    assert!(
        props.text("description").is_empty(),
        "oversized prompt properties must be ignored"
    );
}
