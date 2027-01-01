use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use meridian_testing::Bus;
use zbus::{
    Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Variant, interface,
    object_server::SignalEmitter,
};

use super::*;
use crate::{
    Context,
    surface::{Component, Surface},
    testing::Driver,
};

fn owned_variant(value: impl Into<Variant<'static>>) -> OwnedVariant {
    OwnedVariant::try_from(value.into()).expect("owned variant")
}

fn obj_path(raw: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(raw).expect("valid object path")
}

fn on_loop<R: 'static>(work: impl Future<Output = R> + 'static) -> R {
    let mut looping = meridian_loop::Loop::new().expect("test loop");
    let result = Rc::new(RefCell::new(None));
    let out = Rc::clone(&result);
    meridian_loop::spawn(async move {
        *out.borrow_mut() = Some(work.await);
        meridian_loop::quit();
    });
    looping.run().expect("loop runs");
    result.borrow_mut().take().expect("task completed")
}

#[derive(Default)]
struct PortalLog {
    bind_parents: Vec<String>,
    bind_shortcuts: Vec<Vec<(String, String, Option<String>)>>,
    configure_calls: Vec<(String, String, Option<String>)>,
    closed_sessions: Vec<String>,
}

struct FakeGlobalShortcutsPortal {
    session_path: String,
    bind_response: u32,
    list_response: u32,
    create_response: u32,
    v1_only: bool,
    bound: Arc<Mutex<Vec<BoundShortcut>>>,
    log: Arc<Mutex<PortalLog>>,
}

impl FakeGlobalShortcutsPortal {
    fn request_path(
        header: &zbus::message::Header<'_>,
        options: &HashMap<String, OwnedVariant>,
    ) -> String {
        let token = variant_string(options, "handle_token");
        let sender = header
            .sender()
            .map(|name| name.as_str().trim_start_matches(':').replace('.', "_"))
            .unwrap_or_default();
        format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
    }

    async fn emit_response(
        conn: &Connection,
        request_path: &str,
        code: u32,
        results: HashMap<&str, Variant<'_>>,
    ) {
        let emitter = SignalEmitter::new(
            conn,
            ObjectPath::try_from(request_path).expect("valid request path"),
        )
        .expect("signal emitter");
        emitter
            .emit(
                "org.freedesktop.portal.Request",
                "Response",
                &(code, results),
            )
            .await
            .expect("emit Response");
    }

    fn wire_bound(&self) -> Vec<(String, HashMap<&'static str, Variant<'static>>)> {
        self.bound
            .lock()
            .expect("bound lock")
            .iter()
            .map(|entry| {
                (
                    entry.id.clone(),
                    HashMap::from([
                        ("description", Variant::from(entry.description.clone())),
                        (
                            "trigger_description",
                            Variant::from(entry.trigger_description.clone()),
                        ),
                    ]),
                )
            })
            .collect()
    }
}

#[interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl FakeGlobalShortcutsPortal {
    async fn create_session(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
        options: HashMap<String, OwnedVariant>,
    ) -> OwnedObjectPath {
        let request_path = Self::request_path(&header, &options);
        let mut results = HashMap::new();
        if self.create_response == 0 {
            results.insert("session_handle", Variant::from(self.session_path.as_str()));
        }
        Self::emit_response(conn, &request_path, self.create_response, results).await;
        obj_path(&request_path)
    }

    async fn bind_shortcuts(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
        session_handle: OwnedObjectPath,
        shortcuts: Vec<WireBoundShortcut>,
        parent_window: String,
        options: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert_eq!(session_handle.as_str(), self.session_path);
        let recorded: Vec<(String, String, Option<String>)> = shortcuts
            .iter()
            .map(|(id, details)| {
                let trigger = variant_string(details, "preferred_trigger");
                (
                    id.clone(),
                    variant_string(details, "description"),
                    (!trigger.is_empty()).then_some(trigger),
                )
            })
            .collect();
        {
            let mut log = self.log.lock().expect("log lock");
            log.bind_parents.push(parent_window);
            log.bind_shortcuts.push(recorded);
        }
        let request_path = Self::request_path(&header, &options);
        let mut results = HashMap::new();
        if self.bind_response == 0 {
            results.insert("shortcuts", Variant::from(self.wire_bound()));
        }
        Self::emit_response(conn, &request_path, self.bind_response, results).await;
        Ok(obj_path(&request_path))
    }

    async fn list_shortcuts(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &Connection,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert_eq!(session_handle.as_str(), self.session_path);
        let request_path = Self::request_path(&header, &options);
        let mut results = HashMap::new();
        if self.list_response == 0 {
            results.insert("shortcuts", Variant::from(self.wire_bound()));
        }
        Self::emit_response(conn, &request_path, self.list_response, results).await;
        Ok(obj_path(&request_path))
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus::interface deserializes D-Bus arguments by value"
    )]
    fn configure_shortcuts(
        &self,
        session_handle: OwnedObjectPath,
        parent_window: String,
        options: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        if self.v1_only {
            return Err(zbus::fdo::Error::UnknownMethod(
                "ConfigureShortcuts is not supported in v1".to_owned(),
            ));
        }
        let token = variant_string(&options, "activation_token");
        self.log.lock().expect("log lock").configure_calls.push((
            session_handle.as_str().to_owned(),
            parent_window,
            (!token.is_empty()).then_some(token),
        ));
        Ok(())
    }
}

