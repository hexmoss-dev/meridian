use std::cell::RefCell;

use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;

struct BluetoothHarness {
    page: Bluetooth,
    ui: Ui,
    toasts: Rc<RefCell<Vec<String>>>,
}

impl App for BluetoothHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Toast(text) = &message {
            self.toasts.borrow_mut().push(text.clone());
        }
        if matches!(message, Shown::Refresh) {
            self.page.loaded = true;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

fn sample_snapshot() -> Rc<Snapshot> {
    Rc::new(Snapshot {
        adapter: Some("/org/bluez/hci0".to_owned()),
        name: "Laptop".to_owned(),
        powered: true,
        discovering: false,
        discoverable: false,
        devices: vec![
            Device {
                path: "/org/bluez/hci0/dev_paired".to_owned(),
                name: "Headphones".to_owned(),
                icon: None,
                address: "11:22:33:44:55:66".to_owned(),
                paired: true,
                connected: false,
                trusted: false,
                battery: None,
            },
            Device {
                path: "/org/bluez/hci0/dev_nearby".to_owned(),
                name: "Speaker".to_owned(),
                icon: None,
                address: "AA:BB:CC:DD:EE:FF".to_owned(),
                paired: false,
                connected: false,
                trusted: false,
                battery: None,
            },
        ],
    })
}

fn harness(
    sender: Sender<Shown>,
    snapshot: Rc<Snapshot>,
    loaded: bool,
    toasts: Rc<RefCell<Vec<String>>>,
) -> BluetoothHarness {
    BluetoothHarness {
        page: Bluetooth {
            sender,
            connection: None,
            snapshot,
            loaded,
            shown: loaded,
            activated: loaded,
            doing: HashMap::new(),
            doing_gen: 0,
            details: None,
            asked_visible: None,
        },
        ui: Ui::default(),
        toasts,
    }
}

#[test]
fn unloaded_bluetooth_does_not_show_no_adapter_copy() {
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let mut app =
        AppDriver::new(|sender| harness(sender, Rc::default(), false, Rc::clone(&toasts)));
    assert!(!app.shows("No Bluetooth adapter"));

    app.send(Shown::Refresh);
    assert!(app.shows("No Bluetooth adapter"));
}

#[test]
fn connect_and_pair_without_connection_do_not_stick_busy_subtitle() {
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let mut app =
        AppDriver::new(|sender| harness(sender, sample_snapshot(), true, Rc::clone(&toasts)));
    app.send(Shown::Bluetooth(Message::Connect(
        "/org/bluez/hci0/dev_paired".to_owned(),
        true,
    )));
    app.send(Shown::Bluetooth(Message::Pair(
        "/org/bluez/hci0/dev_nearby".to_owned(),
    )));
    assert!(!app.shows("Connecting…"));
    assert!(!app.shows("Pairing…"));
    assert!(app.shows("Not Connected"));
}

#[test]
fn action_done_clears_matching_token_emits_toast_and_ignores_stale_token() {
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let mut app = AppDriver::new(|sender| {
        let mut h = harness(sender, sample_snapshot(), true, Rc::clone(&toasts));
        let path = "/org/bluez/hci0/dev_paired";
        let first = h.page.begin_action(path, tr!("connecting"));
        let second = h.page.begin_action(path, tr!("disconnecting"));
        assert_eq!((first, second), (1, 2));
        h
    });
    assert!(app.shows("Disconnecting…"));

    // Stale token 1 must neither clear token 2 nor emit a stale toast.
    app.send(Shown::Bluetooth(Message::ActionDone {
        path: "/org/bluez/hci0/dev_paired".to_owned(),
        token: 1,
        failed: Some(tr!("could-not-connect-bluetooth")),
    }));
    assert!(app.shows("Disconnecting…"));
    assert_eq!(toasts.borrow().as_slice(), &[] as &[String]);

    // Matching token 2 clears the busy label and surfaces its toast.
    app.send(Shown::Bluetooth(Message::ActionDone {
        path: "/org/bluez/hci0/dev_paired".to_owned(),
        token: 2,
        failed: Some(tr!("could-not-disconnect-bluetooth")),
    }));
    assert!(!app.shows("Disconnecting…"));
    assert!(app.shows("Not Connected"));
    assert_eq!(
        toasts.borrow().as_slice(),
        &[tr!("could-not-disconnect-bluetooth")]
    );
}

#[test]
fn dismissed_bluez_errors_are_recognized() {
    let canceled = zbus::Error::MethodError(
        zbus::names::OwnedErrorName::try_from("org.bluez.Error.Canceled").unwrap(),
        None,
        zbus::Message::method_call("/", "Pair")
            .unwrap()
            .build(&())
            .unwrap(),
    );
    let rejected = zbus::Error::MethodError(
        zbus::names::OwnedErrorName::try_from("org.bluez.Error.Rejected").unwrap(),
        None,
        zbus::Message::method_call("/", "Pair")
            .unwrap()
            .build(&())
            .unwrap(),
    );
    let failed = zbus::Error::MethodError(
        zbus::names::OwnedErrorName::try_from("org.bluez.Error.Failed").unwrap(),
        None,
        zbus::Message::method_call("/", "Connect")
            .unwrap()
            .build(&())
            .unwrap(),
    );
    assert!(is_user_dismissed(&canceled));
    assert!(is_user_dismissed(&rejected));
    assert!(!is_user_dismissed(&failed));
}
