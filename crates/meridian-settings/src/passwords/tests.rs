use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use meridian_testing::{Bus, Reply, Service, value};
use meridian_toolkit::surface::{Component, Surface};
use meridian_toolkit::testing::Driver;

use super::*;

struct Sink(Rc<RefCell<Vec<Shown>>>);

impl Component for Sink {
    type Message = Shown;
    fn update(&mut self, message: Shown) {
        self.0.borrow_mut().push(message);
    }
    fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

const SERVICE_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Service">
  <method name="ChangeLock"><arg type="o" direction="in"/><arg type="o" direction="out"/></method>
  <property name="Collections" type="ao" access="read"/>
</interface></node>"#;
const PROMPT_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Prompt">
  <method name="Prompt"><arg type="s" direction="in"/></method>
  <signal name="Completed"><arg type="b"/><arg type="v"/></signal>
</interface></node>"#;
const KEYRING_XML: &str = r#"<node><interface name="org.hexmoss.meridian.Keyring1">
  <method name="SshKeys"><arg type="a(ssb)" direction="out"/></method>
</interface></node>"#;
const PROMPT_PATH: &str = "/org/freedesktop/secrets/prompt/1";

#[test]
fn prompted_action_waits_for_completed_before_refreshing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let service = Service::builder(SECRETS)
        .object_with_properties(
            SERVICE_PATH,
            SERVICE_XML,
            [("Collections", value(Vec::<OwnedObjectPath>::new()))],
            |call, _| {
                Ok(if call.method == "ChangeLock" {
                    Reply::with((object_path(PROMPT_PATH),))
                } else {
                    Reply::empty()
                })
            },
        )
        .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
        .object(KEYRING_PATH, KEYRING_XML, |_| {
            Ok(Reply::with((Vec::<(String, String, bool)>::new(),)))
        })
        .start(bus.address());

    let received = Rc::new(RefCell::new(Vec::new()));
    let sink_log = Rc::clone(&received);
    let mut driver = Driver::new(move |_| Sink(sink_log));
    let sender = driver.sender();

    let connection = zbus::block_on(async {
        zbus::connection::Builder::address(bus.address())
            .expect("bus address")
            .build()
            .await
            .expect("bus connection")
    });
    let passwords = Rc::new(Passwords {
        connection,
        sender,
        wrap: Shown::Privacy,
        catalog: AppCatalog::new(),
        reading: Cell::new(0),
        due: Cell::new(false),
        following: RefCell::default(),
    });

    passwords.change(LOGIN);
    let deadline = Instant::now() + Duration::from_secs(3);
    while service.calls_to("Prompt").is_empty() && Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(service.calls_to("Prompt").len(), 1, "Prompt must be called");

    for _ in 0..10 {
        driver.settle();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        service.calls_to("SshKeys").is_empty(),
        "must not refresh keyring list before Prompt.Completed fires"
    );

    service.emit(
        PROMPT_PATH,
        secret::PROMPT,
        "Completed",
        &(false, value(0_u32)),
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while service.calls_to("SshKeys").is_empty() && Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        service.calls_to("SshKeys").len(),
        1,
        "must refresh keyring list once Prompt.Completed fires"
    );
}

#[test]
fn prompted_action_returns_when_secrets_service_vanishes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let service = Service::builder(SECRETS)
        .object_with_properties(
            SERVICE_PATH,
            SERVICE_XML,
            [("Collections", value(Vec::<OwnedObjectPath>::new()))],
            |call, _| {
                Ok(if call.method == "ChangeLock" {
                    Reply::with((object_path(PROMPT_PATH),))
                } else {
                    Reply::empty()
                })
            },
        )
        .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
        .start(bus.address());

    let received = Rc::new(RefCell::new(Vec::new()));
    let sink_log = Rc::clone(&received);
    let mut driver = Driver::new(move |_| Sink(sink_log));
    let sender = driver.sender();

    let connection = zbus::block_on(async {
        zbus::connection::Builder::address(bus.address())
            .expect("bus address")
            .build()
            .await
            .expect("bus connection")
    });
    let passwords = Rc::new(Passwords {
        connection,
        sender,
        wrap: Shown::Privacy,
        catalog: AppCatalog::new(),
        reading: Cell::new(0),
        due: Cell::new(false),
        following: RefCell::default(),
    });

    passwords.change(LOGIN);
    let deadline = Instant::now() + Duration::from_secs(3);
    while service.calls_to("Prompt").is_empty() && Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(service.calls_to("Prompt").len(), 1);
    drop(service);

    let deadline = Instant::now() + Duration::from_secs(3);
    while received.borrow().is_empty() && Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !received.borrow().is_empty(),
        "prompt waiter must unblock and refresh when secrets owner vanishes"
    );
}

#[test]
fn app_of_uses_preresolved_desktop_names_without_sync_lookup() {
    let resolved = HashMap::from([("org.example.App".to_owned(), "Example App".to_owned())]);
    let attrs = HashMap::from([
        ("xdg:schema".to_owned(), APP_SECRET.to_owned()),
        ("app_id".to_owned(), "org.example.App".to_owned()),
    ]);
    assert_eq!(app_of(&attrs, &resolved, "SSH key"), "Example App");

    let fallback = HashMap::from([
        ("xdg:schema".to_owned(), APP_SECRET.to_owned()),
        ("app_id".to_owned(), "org.example.Unknown".to_owned()),
    ]);
    assert_eq!(
        app_of(&fallback, &resolved, "SSH key"),
        "org.example.Unknown"
    );
}

fn sample_saved(label: &str) -> Saved {
    Saved {
        path: format!("/org/freedesktop/secrets/collection/login/{label}"),
        label: label.to_owned(),
        app: "Browser".to_owned(),
        modified: 1_700_000_000,
        app_secret: false,
    }
}

fn sample_key(name: &str, loaded: bool) -> SshKey {
    SshKey {
        path: format!("/home/user/.ssh/{name}"),
        name: name.to_owned(),
        loaded,
    }
}

#[test]
fn saved_summary_subtitle_reflects_lock_and_count() {
    assert_eq!(saved_summary_subtitle(true, None), "Locked");
    assert_eq!(saved_summary_subtitle(false, None), "Locked");
    assert_eq!(saved_summary_subtitle(false, Some(&[])), "None saved");
    assert_eq!(
        saved_summary_subtitle(false, Some(&[sample_saved("one")])),
        "1 saved"
    );
    assert_eq!(
        saved_summary_subtitle(false, Some(&[sample_saved("one"), sample_saved("two")])),
        "2 saved"
    );
}

#[test]
fn ssh_keys_summary_subtitle_reflects_total_and_unlocked() {
    assert_eq!(
        ssh_keys_summary_subtitle(&[sample_key("id_ed25519", false)]),
        "1 key"
    );
    assert_eq!(
        ssh_keys_summary_subtitle(&[sample_key("id_ed25519", false), sample_key("id_rsa", false),]),
        "2 keys"
    );
    assert_eq!(
        ssh_keys_summary_subtitle(&[sample_key("id_ed25519", true), sample_key("id_rsa", false),]),
        "2 keys · 1 unlocked"
    );
}
