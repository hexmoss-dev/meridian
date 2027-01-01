use std::{cell::RefCell, rc::Rc};

use super::*;

struct NoopWake;
impl Wake for NoopWake {
    fn wake(self: Rc<Self>) {}
}

#[test]
fn export_window_without_handler_delivers_none() {
    let inbox = Rc::new(RefCell::new(Vec::new()));
    let wake: Rc<dyn Wake> = Rc::new(NoopWake);
    let sender: Sender<Option<String>> = Sender::new(Rc::clone(&inbox), Rc::downgrade(&wake));

    sender.export_window(|exported| exported.map(|handle| handle.handle().to_owned()));
    sender.export_window_on("inspector", |exported| {
        exported.map(|handle| handle.handle().to_owned())
    });

    assert_eq!(*inbox.borrow(), vec![None, None]);
}

#[test]
fn export_window_routes_targets_and_mapped_senders() {
    let inbox = Rc::new(RefCell::new(Vec::new()));
    let wake: Rc<dyn Wake> = Rc::new(NoopWake);
    let sender: Sender<(String, Option<String>)> =
        Sender::new(Rc::clone(&inbox), Rc::downgrade(&wake));

    let seen_targets = Rc::new(RefCell::new(Vec::new()));
    let seen_clone = Rc::clone(&seen_targets);
    sender
        .asks()
        .export_window
        .replace(Some(Rc::new(move |target, done| {
            seen_clone.borrow_mut().push(target);
            let handle = match target {
                None => Some(Exported::synthetic("main-handle")),
                Some(key) if key == Key::of("inspector") => {
                    Some(Exported::synthetic("inspector-handle"))
                }
                Some(_) => None,
            };
            done(handle);
        })));

    sender.export_window(|exported| {
        (
            "main".to_owned(),
            exported.map(|handle| handle.handle().to_owned()),
        )
    });
    sender.export_window_on("inspector", |exported| {
        (
            "inspector".to_owned(),
            exported.map(|handle| handle.handle().to_owned()),
        )
    });
    sender.export_window_on("missing", |exported| {
        (
            "missing".to_owned(),
            exported.map(|handle| handle.handle().to_owned()),
        )
    });
    let mapped = sender.map(|handle: Option<String>| ("mapped".to_owned(), handle));
    mapped.export_window(|exported| exported.map(|handle| handle.handle().to_owned()));

    assert_eq!(
        *seen_targets.borrow(),
        vec![
            None,
            Some(Key::of("inspector")),
            Some(Key::of("missing")),
            None,
        ]
    );
    assert_eq!(
        *inbox.borrow(),
        vec![
            ("main".to_owned(), Some("main-handle".to_owned())),
            ("inspector".to_owned(), Some("inspector-handle".to_owned())),
            ("missing".to_owned(), None),
            ("mapped".to_owned(), Some("main-handle".to_owned())),
        ]
    );
}
