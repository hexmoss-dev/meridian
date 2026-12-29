use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;
use crate::passwords::{Keyring, Saved, SshKey};

#[test]
fn granted_from_raw_uses_supplied_unknown_app_label_and_id_fallback() {
    let anon = Granted::from_raw(
        RawGranted {
            table: "screencast",
            id: "1".to_owned(),
            app: None,
            app_id: String::new(),
            does: "shares-the-screen-without-asking",
        },
        "An application",
        None,
    );
    assert_eq!(anon.name, "An application");
    assert!(anon.icon.is_none());

    let unknown = Granted::from_raw(
        RawGranted {
            table: "screencast",
            id: "2".to_owned(),
            app: None,
            app_id: "org.example.nonexistent.App".to_owned(),
            does: "shares-the-screen-without-asking",
        },
        "An application",
        None,
    );
    assert_eq!(unknown.name, "org.example.nonexistent.App");
}

#[test]
fn forget_emits_toast_when_permission_store_call_fails() {
    use std::cell::{Cell, RefCell};

    struct ToastHarness {
        toasts: Rc<RefCell<Vec<String>>>,
        refreshed: Rc<Cell<bool>>,
    }

    impl App for ToastHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            match message {
                Shown::Toast(text) => self.toasts.borrow_mut().push(text),
                Shown::Privacy(Message::Remembered(_)) => self.refreshed.set(true),
                _ => {}
            }
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(meridian_toolkit::empty()))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let address = bus.address().to_owned();
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let refreshed = Rc::new(Cell::new(false));
    let toasts_h = Rc::clone(&toasts);
    let refreshed_h = Rc::clone(&refreshed);
    let mut app = AppDriver::new(move |sender| {
        meridian_loop::spawn(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .expect("connected");
            let store = Rc::new(Store {
                connection,
                sender,
                wrap: Shown::Privacy,
                catalog: AppCatalog::new(),
                reading: Cell::new(0),
                following: std::cell::OnceCell::new(),
            });
            let granted = Granted::from_raw(
                RawGranted {
                    table: "screencast",
                    id: "perm-1".to_owned(),
                    app: None,
                    app_id: String::new(),
                    does: "shares-the-screen-without-asking",
                },
                "An application",
                None,
            );
            store.forget(&granted);
        });
        ToastHarness {
            toasts: toasts_h,
            refreshed: refreshed_h,
        }
    });
    app.run_until("forget completes", |_| refreshed.get());
    assert_eq!(
        toasts.borrow().as_slice(),
        &[tr!("could-not-save-changes", error = "perm-1")]
    );
}

struct PrivacyHarness {
    page: Privacy,
    ui: Ui,
    subpage: Option<String>,
}

impl PrivacyHarness {
    fn new(keyrings: Read) -> Self {
        Self {
            page: Privacy {
                store: None,
                remembered: Rc::from([]),
                remembered_loaded: true,
                passwords: None,
                keyrings: Rc::new(keyrings),
                keyrings_loaded: true,
                asking: None,
            },
            ui: Ui::default(),
            subpage: None,
        }
    }

    fn loading() -> Self {
        Self {
            page: Privacy {
                store: None,
                remembered: Rc::from([]),
                remembered_loaded: false,
                passwords: None,
                keyrings: Rc::default(),
                keyrings_loaded: false,
                asking: None,
            },
            ui: Ui::default(),
            subpage: None,
        }
    }
}

impl App for PrivacyHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        match message {
            Shown::PushSubpage(id) => self.subpage = Some(id),
            Shown::PopSubpage => self.subpage = None,
            other => self.page.update(&self.ui, &other),
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        let content = match self.subpage.as_deref() {
            Some(id) => self
                .page
                .subpage(&self.ui, id)
                .map_or_else(|| self.page.view(&self.ui), |sub| sub.content),
            None => self.page.view(&self.ui),
        };
        Body::page(ToolkitPage::new(content)).over(self.page.dialog(&self.ui))
    }
}

fn unlocked_read() -> Read {
    Read {
        keyrings: vec![Keyring {
            path: "/org/freedesktop/secrets/collection/login".to_owned(),
            label: "Login".to_owned(),
            locked: false,
        }],
        saved: Some(vec![
            Saved {
                path: "/org/freedesktop/secrets/collection/login/1".to_owned(),
                label: "Mail Password".to_owned(),
                app: "Mail".to_owned(),
                modified: 1_700_000_000,
                app_secret: false,
            },
            Saved {
                path: "/org/freedesktop/secrets/collection/login/2".to_owned(),
                label: "Browser Secret".to_owned(),
                app: "Browser".to_owned(),
                modified: 1_700_000_000,
                app_secret: true,
            },
        ]),
        login_locked: Some(false),
        keys: vec![
            SshKey {
                path: "/home/user/.ssh/id_ed25519".to_owned(),
                name: "id_ed25519".to_owned(),
                loaded: true,
            },
            SshKey {
                path: "/home/user/.ssh/id_rsa".to_owned(),
                name: "id_rsa".to_owned(),
                loaded: false,
            },
        ],
    }
}