struct FakeSession {
    path: String,
    log: Arc<Mutex<PortalLog>>,
}

#[interface(name = "org.freedesktop.portal.Session")]
impl FakeSession {
    fn close(&self) {
        self.log
            .lock()
            .expect("log lock")
            .closed_sessions
            .push(self.path.clone());
    }
}

struct ShortcutHarness {
    shortcuts: Option<GlobalShortcuts>,
    received: Vec<ShortcutEvent>,
}

#[derive(Clone)]
enum HarnessMessage {
    Ready(GlobalShortcuts),
    Event(ShortcutEvent),
}

impl Component for ShortcutHarness {
    type Message = HarnessMessage;

    fn update(&mut self, message: Self::Message) {
        match message {
            HarnessMessage::Ready(shortcuts) => self.shortcuts = Some(shortcuts),
            HarnessMessage::Event(event) => self.received.push(event),
        }
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<Self::Message>> {
        Vec::new()
    }

    fn subscriptions(&self, _cx: &Context) -> Vec<Subscription<Self::Message>> {
        self.shortcuts
            .iter()
            .map(|shortcuts| shortcuts.events().map(HarnessMessage::Event))
            .collect()
    }
}

#[test]
fn shortcut_spec_encoding_includes_optional_trigger_and_validates_bounds() {
    let specs = vec![
        ShortcutSpec::new("play-pause", "Play or pause").preferred_trigger("CTRL+SHIFT+p"),
        ShortcutSpec::new("next", "Next track").preferred_trigger(""),
    ];
    let encoded = encode_shortcuts(&specs).expect("valid shortcuts encode");
    assert_eq!(encoded.len(), 2);
    assert_eq!(encoded[0].0, "play-pause");
    assert_eq!(
        encoded[0].1.get("description"),
        Some(&Variant::from("Play or pause"))
    );
    assert_eq!(
        encoded[0].1.get("preferred_trigger"),
        Some(&Variant::from("CTRL+SHIFT+p"))
    );
    assert_eq!(encoded[1].0, "next");
    assert!(!encoded[1].1.contains_key("preferred_trigger"));

    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("", "Empty id")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("bad\nid", "Control char")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new(
            "id",
            "x".repeat(MAX_DESCRIPTION_BYTES + 1)
        )]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("id", "desc").preferred_trigger("CTRL+\0a")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    let too_many: Vec<ShortcutSpec> = (0..=MAX_SHORTCUTS)
        .map(|i| ShortcutSpec::new(format!("s{i}"), "desc"))
        .collect();
    assert!(matches!(
        encode_shortcuts(&too_many),
        Err(GlobalShortcutsError::Failed(_))
    ));
}

