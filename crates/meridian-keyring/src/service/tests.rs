use std::{collections::HashMap, rc::Rc};

use meridian_loop::{Loop, bus::signals};
use meridian_testing::Bus;
use zbus::{Message, OwnedVariant, Variant};

use super::*;
use crate::{
    crypto::Sealed,
    keyring::{Attributes, Draft},
    prompt::Action,
    sessions::Session,
    store::Store,
};

struct Harness {
    looping: Loop,
    _dir: tempfile::TempDir,
    bus: Bus,
    daemon: Rc<Daemon>,
}

impl Harness {
    fn new() -> Self {
        let looping = Loop::new().expect("test main loop");
        let dir = tempfile::tempdir().expect("tempdir");
        let bus_dir = dir.path().join("bus");
        let store_dir = dir.path().join("keyrings");
        std::fs::create_dir(&bus_dir).expect("bus dir");
        let bus = Bus::start(&bus_dir);
        let connection = bus.connect();
        let store = Store::open(&store_dir).expect("store");
        let daemon = Daemon::start(connection, store);
        Self {
            looping,
            _dir: dir,
            bus,
            daemon,
        }
    }

    fn seed_item(&self, label: &str, app_id: Option<&str>) -> String {
        let mut attributes = Attributes::new();
        if let Some(app_id) = app_id {
            attributes.insert(APP_ATTRIBUTE.to_owned(), app_id.to_owned());
        }
        let draft = Draft {
            label: label.to_owned(),
            attributes,
            content_type: "text/plain".to_owned(),
            secret: Sealed::new(b"secret"),
        };
        self.daemon
            .put_item(SESSION_ID, draft, false)
            .unwrap_or_else(|error| panic!("seed item: {error}"))
    }

    fn introspect_ok(&self, path: &str, sender: &str, caller: &Caller) -> String {
        self.introspect_as(path, sender, caller)
            .unwrap_or_else(|error| panic!("introspect {path} failed: {error}"))
    }

    fn introspect_as(&self, path: &str, sender: &str, caller: &Caller) -> Result<String, Refusal> {
        let message = Message::method_call(path, "Introspect")
            .interface(INTROSPECTABLE)
            .sender(sender)
            .build(&())
            .expect("introspect message");
        let call = Call {
            sender,
            caller,
            path,
            member: "Introspect",
            message: &message,
        };
        match self.daemon.answer(INTROSPECTABLE, &call)? {
            Return(ReturnKind::Ready(build)) => {
                let header = message.header();
                let reply = build(Message::method_return(&header)).expect("reply builds");
                Ok(reply.body().deserialize::<String>().expect("xml string"))
            }
            Return(ReturnKind::Deferred) => panic!("Introspect must not defer"),
        }
    }
}