#[test]
fn unloaded_privacy_does_not_show_empty_sharing_or_keyring_copy() {
    let mut app = AppDriver::new(|_| PrivacyHarness::loading());
    app.send(Shown::PushSubpage(SUBPAGE_KEYRINGS.to_owned()));
    assert!(!app.shows("No login keyring yet"));
    app.send(Shown::PushSubpage(SUBPAGE_REMEMBERED.to_owned()));
    assert!(!app.shows(&tr!("no-app-shares-the-screen-controls")));

    app.send(Shown::Privacy(Message::Loaded(Rc::new(Initial {
        store: None,
        remembered: Rc::from([]),
        remembered_loaded: true,
        passwords: None,
        keyrings: Rc::default(),
        keyrings_loaded: true,
    }))));
    assert!(app.shows(&tr!("no-app-shares-the-screen-controls")));
    app.send(Shown::PushSubpage(SUBPAGE_KEYRINGS.to_owned()));
    assert!(app.shows("No login keyring yet"));
}

#[test]
fn atomic_loaded_updates_remembered_and_keyrings_together() {
    let mut app = AppDriver::new(|_| PrivacyHarness::loading());
    let granted = Granted {
        table: "screencast",
        id: "token".to_owned(),
        app: None,
        name: "Screen Recorder".to_owned(),
        icon: None,
        does: "shares-the-screen-without-asking",
    };
    app.send(Shown::Privacy(Message::Loaded(Rc::new(Initial {
        store: None,
        remembered: Rc::from([granted]),
        remembered_loaded: true,
        passwords: None,
        keyrings: Rc::new(unlocked_read()),
        keyrings_loaded: true,
    }))));
    assert!(app.shows("1 permission"));
    assert!(app.shows("Unlocked · 2 saved"));
    assert!(app.shows("2 keys · 1 unlocked"));

    app.send(Shown::PushSubpage(SUBPAGE_REMEMBERED.to_owned()));
    assert!(app.shows("Screen Recorder"));
    app.send(Shown::PushSubpage(SUBPAGE_KEYRINGS.to_owned()));
    assert!(app.shows("Login"));
    assert!(app.shows("Saved Passwords"));
}

#[test]
fn empty_keyrings_state_renders_single_compact_section() {
    let mut app = AppDriver::new(|_| PrivacyHarness::new(Read::default()));
    assert!(app.shows("Keyrings & Passwords"));
    assert!(app.shows("No login keyring yet"));

    app.send(Shown::PushSubpage(SUBPAGE_KEYRINGS.to_owned()));
    assert!(app.shows("Keyrings"));
    assert!(app.shows("No login keyring yet"));
    assert!(!app.shows("Saved Passwords"));
}

#[test]
fn unlocked_keyring_opens_keyrings_and_ssh_keys_subpages() {
    let mut app = AppDriver::new(|_| PrivacyHarness::new(unlocked_read()));
    assert!(app.shows("Keyrings & Passwords"));
    assert!(app.shows("Unlocked · 2 saved"));
    assert!(app.shows("SSH Keys"));
    assert!(app.shows("2 keys · 1 unlocked"));
    assert!(!app.shows("Mail Password"));
    assert!(!app.shows("id_ed25519"));

    app.press("Keyrings & Passwords");
    assert!(app.shows("Login"));
    assert!(app.shows("Mail Password"));
    assert!(app.shows("Browser Secret"));

    app.press_nth("Delete", 0);
    assert!(app.shows("Delete “Mail Password”?"));
    app.press("Cancel");
    assert!(!app.shows("Delete “Mail Password”?"));
    assert!(app.shows("Mail Password"));

    app.send(Shown::PopSubpage);
    app.press("SSH Keys");
    assert!(app.shows("id_ed25519"));
    assert!(app.shows("id_rsa"));
    app.send(Shown::PopSubpage);
    assert!(!app.shows("id_ed25519"));
}

#[test]
fn locking_login_keyring_hides_saved_passwords_and_closes_delete_alert() {
    let mut app = AppDriver::new(|_| PrivacyHarness::new(unlocked_read()));
    app.press("Keyrings & Passwords");
    assert!(app.shows("Mail Password"));
    app.press_nth("Delete", 0);
    assert!(app.shows("Delete “Mail Password”?"));

    app.send(Shown::Privacy(Message::Keyrings(Rc::new(Read {
        keyrings: vec![Keyring {
            path: "/org/freedesktop/secrets/collection/login".to_owned(),
            label: "Login".to_owned(),
            locked: true,
        }],
        saved: None,
        login_locked: Some(true),
        keys: Vec::new(),
    }))));
    assert!(!app.shows("Delete “Mail Password”?"));
    assert!(!app.shows("Mail Password"));
    assert!(app.shows("Saved Passwords"));
    assert!(app.shows("Locked"));
}