#[test]
fn parse_session_handle_accepts_string_and_object_path_and_rejects_invalid() {
    let as_string = Results::from([(
        "session_handle".to_owned(),
        owned_variant("/org/freedesktop/portal/desktop/session/s1/tok"),
    )]);
    assert_eq!(
        parse_session_handle(&as_string)
            .expect("string handle")
            .as_str(),
        "/org/freedesktop/portal/desktop/session/s1/tok"
    );

    let as_path = Results::from([(
        "session_handle".to_owned(),
        owned_variant(obj_path("/org/freedesktop/portal/desktop/session/s2/tok")),
    )]);
    assert_eq!(
        parse_session_handle(&as_path)
            .expect("object path handle")
            .as_str(),
        "/org/freedesktop/portal/desktop/session/s2/tok"
    );

    let invalid = Results::from([("session_handle".to_owned(), owned_variant("not-a-path"))]);
    assert!(matches!(
        parse_session_handle(&invalid),
        Err(GlobalShortcutsError::Failed(_))
    ));

    let missing = Results::new();
    assert!(matches!(
        parse_session_handle(&missing),
        Err(GlobalShortcutsError::Failed(_))
    ));
}

#[test]
fn parse_shortcuts_results_and_activation_tokens_enforce_types_and_bounds() {
    let valid_wire = vec![
        (
            "play".to_owned(),
            HashMap::from([
                ("description", Variant::from("Play")),
                ("trigger_description", Variant::from("Ctrl+Shift+P")),
            ]),
        ),
        (
            String::new(),
            HashMap::from([("description", Variant::from("Ignored empty id"))]),
        ),
    ];
    let results = Results::from([("shortcuts".to_owned(), owned_variant(valid_wire))]);
    let parsed = parse_shortcuts_results(&results).expect("parses shortcuts");
    assert_eq!(
        parsed,
        vec![BoundShortcut::new("play", "Play", "Ctrl+Shift+P")]
    );

    let empty_results = Results::new();
    assert_eq!(
        parse_shortcuts_results(&empty_results).unwrap(),
        Vec::<BoundShortcut>::new()
    );

    let malformed = Results::from([("shortcuts".to_owned(), owned_variant(42_u32))]);
    assert!(matches!(
        parse_shortcuts_results(&malformed),
        Err(GlobalShortcutsError::Failed(_))
    ));

    let good_opts = HashMap::from([("activation_token".to_owned(), owned_variant("tok-1"))]);
    assert_eq!(parse_activation_token(&good_opts).as_deref(), Some("tok-1"));

    let bad_ctrl = HashMap::from([("activation_token".to_owned(), owned_variant("tok\n1"))]);
    assert_eq!(parse_activation_token(&bad_ctrl), None);

    let bad_len = HashMap::from([(
        "activation_token".to_owned(),
        owned_variant("x".repeat(MAX_ACTIVATION_TOKEN_BYTES + 1)),
    )]);
    assert_eq!(parse_activation_token(&bad_len), None);

    assert!(
        configure_options(Some("tok-ok"))
            .unwrap()
            .contains_key("activation_token")
    );
    assert!(configure_options(Some("")).unwrap().is_empty());
    assert!(matches!(
        configure_options(Some("bad\rtoken")),
        Err(GlobalShortcutsError::Failed(_))
    ));

    // Multibyte UTF-8 truncation steps back to a valid char boundary.
    assert_eq!(truncate_utf8("éé", 3), "é");
    assert_eq!(truncate_utf8("abc", 3), "abc");
}

async fn start_fake_portal(
    address: &str,
    session_path: &str,
    portal: FakeGlobalShortcutsPortal,
    log: Arc<Mutex<PortalLog>>,
) -> Connection {
    zbus::connection::Builder::address(address)
        .name(portal::PORTAL)
        .serve_at(portal::PORTAL_PATH, portal)
        .serve_at(
            session_path,
            FakeSession {
                path: session_path.to_owned(),
                log,
            },
        )
        .build()
        .await
        .expect("portal server")
}

