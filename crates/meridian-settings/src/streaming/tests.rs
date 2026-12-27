use std::{
    cell::RefCell,
    ffi::OsStr,
    net::Ipv4Addr,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_toolkit::surface::{Component, Surface};
use meridian_toolkit::testing::Driver;

use super::{
    service::{pair_with_pc_within, reachable_at, routed},
    *,
};

const ROUTES: &str = "\
Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0
wlan0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0
docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0
";

fn connected() -> Vec<(String, Ipv4Addr)> {
    vec![
        ("docker0".to_owned(), Ipv4Addr::new(172, 17, 0, 1)),
        ("wlan0".to_owned(), Ipv4Addr::new(192, 168, 1, 20)),
    ]
}

#[test]
fn only_the_interfaces_default_routes_leave_by_are_routed() {
    assert_eq!(routed(ROUTES), ["wlan0"]);
}

#[test]
fn a_device_is_told_the_address_on_the_default_route() {
    assert_eq!(
        reachable_at(connected(), &routed(ROUTES)),
        [Ipv4Addr::new(192, 168, 1, 20)]
    );
}

#[test]
fn without_a_default_route_every_connected_address_is_told() {
    assert_eq!(reachable_at(connected(), &[]).len(), 2);
}

#[test]
fn hung_pc_pairing_times_out_and_reports_failure() {
    struct Sink(Rc<RefCell<Vec<bool>>>);
    impl Component for Sink {
        type Message = Shown;
        fn update(&mut self, message: Shown) {
            if let Shown::Streaming(Message::PcPairingOver(paired)) = message {
                self.0.borrow_mut().push(paired);
            }
        }
        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
            Vec::new()
        }
    }

    let results = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&results);
    let mut driver = Driver::new(move |_| Sink(log));
    let _task = pair_with_pc_within(
        &driver.sender(),
        "sh",
        &[OsStr::new("-c"), OsStr::new("sleep 30")],
        "127.0.0.1",
        "123456",
        Duration::from_millis(150),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while results.borrow().is_empty() && Instant::now() < deadline {
        driver.settle();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*results.borrow(), vec![false]);
}

#[test]
fn panel_message_updates_streaming_panel_after_async_load() {
    let app = meridian_toolkit::testing::AppDriver::new(|sender| {
        let mut streaming = Streaming {
            sender,
            allowed: ServiceState::Checking,
            devices: Vec::new(),
            pairing: None,
            pcs: Vec::new(),
            panel: None,
            pc_pairing: None,
            details: None,
            refresh_on_show: false,
        };
        let ui = Ui::default();
        let loaded = Panel {
            width: 2880,
            height: 1800,
            millihertz: 120_000,
        };
        streaming.update(
            &ui,
            &Shown::Streaming(Message::Ready(Rc::new(Initial {
                allowed: None,
                panel: Some(loaded),
                devices: Vec::new(),
                pcs: Vec::new(),
            }))),
        );
        assert_eq!(streaming.panel, Some(loaded));
        assert_eq!(streaming.allowed, ServiceState::Unavailable);
        streaming.update(&ui, &Shown::Streaming(Message::Allowed(Some(true))));
        assert_eq!(streaming.allowed, ServiceState::Available(true));
        crate::window::Settings::new(streaming.sender.clone(), None)
    });
    drop(app);
}

#[test]
fn first_show_after_preload_refreshes_streaming_without_clearing_ui() {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};
    use std::path::PathBuf;

    struct StreamingHarness {
        page: Box<dyn Page>,
        ui: Ui,
        saw_machines: bool,
        saw_allowed: bool,
    }

    impl App for StreamingHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            if let Shown::Show(ref name) = message {
                self.page.showing(name == "streaming");
                return;
            }
            match &message {
                Shown::Streaming(Message::Machines { .. }) => {
                    self.saw_machines = true;
                    return;
                }
                Shown::Streaming(Message::Allowed(_)) => {
                    self.saw_allowed = true;
                    return;
                }
                _ => {}
            }
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui)))
        }
    }

    let device = Machine {
        file: PathBuf::from("/tmp/desk-tablet.toml"),
        name: "Desk Tablet".to_owned(),
        address: String::new(),
        size: Size::Automatic,
        millihertz: None,
        quality: Quality::Automatic,
        qualities: None,
    };
    let mut preload = Preload::for_test();
    preload.apply_test(&crate::window::PreloadMessage::Streaming(Rc::new(
        Initial {
            allowed: Some(true),
            panel: None,
            devices: vec![device],
            pcs: Vec::new(),
        },
    )));

    let mut app = AppDriver::new(|sender| StreamingHarness {
        page: page(&sender, &preload),
        ui: Ui::default(),
        saw_machines: false,
        saw_allowed: false,
    });
    assert!(app.shows("Desk Tablet"));
    assert!(!app.shows(&tr!("checking-availability")));

    app.send(Shown::Show("streaming".to_owned()));
    assert!(app.shows("Desk Tablet"));
    app.run_until("silent streaming refresh delivered", |driver| {
        driver.with(|h| h.saw_machines && h.saw_allowed)
    });
    assert!(app.shows("Desk Tablet"));
}
#[test]
fn spaced_splits_at_character_midpoint_for_ascii_and_multibyte_text() {
    assert_eq!(spaced("123456"), "123 456");
    assert_eq!(spaced("абв"), "а бв");
    assert_eq!(spaced("привет"), "при вет");
}

#[test]
fn streaming_connect_and_forget_failures_emit_toasts() {
    struct Sink {
        toasts: Rc<RefCell<Vec<String>>>,
        machines_seen: Rc<std::cell::Cell<bool>>,
    }
    impl Component for Sink {
        type Message = Shown;
        fn update(&mut self, message: Shown) {
            match message {
                Shown::Toast(text) => self.toasts.borrow_mut().push(text),
                Shown::Streaming(Message::Machines { .. }) => self.machines_seen.set(true),
                _ => {}
            }
        }
        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
            Vec::new()
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let address = bus.address().to_owned();
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let machines_seen = Rc::new(std::cell::Cell::new(false));
    let t = Rc::clone(&toasts);
    let m = Rc::clone(&machines_seen);
    let mut driver = Driver::new(move |_| Sink {
        toasts: t,
        machines_seen: m,
    });

    // Forget on a non-existent machine file fails and emits toast.
    let missing = Machine {
        file: dir.path().join("missing.toml"),
        name: "Missing".to_owned(),
        address: String::new(),
        size: Size::Automatic,
        millihertz: None,
        quality: Quality::Automatic,
        qualities: None,
    };
    service::forget_machine_async(&driver.sender(), missing);
    driver.run_until("forget completes", |_| machines_seen.get());
    assert_eq!(
        toasts.borrow().as_slice(),
        &[tr!("could-not-change-streaming")]
    );

    // D-Bus Activate failure on isolated bus without shell owner returns Err.
    let failed = Rc::new(std::cell::Cell::new(false));
    let failed_flag = Rc::clone(&failed);
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .expect("address")
            .build()
            .await
            .expect("connected");
        assert!(service::connect_on(&connection, "device-1").await.is_err());
        failed_flag.set(true);
    });
    driver.run_until("connect_on fails", |_| failed.get());
}
