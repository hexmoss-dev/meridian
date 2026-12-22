use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use meridian_toolkit::{Secret, testing::Driver};

use super::*;

fn present_retryable(
    driver: &Driver<Cards>,
    submit: impl Fn(Secret, Asked) + 'static,
    left: impl FnOnce() + 'static,
) -> Asked {
    let sender = driver.sender();
    let asked = Asked(Rc::new(Taken {
        id: 1,
        sender: sender.clone(),
        answered: RefCell::new(Some(AnswerHandler::UntilDone(Rc::new(submit)))),
        left: RefCell::new(Some(Box::new(left))),
        away: Cell::new(false),
    }));
    let question = Rc::new(Question {
        heading: "Unlock Vault".to_owned(),
        body: "Enter passphrase".to_owned(),
        answer: "_Unlock".to_owned(),
        kind: Answer::Suggested,
        answer_by_default: true,
        typed: Typed::Password,
    });
    sender.send(Message::Ask(
        asked.clone(),
        CardKind::Prompt(question),
        None,
    ));
    asked
}

#[test]
fn a_mnemonic_is_the_letter_after_the_first_lone_underscore() {
    assert_eq!(
        super::mnemonic("_Empty Trash"),
        ("Empty Trash".to_owned(), Some('e'))
    );
    assert_eq!(
        super::mnemonic("Save __as _It"),
        ("Save _as It".to_owned(), Some('i'))
    );
    assert_eq!(super::mnemonic("Plain"), ("Plain".to_owned(), None));
}

#[test]
fn retryable_password_card_shows_inline_error_clears_input_and_finishes_on_success() {
    let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
    let attempts: Rc<RefCell<Vec<String>>> = Rc::default();
    let left_called = Rc::new(Cell::new(false));
    let attempts_cb = Rc::clone(&attempts);
    let left_cb = Rc::clone(&left_called);

    let asked = present_retryable(
        &driver,
        move |secret, _| attempts_cb.borrow_mut().push(secret.as_str().to_owned()),
        move || left_cb.set(true),
    );
    driver.settle();

    // Empty submit is ignored while persistent typing card has empty text.
    driver.send(Message::Answer(asked.clone()));
    assert!(attempts.borrow().is_empty());

    driver.send(Message::Typed(1, Secret::from("wrong")));
    driver.send(Message::Answer(asked.clone()));
    assert_eq!(*attempts.borrow(), vec!["wrong"]);
    assert!(driver.with(|cards| cards.shown[0].busy));

    asked.reject("Incorrect passphrase");
    driver.settle();
    assert!(driver.shows("Incorrect passphrase"));
    assert!(driver.with(|cards| {
        let card = &cards.shown[0];
        !card.busy && card.text.is_empty() && card.refusals == 1
    }));

    driver.send(Message::Typed(1, Secret::from("correct")));
    assert!(driver.with(|cards| cards.shown[0].error.is_none()));
    driver.send(Message::Answer(asked.clone()));
    assert_eq!(*attempts.borrow(), vec!["wrong", "correct"]);

    asked.finish();
    driver.settle();
    assert!(driver.with(|cards| cards.shown.is_empty()));
    assert!(!left_called.get());
}

#[test]
fn retryable_password_card_cancels_on_escape() {
    let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
    let left_called = Rc::new(Cell::new(false));
    let left_cb = Rc::clone(&left_called);

    present_retryable(&driver, |_, _| {}, move || left_cb.set(true));
    driver.settle();
    assert!(driver.shows("Unlock Vault"));

    driver.shortcut("Escape");
    assert!(driver.with(|cards| cards.shown.is_empty()));
    assert!(left_called.get());
}

#[test]
fn busy_retryable_card_blocks_escape_and_cancel_until_rejected_or_dismissed() {
    let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
    let left_called = Rc::new(Cell::new(false));
    let left_cb = Rc::clone(&left_called);

    let asked = present_retryable(&driver, |_, _| {}, move || left_cb.set(true));
    driver.settle();

    driver.send(Message::Typed(1, Secret::from("pass")));
    driver.send(Message::Answer(asked.clone()));
    assert!(driver.with(|cards| cards.shown[0].busy));

    // Escape and direct Leave messages are ignored while busy.
    driver.shortcut("Escape");
    driver.send(Message::Leave(asked.clone()));
    assert_eq!(driver.with(|cards| cards.shown.len()), 1);
    assert!(!left_called.get());

    // Rejecting clears busy so Escape cancels normally again.
    asked.reject("Incorrect passphrase");
    driver.settle();
    assert!(driver.with(|cards| !cards.shown[0].busy));
    driver.shortcut("Escape");
    assert!(driver.with(|cards| cards.shown.is_empty()));
    assert!(left_called.get());

    // Programmatic dismiss (e.g. drive unplug) still closes a busy card.
    let left_unplug = Rc::new(Cell::new(false));
    let left_unplug_cb = Rc::clone(&left_unplug);
    let asked_unplug = present_retryable(&driver, |_, _| {}, move || left_unplug_cb.set(true));
    driver.settle();
    driver.send(Message::Typed(1, Secret::from("pass")));
    driver.send(Message::Answer(asked_unplug.clone()));
    assert!(driver.with(|cards| cards.shown[0].busy));

    asked_unplug.dismiss();
    driver.settle();
    assert!(driver.with(|cards| cards.shown.is_empty()));
    assert!(left_unplug.get());
}

#[test]
fn choice_question_renders_all_actions_and_dispatches_selected_choice() {
    let mut questions = TestQuestions::new();
    let picked = Rc::new(Cell::new(None));
    let left = Rc::new(Cell::new(false));
    let picked_cb = Rc::clone(&picked);
    let left_cb = Rc::clone(&left);
    let asked = questions.ask_choices(
        ChoiceQuestion {
            heading: "Transfers are running".to_owned(),
            body: "Wait for transfers to finish.".to_owned(),
            cancel: "_Keep Copying".to_owned(),
            choices: vec![
                Choice {
                    label: "_Eject When Finished".to_owned(),
                    kind: Answer::Suggested,
                    by_default: true,
                },
                Choice {
                    label: "Cancel _Transfers & Eject".to_owned(),
                    kind: Answer::Destructive,
                    by_default: false,
                },
            ],
        },
        move |index| picked_cb.set(Some(index)),
        move || left_cb.set(true),
    );
    assert!(questions.driver.shows("Eject When Finished"));
    assert!(questions.driver.shows("Cancel Transfers & Eject"));
    assert!(questions.driver.shows("Keep Copying"));

    questions.driver.send(Message::Choose(asked, 1));
    assert_eq!(picked.get(), Some(1));
    assert!(!left.get());
    assert_eq!(questions.count(), 0);

    let left_esc = Rc::new(Cell::new(false));
    let left_esc_cb = Rc::clone(&left_esc);
    questions.ask_choices(
        ChoiceQuestion {
            heading: "Transfers are running".to_owned(),
            body: "Wait".to_owned(),
            cancel: "_Keep Copying".to_owned(),
            choices: vec![Choice {
                label: "_Eject When Finished".to_owned(),
                kind: Answer::Suggested,
                by_default: true,
            }],
        },
        |_| panic!("escape must not invoke a choice"),
        move || left_esc_cb.set(true),
    );
    questions.driver.shortcut("Escape");
    assert!(left_esc.get());
    assert_eq!(questions.count(), 0);
}