async fn emit_test_signals(server: &Connection, session_path: &str, other_session_path: &str) {
    let portal_emitter = SignalEmitter::new(
        server,
        ObjectPath::try_from(portal::PORTAL_PATH).expect("portal path"),
    )
    .expect("portal emitter");
    let empty_opts: HashMap<&str, Variant<'_>> = HashMap::new();
    portal_emitter
        .emit(
            GLOBAL_SHORTCUTS_IFACE,
            "Activated",
            &(obj_path(other_session_path), "ignored", 1_u64, &empty_opts),
        )
        .await
        .expect("emit foreign Activated");
    let act_opts = HashMap::from([("activation_token", Variant::from("act-tok-42"))]);
    portal_emitter
        .emit(
            GLOBAL_SHORTCUTS_IFACE,
            "Activated",
            &(obj_path(session_path), "play-pause", 1000_u64, &act_opts),
        )
        .await
        .expect("emit Activated");
    portal_emitter
        .emit(
            GLOBAL_SHORTCUTS_IFACE,
            "Deactivated",
            &(obj_path(session_path), "play-pause", 1250_u64, &empty_opts),
        )
        .await
        .expect("emit Deactivated");
    let updated = vec![(
        "play-pause".to_owned(),
        HashMap::from([
            ("description", Variant::from("Play or pause")),
            ("trigger_description", Variant::from("Alt+P")),
        ]),
    )];
    portal_emitter
        .emit(
            GLOBAL_SHORTCUTS_IFACE,
            "ShortcutsChanged",
            &(obj_path(session_path), updated),
        )
        .await
        .expect("emit ShortcutsChanged");
    let session_emitter = SignalEmitter::new(
        server,
        ObjectPath::try_from(session_path).expect("session path"),
    )
    .expect("session emitter");
    session_emitter
        .emit(SESSION_IFACE, "Closed", &(&empty_opts,))
        .await
        .expect("emit Closed");
}

async fn assert_closed_session_rejected(session: &GlobalShortcuts, specs: &[ShortcutSpec]) {
    assert!(session.is_closed());
    session.close().await.expect("second close is idempotent");
    assert!(matches!(
        session.list_shortcuts().await,
        Err(GlobalShortcutsError::SessionClosed)
    ));
    assert!(matches!(
        session.bind_shortcuts(specs, None).await,
        Err(GlobalShortcutsError::SessionClosed)
    ));
    assert!(matches!(
        session.configure_shortcuts(None, None).await,
        Err(GlobalShortcutsError::SessionClosed)
    ));
}

#[test]
fn global_shortcuts_bind_list_configure_and_close_over_portal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let address = bus.address().to_owned();
    let session_path = "/org/freedesktop/portal/desktop/session/test/s1".to_owned();
    let bound = Arc::new(Mutex::new(vec![BoundShortcut::new(
        "play-pause",
        "Play or pause",
        "Ctrl+Shift+P",
    )]));
    let log = Arc::new(Mutex::new(PortalLog::default()));
    let log_server = Arc::clone(&log);
    let session_path_server = session_path.clone();

    on_loop(async move {
        let server = start_fake_portal(
            &address,
            &session_path_server,
            FakeGlobalShortcutsPortal {
                session_path: session_path_server.clone(),
                bind_response: 0,
                list_response: 0,
                create_response: 0,
                v1_only: false,
                bound: Arc::clone(&bound),
                log: Arc::clone(&log_server),
            },
            Arc::clone(&log_server),
        )
        .await;
        let client = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("client conn");
        let session = GlobalShortcuts::open_on(client)
            .await
            .expect("opens global shortcuts session");
        assert_eq!(session.session_handle(), session_path_server);
        assert!(!session.is_closed());

        let specs =
            [ShortcutSpec::new("play-pause", "Play or pause").preferred_trigger("CTRL+SHIFT+p")];
        let expected = vec![BoundShortcut::new(
            "play-pause",
            "Play or pause",
            "Ctrl+Shift+P",
        )];
        assert_eq!(
            session
                .bind_shortcuts(&specs, Some("wayland:export-abc"))
                .await
                .expect("binds with explicit parent"),
            expected
        );
        let _ = session
            .bind_shortcuts(&specs, Some(""))
            .await
            .expect("binds with empty parent");
        let _ = session
            .bind_shortcuts(&specs, None)
            .await
            .expect("binds with default parent");
        assert_eq!(
            session.list_shortcuts().await.expect("lists shortcuts"),
            expected
        );
        session
            .configure_shortcuts(Some("wayland:export-abc"), Some("xdg-tok-9"))
            .await
            .expect("configures shortcuts");
        session.close().await.expect("closes session");
        assert_closed_session_rejected(&session, &specs).await;
        drop(server);
    });

    let recorded = log.lock().expect("log lock");
    assert_eq!(
        recorded.bind_parents,
        vec![
            "wayland:export-abc".to_owned(),
            String::new(),
            String::new()
        ]
    );
    assert_eq!(
        recorded.bind_shortcuts[0],
        vec![(
            "play-pause".to_owned(),
            "Play or pause".to_owned(),
            Some("CTRL+SHIFT+p".to_owned()),
        )]
    );
    assert_eq!(
        recorded.configure_calls,
        vec![(
            session_path.clone(),
            "wayland:export-abc".to_owned(),
            Some("xdg-tok-9".to_owned()),
        )]
    );
    assert_eq!(recorded.closed_sessions, vec![session_path]);
}

