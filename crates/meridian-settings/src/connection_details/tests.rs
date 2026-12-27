use super::*;

#[test]
fn a_join_code_escapes_the_marks_it_is_made_of() {
    assert_eq!(
        join_code("Café; \"Home\"", "a:b,c\\d"),
        r#"WIFI:T:WPA;S:Café\; \"Home\";P:a\:b\,c\\d;;"#
    );
}

#[test]
fn the_security_offered_is_the_strongest() {
    assert_eq!(security(1, 0, 0x400 | 0x100), tr!("wpa3-personal"));
    assert_eq!(security(1, 0x100, 0x100), tr!("wpa2-personal"));
    assert_eq!(security(1, 0, 0), "WEP");
}

#[test]
fn the_band_follows_the_frequency() {
    assert_eq!(band(2437), tr!("band-ghz", band = "2.4"));
    assert_eq!(band(5180), tr!("band-ghz", band = "5"));
    assert_eq!(band(6115), tr!("band-ghz", band = "6"));
}

struct FakeStore {
    stored: std::cell::RefCell<Settings>,
    in_flight: std::cell::Cell<usize>,
    max_in_flight: std::cell::Cell<usize>,
}

impl FakeStore {
    async fn apply(self: Rc<Self>, edits: Vec<Edit>, on_read: Option<Box<dyn FnOnce()>>) {
        let active = self.in_flight.get() + 1;
        self.in_flight.set(active);
        self.max_in_flight.set(self.max_in_flight.get().max(active));
        let mut snapshot = self.stored.borrow().clone();
        meridian_loop::yield_now().await;
        if let Some(on_read) = on_read {
            on_read();
        }
        for edit in edits {
            edit(&mut snapshot);
        }
        meridian_loop::yield_now().await;
        *self.stored.borrow_mut() = snapshot;
        self.in_flight.set(self.in_flight.get() - 1);
    }
}

#[test]
fn overlapping_connection_edits_preserve_all_changes() {
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let mut initial = Settings::new();
    put(&mut initial, "connection", "autoconnect", owned(true));
    put(&mut initial, "connection", "metered", owned(0i32));
    let store = Rc::new(FakeStore {
        stored: std::cell::RefCell::new(initial),
        in_flight: std::cell::Cell::new(0),
        max_in_flight: std::cell::Cell::new(0),
    });
    let queue = Rc::new(EditQueue::default());
    let path = "/org/freedesktop/NetworkManager/Settings/1".to_owned();
    let mid_flight_sent = Rc::new(std::cell::Cell::new(false));

    let enqueue_one = |edit: Edit| {
        let store = Rc::clone(&store);
        let queue_for_hook = Rc::clone(&queue);
        let sent = Rc::clone(&mid_flight_sent);
        queue.enqueue(path.clone(), edit, move |path, edits| {
            let store_for_hook = Rc::clone(&store);
            let queue_for_hook = Rc::clone(&queue_for_hook);
            let hook = (!sent.replace(true)).then(|| {
                Box::new(move || {
                    let store_inner = Rc::clone(&store_for_hook);
                    queue_for_hook.enqueue(
                        path,
                        Box::new(|settings| {
                            put(
                                settings,
                                "802-11-wireless",
                                "assigned-mac-address",
                                owned("random"),
                            );
                        }),
                        move |_, edits| Rc::clone(&store_inner).apply(edits, None),
                    );
                }) as Box<dyn FnOnce()>
            });
            Rc::clone(&store).apply(edits, hook)
        });
    };

    enqueue_one(Box::new(|settings| {
        put(settings, "connection", "autoconnect", owned(false));
    }));
    enqueue_one(Box::new(|settings| {
        put(settings, "connection", "metered", owned(1i32));
    }));

    let _ = running.settle();
    let saved = store.stored.borrow();
    let connection = saved.get("connection").expect("connection section");
    assert_eq!(get::<bool>(connection, "autoconnect"), Some(false));
    assert_eq!(get::<i32>(connection, "metered"), Some(1));
    let wireless = saved.get("802-11-wireless").expect("wireless section");
    assert_eq!(
        get::<String>(wireless, "assigned-mac-address").as_deref(),
        Some("random")
    );
    assert_eq!(store.max_in_flight.get(), 1);
}

#[test]
fn apply_edits_update_failure_emits_toast_and_re_reads_saved_settings() {
    use meridian_testing::{Bus, Reply, Service};
    use meridian_toolkit::{App, Body, Context, Page, empty, testing::AppDriver};
    use std::cell::{Cell, RefCell};

    const CONN_PATH: &str = "/org/freedesktop/NetworkManager/Settings/1";
    const CONN_XML: &str = r#"<node><interface name="org.freedesktop.NetworkManager.Settings.Connection">
      <method name="GetSettings"><arg type="a{sa{sv}}" direction="out"/></method>
      <method name="Update"><arg type="a{sa{sv}}" direction="in"/></method>
    </interface></node>"#;

    struct Sink {
        toasts: Rc<RefCell<Vec<String>>>,
        read_back: Rc<Cell<bool>>,
    }
    impl App for Sink {
        type Message = Shown;
        fn update(&mut self, message: Self::Message) {
            match message {
                Shown::Toast(text) => self.toasts.borrow_mut().push(text),
                Shown::Details(Message::Read(path, settings, _))
                    if path == CONN_PATH
                        && settings
                            .get("connection")
                            .and_then(|section| get::<bool>(section, "autoconnect"))
                            == Some(true) =>
                {
                    self.read_back.set(true);
                }
                _ => {}
            }
        }
        fn body(&self, _: &Context) -> Body<Self::Message> {
            Body::page(Page::new(empty()))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let mut initial = Settings::new();
    put(&mut initial, "connection", "autoconnect", owned(true));
    let _service = Service::builder(SERVICE)
        .object(CONN_PATH, CONN_XML, move |call| {
            match call.method.as_str() {
                "GetSettings" => Ok(Reply::with((initial.clone(),))),
                "Update" => Err((
                    "org.freedesktop.NetworkManager.Settings.PermissionDenied".to_owned(),
                    "denied".to_owned(),
                )),
                _ => Ok(Reply::empty()),
            }
        })
        .start(bus.address());

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let read_back = Rc::new(Cell::new(false));
    let t = Rc::clone(&toasts);
    let r = Rc::clone(&read_back);
    let address = bus.address().to_owned();
    let mut app = AppDriver::new(move |sender| {
        meridian_loop::spawn(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .expect("address")
                .build()
                .await
                .expect("connected");
            apply_edits(
                &connection,
                &sender,
                CONN_PATH,
                vec![Box::new(|settings| {
                    put(settings, "connection", "autoconnect", owned(false));
                })],
                None,
            )
            .await;
        });
        Sink {
            toasts: t,
            read_back: r,
        }
    });

    app.run_until("re-read after failed update", |_| read_back.get());
    assert_eq!(toasts.borrow().len(), 1);
    assert!(toasts.borrow()[0].starts_with("Could not save changes:"));
}
