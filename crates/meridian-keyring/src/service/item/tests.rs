use std::{collections::HashMap, rc::Rc};

use meridian_loop::Loop;
use meridian_testing::Bus;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::*;
use crate::{sessions::Session, store::Store};

struct Harness {
    _looping: Loop,
    _dir: tempfile::TempDir,
    _bus: Bus,
    daemon: Rc<Daemon>,
    sender: &'static str,
    session_path: String,
}

impl Harness {
    fn new() -> Self {
        let looping = Loop::new().expect("test main loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let bus_dir = dir.path().join("bus");
        let store_dir = dir.path().join("keyrings");
        std::fs::create_dir(&bus_dir).expect("bus dir");
        let bus = Bus::start(&bus_dir);
        let connection = bus.connect().inner().clone();
        let store = Store::open(&store_dir).expect("store");
        let daemon = Daemon::start(connection, store);
        let sender = ":1.42";
        let session_path = format!("{}/session/s1", super::super::ROOT);
        let (session, _) = Session::open(
            sender.to_owned(),
            session_path.clone(),
            crate::sessions::PLAIN,
            &Value::from(""),
        )
        .expect("plain session");
        daemon.sessions.borrow_mut().push(session);
        Self {
            _looping: looping,
            _dir: dir,
            _bus: bus,
            daemon,
            sender,
            session_path,
        }
    }

    fn plain_secret(&self, payload: &[u8], content_type: &str) -> Secret {
        Secret {
            session: OwnedObjectPath::try_from(self.session_path.as_str()).unwrap(),
            parameters: Vec::new(),
            value: payload.to_vec(),
            content_type: content_type.to_owned(),
        }
    }
}

#[test]
fn get_secrets_rejects_items_exceeding_max_items() {
    let harness = Harness::new();
    let item = OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/session/1").unwrap();
    let items = vec![item; crate::format::MAX_ITEMS + 1];
    let Err(refusal) =
        harness
            .daemon
            .get_secrets(harness.sender, None, &items, &harness.session_path)
    else {
        panic!("get_secrets must reject item lists larger than MAX_ITEMS");
    };
    assert_eq!(refusal.name, INVALID_ARGS);
}

#[test]
fn unlock_and_lock_reject_objects_exceeding_max_items() {
    let harness = Harness::new();
    let objects = vec![
        "/org/freedesktop/secrets/collection/session/1".to_owned();
        crate::format::MAX_ITEMS + 1
    ];
    let Err(refusal) = harness.daemon.unlock(harness.sender, objects) else {
        panic!("unlock must reject object lists larger than MAX_ITEMS");
    };
    assert_eq!(refusal.name, INVALID_ARGS);

    let item = OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/session/1").unwrap();
    let lock_objects = vec![item; crate::format::MAX_ITEMS + 1];
    let Err(refusal) = harness.daemon.lock_objects(&lock_objects) else {
        panic!("lock must reject object lists larger than MAX_ITEMS");
    };
    assert_eq!(refusal.name, INVALID_ARGS);
}

#[test]
fn create_item_rejects_oversized_draft_before_sealing_or_lookup() {
    let harness = Harness::new();
    let secret = harness.plain_secret(b"hunter2", "text/plain");

    let mut oversized_label: HashMap<String, OwnedValue> = HashMap::new();
    oversized_label.insert(
        format!("{ITEM}.Label"),
        owned("x".repeat(crate::format::MAX_STRING + 1)),
    );
    let Err(refusal) = harness.daemon.create_item(
        harness.sender,
        None,
        "nonexistent",
        &oversized_label,
        &secret,
        false,
    ) else {
        panic!("create_item must reject an oversized label");
    };
    assert_eq!(
        refusal.name, INVALID_ARGS,
        "oversized label must fail with INVALID_ARGS before sealing or keyring lookup"
    );

    let mut too_many_attributes = Attributes::new();
    for index in 0..=crate::format::MAX_ATTRIBUTES {
        too_many_attributes.insert(format!("k{index}"), "v".to_owned());
    }
    let mut oversized_attrs: HashMap<String, OwnedValue> = HashMap::new();
    oversized_attrs.insert(
        format!("{ITEM}.Attributes"),
        owned(zvariant::Dict::from(too_many_attributes)),
    );
    let Err(refusal) = harness.daemon.create_item(
        harness.sender,
        None,
        "nonexistent",
        &oversized_attrs,
        &secret,
        false,
    ) else {
        panic!("create_item must reject attribute maps over MAX_ATTRIBUTES");
    };
    assert_eq!(
        refusal.name, INVALID_ARGS,
        "oversized attributes must fail with INVALID_ARGS before sealing or keyring lookup"
    );
}

#[test]
fn seal_draft_validates_bounds_before_invoking_seal() {
    use std::cell::Cell;

    let calls = Cell::new(0usize);
    let record_seal = |bytes: &[u8]| {
        calls.set(calls.get() + 1);
        Sealed::new(bytes)
    };

    let oversized_label = "l".repeat(crate::format::MAX_STRING + 1);
    let Err(refusal) = seal_draft(
        oversized_label,
        Attributes::new(),
        "text/plain".to_owned(),
        b"ok",
        record_seal,
    ) else {
        panic!("oversized label must fail");
    };
    assert_eq!(refusal.name, INVALID_ARGS);

    let mut oversized_attr = Attributes::new();
    oversized_attr.insert("k".to_owned(), "v".repeat(crate::format::MAX_STRING + 1));
    let Err(refusal) = seal_draft(
        "ok".to_owned(),
        oversized_attr,
        "text/plain".to_owned(),
        b"ok",
        record_seal,
    ) else {
        panic!("oversized attribute value must fail");
    };
    assert_eq!(refusal.name, INVALID_ARGS);

    let Err(refusal) = seal_draft(
        "ok".to_owned(),
        Attributes::new(),
        "t".repeat(crate::format::MAX_STRING + 1),
        b"ok",
        record_seal,
    ) else {
        panic!("oversized content type must fail");
    };
    assert_eq!(refusal.name, INVALID_ARGS);

    let oversized_secret = vec![0u8; crate::format::MAX_SECRET + 1];
    let Err(refusal) = seal_draft(
        "ok".to_owned(),
        Attributes::new(),
        "text/plain".to_owned(),
        &oversized_secret,
        record_seal,
    ) else {
        panic!("oversized secret must fail");
    };
    assert_eq!(refusal.name, INVALID_ARGS);
    assert_eq!(
        calls.get(),
        0,
        "seal must never run when any draft bound check fails"
    );

    let Ok(draft) = seal_draft(
        "ok".to_owned(),
        Attributes::new(),
        "text/plain".to_owned(),
        b"valid",
        record_seal,
    ) else {
        panic!("valid draft must succeed");
    };
    assert_eq!(calls.get(), 1);
    assert_eq!(&*draft.secret.reveal(), b"valid");
}