#[test]
fn global_shortcuts_reports_cancel_and_v1_unsupported_configure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let address = bus.address().to_owned();
    let session_path = "/org/freedesktop/portal/desktop/session/test/v1".to_owned();

    on_loop(async move {
        let log = Arc::new(Mutex::new(PortalLog::default()));
        let server = zbus::connection::Builder::address(address.as_str())
            .name(portal::PORTAL)
            .serve_at(
                portal::PORTAL_PATH,
                FakeGlobalShortcutsPortal {
                    session_path: session_path.clone(),
                    bind_response: 1,
                    list_response: 2,
                    create_response: 0,
                    v1_only: true,
                    bound: Arc::new(Mutex::new(Vec::new())),
                    log: Arc::clone(&log),
                },
            )
            .serve_at(
                session_path.as_str(),
                FakeSession {
                    path: session_path.clone(),
                    log: Arc::clone(&log),
                },
            )
            .build()
            .await
            .expect("v1 portal server");

        let client = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("client conn");
        let session = GlobalShortcuts::open_on(client)
            .await
            .expect("opens session");

        let bind_err = session
            .bind_shortcuts(&[ShortcutSpec::new("mute", "Mute")], None)
            .await
            .expect_err("canceled bind must fail");
        assert!(
            matches!(bind_err, GlobalShortcutsError::Canceled),
            "{bind_err:?}"
        );

        let list_err = session
            .list_shortcuts()
            .await
            .expect_err("failed list must return Failed");
        assert!(
            matches!(list_err, GlobalShortcutsError::Failed(_)),
            "{list_err:?}"
        );

        let cfg_err = session
            .configure_shortcuts(None, None)
            .await
            .expect_err("v1 portal must return Unsupported");
        assert!(
            matches!(cfg_err, GlobalShortcutsError::Unsupported),
            "{cfg_err:?}"
        );

        session.close().await.expect("close");
        drop(server);
    });
}

#[test]
fn global_shortcuts_subscription_delivers_signals_filters_other_sessions_and_handles_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let address = bus.address().to_owned();
    let session_path = "/org/freedesktop/portal/desktop/session/test/sub".to_owned();
    let other_session_path = "/org/freedesktop/portal/desktop/session/test/other".to_owned();

    let mut driver = Driver::new(|_| ShortcutHarness {
        shortcuts: None,
        received: Vec::new(),
    });
    let server_slot: Rc<RefCell<Option<Connection>>> = Rc::default();
    let server_out = Rc::clone(&server_slot);
    let sender = driver.sender();
    let addr = address.clone();
    let path_for_task = session_path.clone();

    meridian_loop::spawn(async move {
        let log = Arc::new(Mutex::new(PortalLog::default()));
        let server = start_fake_portal(
            &addr,
            &path_for_task,
            FakeGlobalShortcutsPortal {
                session_path: path_for_task.clone(),
                bind_response: 0,
                list_response: 0,
                create_response: 0,
                v1_only: false,
                bound: Arc::new(Mutex::new(Vec::new())),
                log: Arc::clone(&log),
            },
            log,
        )
        .await;
        let client = zbus::connection::Builder::address(addr.as_str())
            .build()
            .await
            .expect("client conn");
        let session = GlobalShortcuts::open_on(client)
            .await
            .expect("opens session");
        *server_out.borrow_mut() = Some(server);
        sender.send(HarnessMessage::Ready(session));
    });

    driver.run_until("global shortcuts session opened", |d| {
        d.with(|h| h.shortcuts.is_some())
    });

    let server = server_slot.borrow_mut().take().expect("server");
    let handle_clone = driver.with(|h| h.shortcuts.clone().expect("shortcuts handle"));
    let server_for_emit = server.clone();
    meridian_loop::spawn(async move {
        emit_test_signals(&server_for_emit, &session_path, &other_session_path).await;
    });

    driver.run_until("all shortcut signals delivered", |d| {
        d.with(|h| h.received.len() >= 4)
    });

    assert_eq!(
        driver.with(|h| h.received.clone()),
        vec![
            ShortcutEvent::Activated {
                shortcut_id: "play-pause".to_owned(),
                timestamp: 1000,
                activation_token: Some("act-tok-42".to_owned()),
            },
            ShortcutEvent::Deactivated {
                shortcut_id: "play-pause".to_owned(),
                timestamp: 1250,
                activation_token: None,
            },
            ShortcutEvent::ShortcutsChanged(vec![BoundShortcut::new(
                "play-pause",
                "Play or pause",
                "Alt+P",
            )]),
            ShortcutEvent::Closed,
        ]
    );
    assert!(handle_clone.is_closed());
    drop(server);
}