#[test]
fn sandboxed_introspect_hides_other_apps_and_host_nodes_and_denies_unidentified_apps() {
    let harness = Harness::new();
    let host_item = harness.seed_item("Host", None);
    let alpha_item = harness.seed_item("AppA", Some("org.example.AppA"));
    let beta_item = harness.seed_item("AppB", Some("org.example.AppB"));
    let (host_num, alpha_num, beta_num) = (
        host_item.rsplit('/').next().unwrap(),
        alpha_item.rsplit('/').next().unwrap(),
        beta_item.rsplit('/').next().unwrap(),
    );
    for (sender, path) in [
        (":1.10", format!("{ROOT}/session/s10")),
        (":1.20", format!("{ROOT}/session/s20")),
    ] {
        let (session, _) = Session::open(
            sender.to_owned(),
            path,
            crate::sessions::PLAIN,
            &Variant::from(""),
        )
        .expect("session");
        harness.daemon.sessions.borrow_mut().push(session);
    }
    let alpha_prompt_path = harness
        .daemon
        .new_prompt(
            ":1.10",
            Action::Create {
                label: "A".to_owned(),
                alias: String::new(),
            },
        )
        .unwrap_or_else(|error| panic!("alpha prompt: {error}"));
    let beta_prompt_path = harness
        .daemon
        .new_prompt(
            ":1.20",
            Action::Create {
                label: "B".to_owned(),
                alias: String::new(),
            },
        )
        .unwrap_or_else(|error| panic!("beta prompt: {error}"));
    let (alpha_prompt, beta_prompt) = (
        alpha_prompt_path.rsplit('/').next().unwrap(),
        beta_prompt_path.rsplit('/').next().unwrap(),
    );

    let caller_alpha = Caller::App(Some("org.example.AppA".to_owned()));
    let collection = collection_path(SESSION_ID);

    let xml_collection = harness.introspect_ok(&collection, ":1.10", &caller_alpha);
    assert!(xml_collection.contains(&format!("<node name=\"{alpha_num}\"/>")));
    assert!(!xml_collection.contains(&format!("<node name=\"{host_num}\"/>")));
    assert!(!xml_collection.contains(&format!("<node name=\"{beta_num}\"/>")));

    assert!(
        !harness
            .introspect_ok(&host_item, ":1.10", &caller_alpha)
            .contains(ITEM)
    );
    assert!(
        !harness
            .introspect_ok(&beta_item, ":1.10", &caller_alpha)
            .contains(ITEM)
    );
    assert!(
        harness
            .introspect_ok(&alpha_item, ":1.10", &caller_alpha)
            .contains(ITEM)
    );

    let xml_sessions = harness.introspect_ok(&format!("{ROOT}/session"), ":1.10", &caller_alpha);
    assert!(xml_sessions.contains("<node name=\"s10\"/>"));
    assert!(!xml_sessions.contains("<node name=\"s20\"/>"));
    assert!(
        !harness
            .introspect_ok(&format!("{ROOT}/session/s20"), ":1.10", &caller_alpha)
            .contains(SESSION)
    );

    let xml_prompts = harness.introspect_ok(&format!("{ROOT}/prompt"), ":1.10", &caller_alpha);
    assert!(xml_prompts.contains(&format!("<node name=\"{alpha_prompt}\"/>")));
    assert!(!xml_prompts.contains(&format!("<node name=\"{beta_prompt}\"/>")));
    assert!(
        !harness
            .introspect_ok(&beta_prompt_path, ":1.10", &caller_alpha)
            .contains(PROMPT)
    );

    let Err(refusal) = harness.introspect_as(&collection, ":1.99", &Caller::App(None)) else {
        panic!("Caller::App(None) must be refused Introspect");
    };
    assert_eq!(refusal.name, ACCESS_DENIED);

    let xml_session_caller = harness.introspect_ok(&collection, ":1.30", &Caller::Session);
    assert!(xml_session_caller.contains(&format!("<node name=\"{host_num}\"/>")));
    assert!(xml_session_caller.contains(&format!("<node name=\"{alpha_num}\"/>")));
    assert!(xml_session_caller.contains(&format!("<node name=\"{beta_num}\"/>")));
}

#[test]
fn collection_changed_invalidates_items_instead_of_broadcasting_paths() {
    let mut harness = Harness::new();
    let listener = harness.bus.connect();
    let collection = collection_path(SESSION_ID);

    let (tx, rx) = std::sync::mpsc::channel();
    let path_for_task = collection.clone();
    meridian_loop::spawn(async move {
        let mut stream = Box::pin(
            signals(
                &listener,
                (None, path_for_task.as_str(), PROPERTIES),
                Some("PropertiesChanged"),
            )
            .await
            .expect("subscribe PropertiesChanged"),
        );
        let _ = tx.send(None);
        if let Some(signal) = stream.next().await {
            let body: (String, HashMap<String, OwnedVariant>, Vec<String>) =
                signal.body().deserialize().expect("PropertiesChanged body");
            let _ = tx.send(Some(body));
        }
    });

    // Wait for subscription to register on the bus.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        if let Ok(None) = rx.try_recv() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "subscription timed out"
        );
        harness
            .looping
            .turn(Some(std::time::Duration::from_millis(10)))
            .expect("loop turn");
    }

    let _item = harness.seed_item("Host Secret", None);
    let body = loop {
        if let Ok(Some(body)) = rx.try_recv() {
            break body;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "PropertiesChanged signal timed out"
        );
        harness
            .looping
            .turn(Some(std::time::Duration::from_millis(10)))
            .expect("loop turn");
    };

    let (interface, changed, invalidated) = body;
    assert_eq!(interface, COLLECTION);
    assert!(
        !changed.contains_key("Items"),
        "PropertiesChanged must not broadcast Items paths: {changed:?}"
    );
    assert!(
        invalidated.iter().any(|name| name == "Items"),
        "PropertiesChanged must invalidate Items: {invalidated:?}"
    );
    // Non-secret collection metadata stays present in changed.
    assert!(changed.contains_key("Locked"));
    assert!(changed.contains_key("Label"));
    assert!(changed.contains_key("Modified"));
}
