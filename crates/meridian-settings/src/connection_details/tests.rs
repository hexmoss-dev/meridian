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