#[test]
fn global_shortcuts_drop_closes_session_and_create_cancel_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let address = bus.address().to_owned();
    let session_path = "/org/freedesktop/portal/desktop/session/test/autodrop".to_owned();
    let log = Arc::new(Mutex::new(PortalLog::default()));
    let log_server = Arc::clone(&log);
    let path_server = session_path.clone();

    on_loop(async move {
        let server = zbus::connection::Builder::address(address.as_str())
            .name(portal::PORTAL)
            .serve_at(
                portal::PORTAL_PATH,
                FakeGlobalShortcutsPortal {
                    session_path: path_server.clone(),
                    bind_response: 0,
                    list_response: 0,
                    create_response: 0,
                    v1_only: false,
                    bound: Arc::new(Mutex::new(Vec::new())),
                    log: Arc::clone(&log_server),
                },
            )
            .serve_at(
                path_server.as_str(),
                FakeSession {
                    path: path_server.clone(),
                    log: Arc::clone(&log_server),
                },
            )
            .build()
            .await
            .expect("portal server");

        let client = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("client conn");
        let session = GlobalShortcuts::open_on(client)
            .await
            .expect("opens session");
        drop(session);

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while log_server
            .lock()
            .expect("log lock")
            .closed_sessions
            .is_empty()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "dropping GlobalShortcuts must send Session.Close"
            );
            meridian_loop::sleep(Duration::from_millis(10)).await;
        }
        drop(server);

        let cancel_server = zbus::connection::Builder::address(address.as_str())
            .name(portal::PORTAL)
            .serve_at(
                portal::PORTAL_PATH,
                FakeGlobalShortcutsPortal {
                    session_path: path_server,
                    bind_response: 0,
                    list_response: 0,
                    create_response: 1,
                    v1_only: false,
                    bound: Arc::new(Mutex::new(Vec::new())),
                    log: Arc::clone(&log_server),
                },
            )
            .build()
            .await
            .expect("cancel server");

        let client2 = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("client2 conn");
        let err = GlobalShortcuts::open_on(client2)
            .await
            .expect_err("declined CreateSession must fail");
        assert!(matches!(err, GlobalShortcutsError::Canceled), "{err:?}");
        drop(cancel_server);
    });

    assert_eq!(
        *log.lock().expect("log lock").closed_sessions,
        vec![session_path]
    );
}

#[test]
fn global_shortcuts_marks_closed_when_portal_disconnects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let address = bus.address().to_owned();
    let session_path = "/org/freedesktop/portal/desktop/session/test/drop".to_owned();

    on_loop(async move {
        let log = Arc::new(Mutex::new(PortalLog::default()));
        let server = zbus::connection::Builder::address(address.as_str())
            .name(portal::PORTAL)
            .serve_at(
                portal::PORTAL_PATH,
                FakeGlobalShortcutsPortal {
                    session_path: session_path.clone(),
                    bind_response: 0,
                    list_response: 0,
                    create_response: 0,
                    v1_only: false,
                    bound: Arc::new(Mutex::new(Vec::new())),
                    log: Arc::clone(&log),
                },
            )
            .serve_at(
                session_path.as_str(),
                FakeSession {
                    path: session_path.clone(),
                    log,
                },
            )
            .build()
            .await
            .expect("portal server");

        let client = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("client conn");
        let session = GlobalShortcuts::open_on(client)
            .await
            .expect("opens session");
        assert!(!session.is_closed());

        let rx = session.0.events_rx.clone();
        let _ = server.close().await;
        let event = meridian_loop::within(Duration::from_secs(2), rx.recv())
            .await
            .expect("portal disconnect must deliver Closed promptly")
            .expect("Closed event");
        assert_eq!(event, ShortcutEvent::Closed);
        assert!(session.is_closed());
    });
}