const PARTIAL_STORE_XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.PermissionStore">
  <method name="List"><arg type="s" direction="in"/><arg type="as" direction="out"/></method>
  <method name="Lookup">
    <arg type="s" direction="in"/><arg type="s" direction="in"/>
    <arg type="a{sas}" direction="out"/><arg type="v" direction="out"/>
  </method>
</interface></node>"#;
const PARTIAL_SECRETS_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Service">
  <property name="Collections" type="ao" access="read"/>
</interface></node>"#;
const PARTIAL_COLLECTION_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Collection">
  <property name="Label" type="s" access="read"/>
  <property name="Locked" type="b" access="read"/>
</interface></node>"#;

fn start_partial_store(address: &str) -> meridian_testing::Service {
    use meridian_testing::{Reply, Service, value};

    Service::builder(STORE)
        .object(STORE_PATH, PARTIAL_STORE_XML, |call| {
            Ok(match call.method.as_str() {
                "List" => {
                    let table: String = call.args();
                    let ids = if table == "screencast" {
                        vec!["token".to_owned()]
                    } else {
                        Vec::new()
                    };
                    Reply::with((ids,))
                }
                "Lookup" => {
                    let (table, id): (String, String) = call.args();
                    let apps: HashMap<String, Vec<String>> = if table == "screencast"
                        && id == "token"
                    {
                        HashMap::from([("org.example.Recorder".to_owned(), vec!["yes".to_owned()])])
                    } else {
                        HashMap::new()
                    };
                    Reply::with((apps, value(0_u32)))
                }
                _ => Reply::empty(),
            })
        })
        .start(address)
}

fn start_partial_secrets(address: &str) -> meridian_testing::Service {
    use meridian_testing::{Service, value};
    use zbus::OwnedObjectPath;

    let login = "/org/freedesktop/secrets/collection/login";
    Service::builder(SECRETS_SERVICE)
        .properties(
            "/org/freedesktop/secrets",
            PARTIAL_SECRETS_XML,
            [(
                "Collections",
                value(vec![OwnedObjectPath::try_from(login).expect("login path")]),
            )],
        )
        .properties(
            login,
            PARTIAL_COLLECTION_XML,
            [("Label", value("Login")), ("Locked", value(true))],
        )
        .start(address)
}

fn preload_partial_privacy(address: &str) -> (AppDriver<PrivacyHarness>, Initial) {
    use std::cell::RefCell;

    let client = zbus::block_on(zbus::connection::Builder::address(address).build())
        .expect("client connection");
    let preloaded: Rc<RefCell<Option<Initial>>> = Rc::default();
    let slot = Rc::clone(&preloaded);
    let mut app = AppDriver::new(move |sender| {
        meridian_loop::spawn(async move {
            *slot.borrow_mut() =
                connect_and_read_on(client, sender, AppCatalog::new(), true, Shown::Privacy).await;
        });
        PrivacyHarness::loading()
    });
    app.run_until("partial privacy preload completes", |_| {
        preloaded.borrow().is_some()
    });
    let initial = preloaded.borrow_mut().take().expect("partial initial");
    (app, initial)
}

#[test]
fn partial_ownership_secrets_only_still_reads_permission_store_on_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let test_bus = meridian_testing::Bus::start(dir.path());
    let secrets = start_partial_secrets(test_bus.address());
    let (mut app, initial) = preload_partial_privacy(test_bus.address());
    assert!(initial.keyrings_loaded && !initial.remembered_loaded);
    assert_eq!(initial.keyrings.keyrings.len(), 1);
    assert!(initial.remembered.is_empty());

    let store = start_partial_store(test_bus.address());
    app.send(Shown::Privacy(Message::Loaded(Rc::new(initial))));
    app.send(Shown::PushSubpage(SUBPAGE_REMEMBERED.to_owned()));
    assert!(!app.shows(&tr!("no-app-shares-the-screen-controls")));
    app.run_until("unread permission store loaded on open", |driver| {
        driver.shows("org.example.Recorder")
    });
    drop((store, secrets, test_bus, dir));
}

#[test]
fn partial_ownership_store_only_still_reads_secrets_on_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let test_bus = meridian_testing::Bus::start(dir.path());
    let store = start_partial_store(test_bus.address());
    let (mut app, initial) = preload_partial_privacy(test_bus.address());
    assert!(initial.remembered_loaded && !initial.keyrings_loaded);
    assert_eq!(initial.remembered.len(), 1);
    assert!(initial.keyrings.keyrings.is_empty());

    let secrets = start_partial_secrets(test_bus.address());
    app.send(Shown::Privacy(Message::Loaded(Rc::new(initial))));
    app.send(Shown::PushSubpage(SUBPAGE_KEYRINGS.to_owned()));
    assert!(!app.shows("No login keyring yet"));
    app.run_until("unread secrets loaded on open", |driver| {
        driver.shows("Login")
    });
    drop((secrets, store, test_bus, dir));
}
