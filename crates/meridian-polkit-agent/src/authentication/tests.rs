use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use meridian_locale::tr;

use super::{Authentication, detail_rows, row_title};
use crate::{
    helper::Said,
    overlay::{self, Asking, Card},
};

fn test_authentication(asking: Asking) -> Rc<Authentication> {
    Rc::new(Authentication {
        message: "Authenticate to continue.".to_owned(),
        details: Vec::new(),
        cookie: "cookie".to_owned(),
        users: vec![1000],
        names: RefCell::new(vec!["Ada".to_owned()]),
        logins: RefCell::new(vec![Some("ada".to_owned())]),
        accounts_loaded: Cell::new(true),
        avatar: RefCell::new(None),
        invocation: RefCell::new(None),
        on_done: Box::new(|| {}),
        asking,
        begun: Cell::new(true),
        helper: RefCell::default(),
        asked: Cell::default(),
        submitted: Cell::default(),
        form: RefCell::default(),
    })
}

#[test]
fn pam_prompt_echo_controls_field_masking_and_resets_across_prompts() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = overlay::Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let auth = test_authentication(asking.clone());
    let shown = asking.show(Rc::clone(&auth) as Rc<dyn Card>);
    auth.form.borrow_mut().shown = Some(shown);

    auth.told(Said::Prompt {
        text: "One-time code: ".into(),
        echo: true,
    });
    driver.settle();
    driver.type_into("One-time code", "123456");
    assert_eq!(driver.value_of("One-time code").as_deref(), Some("123456"));
    assert!(!driver.shows(&tr!("show-text")));

    auth.told(Said::Prompt {
        text: "Password: ".into(),
        echo: false,
    });
    driver.settle();
    assert_eq!(auth.form.borrow().password.as_str(), "");
    assert!(!auth.form.borrow().revealed);
    driver.type_into("Password", "s3cr3t");
    assert_eq!(driver.value_of("Password"), None);
    assert!(driver.shows(&tr!("show-text")));

    driver.press(&tr!("show-text"));
    assert!(auth.form.borrow().revealed);

    auth.told(Said::Prompt {
        text: "PIN: ".into(),
        echo: false,
    });
    driver.settle();
    assert_eq!(auth.form.borrow().password.as_str(), "");
    assert!(!auth.form.borrow().revealed);
    driver.type_into("PIN", "9999");
    assert_eq!(driver.value_of("PIN"), None);

    auth.told(Said::Prompt {
        text: "Challenge: ".into(),
        echo: true,
    });
    driver.settle();
    assert_eq!(auth.form.borrow().password.as_str(), "");
    driver.type_into("Challenge", "response");
    assert_eq!(driver.value_of("Challenge").as_deref(), Some("response"));
    assert!(!driver.shows(&tr!("show-text")));
}

#[test]
fn prompts_lose_their_terminal_punctuation() {
    assert_eq!(row_title("Password: "), "Password");
    assert_eq!(row_title("PIN for token:"), "PIN for token");
    assert_eq!(row_title(": "), "Password");
}

#[test]
fn typing_and_noop_events_avoid_redundant_overlay_rebuilds() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = overlay::Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let auth = test_authentication(asking.clone());
    let views = Rc::new(Cell::new(0));
    let shown = asking.show(overlay::CountingCard::wrap(
        Rc::clone(&auth) as Rc<dyn Card>,
        Rc::clone(&views),
    ));
    auth.form.borrow_mut().shown = Some(shown);
    auth.told(Said::Prompt {
        text: "Password: ".into(),
        echo: false,
    });
    driver.settle();

    let before = views.get();
    driver.send(overlay::Message::Said(
        shown,
        overlay::Said::Typed(
            overlay::Field::Password,
            meridian_toolkit::Secret::from("a"),
        ),
    ));
    assert_eq!(
        views.get() - before,
        1,
        "typing one character should rebuild the overlay once"
    );

    let before = views.get();
    driver.send(overlay::Message::Said(shown, overlay::Said::Flipped));
    driver.send(overlay::Message::CapsLock(false));
    driver.send(overlay::Message::Leave(shown + 99));
    assert_eq!(
        views.get(),
        before,
        "no-op overlay events should not trigger a rebuild"
    );
}

#[test]
fn detail_rows_include_action_command_and_sorted_extras() {
    let details = HashMap::from([
        ("command_line".to_owned(), "/usr/bin/id -u".to_owned()),
        ("user".to_owned(), "root".to_owned()),
        ("polkit.message".to_owned(), "ignored".to_owned()),
    ]);
    let rows = detail_rows("org.freedesktop.policykit.exec", &details);
    assert_eq!(
        rows,
        vec![
            (
                "Action".to_owned(),
                "org.freedesktop.policykit.exec".to_owned()
            ),
            ("Command".to_owned(), "/usr/bin/id -u".to_owned()),
            ("user".to_owned(), "root".to_owned()),
        ]
    );
}

#[test]
fn avatar_path_in_loads_existing_file_and_rejects_traversal() {
    let dir = tempfile::tempdir().unwrap();
    let alice = dir.path().join("alice");
    std::fs::write(&alice, b"png").unwrap();

    assert_eq!(super::avatar_path_in(dir.path(), "alice"), Some(alice));
    assert_eq!(super::avatar_path_in(dir.path(), "missing"), None);
    assert_eq!(super::avatar_path_in(dir.path(), ""), None);
    assert_eq!(super::avatar_path_in(dir.path(), "../alice"), None);
    assert_eq!(super::avatar_path_in(dir.path(), ".."), None);
}

#[test]
fn done_false_without_submission_stops_without_respawning_helper() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = overlay::Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let auth = test_authentication(asking.clone());
    let shown = asking.show(Rc::clone(&auth) as Rc<dyn Card>);
    auth.form.borrow_mut().shown = Some(shown);

    auth.told(Said::Prompt {
        text: "Password:".into(),
        echo: false,
    });
    driver.settle();

    // Helper exited with FAILURE before any user submission (e.g. PAM timeout).
    auth.told(Said::Done(false));
    assert_eq!(
        auth.form.borrow().refusals,
        0,
        "unsubmitted helper failure must not increment refusals or respawn"
    );
    assert!(
        auth.helper.borrow().is_none(),
        "unsubmitted helper failure must not respawn a new helper"
    );
}

#[test]
fn refusals_cap_stops_respawning_after_max_attempts() {
    let mut asking_slot = None;
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let (overlay, asking) = overlay::Overlay::new(sender);
        asking_slot = Some(asking);
        overlay
    });
    let asking = asking_slot.expect("overlay asking handle");
    let auth = test_authentication(asking.clone());
    let shown = asking.show(Rc::clone(&auth) as Rc<dyn Card>);
    auth.form.borrow_mut().shown = Some(shown);
    auth.form.borrow_mut().refusals = super::MAX_REFUSALS - 1;
    auth.told(Said::Prompt {
        text: "Password:".into(),
        echo: false,
    });
    auth.submitted.set(true);
    driver.settle();

    auth.told(Said::Done(false));
    assert_eq!(auth.form.borrow().refusals, super::MAX_REFUSALS);
    assert!(
        auth.helper.borrow().is_none(),
        "reaching MAX_REFUSALS must not respawn another helper"
    );
}
