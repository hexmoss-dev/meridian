use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{
    ASK_AGAIN, Rules, SCAN_INTERVAL, SWITCH_LOOKS, Switched, Target, due, next_scan_delay, plan,
};

#[test]
fn a_display_switching_hdr_is_looked_at_until_it_says_the_same_twice() {
    let mut switched = Switched::default();
    assert_eq!(switched.looked(None), (false, false));
    assert_eq!(switched.looked(Some(0.3)), (true, false));
    assert_eq!(switched.looked(Some(0.9)), (true, false));
    assert_eq!(switched.looked(None), (false, false));
    assert_eq!(switched.looked(Some(0.9)), (false, true));
}

#[test]
fn a_display_that_stays_silent_after_switching_hdr_is_let_be() {
    let mut switched = Switched::default();
    for _ in 1..SWITCH_LOOKS {
        assert_eq!(switched.looked(None), (false, false));
    }
    assert_eq!(switched.looked(None), (false, true));
}

#[test]
fn a_display_given_up_on_is_asked_again_a_minute_later() {
    let start = Instant::now();
    let given_up = HashMap::from([("DP-1".to_owned(), start)]);
    assert_eq!(due(&given_up, start + Duration::from_secs(3)), [""; 0]);
    assert_eq!(due(&given_up, start + ASK_AGAIN), ["DP-1"]);
}

const DISPLAYS: [&str; 3] = ["eDP-1", "DP-1", "HDMI-A-1"];

#[test]
fn a_level_goes_to_the_display_it_is_for() {
    let rules = Rules::default();
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 0.4, rules),
        Some((vec!["eDP-1"], 0.4))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::Named("DP-1"), 0.4, rules),
        Some((vec!["DP-1"], 0.4))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::All, 0.4, rules),
        Some((DISPLAYS.to_vec(), 0.4))
    );
    assert_eq!(plan(&DISPLAYS, Target::Named("DP-9"), 0.4, rules), None);
}

#[test]
fn with_the_same_brightness_everywhere_every_display_follows() {
    let rules = Rules {
        same: true,
        lowest: 0.0,
    };
    for target in [Target::Main, Target::Named("HDMI-A-1")] {
        assert_eq!(
            plan(&DISPLAYS, target, 0.7, rules),
            Some((DISPLAYS.to_vec(), 0.7))
        );
    }
    assert_eq!(plan(&DISPLAYS, Target::Named("DP-9"), 0.7, rules), None);
}

#[test]
fn no_level_goes_below_the_lowest_or_above_full() {
    let rules = Rules {
        same: false,
        lowest: 0.1,
    };
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 0.02, rules),
        Some((vec!["eDP-1"], 0.1))
    );
    assert_eq!(
        plan(&DISPLAYS, Target::Main, 1.5, rules),
        Some((vec!["eDP-1"], 1.0))
    );
}

#[test]
fn without_displays_nothing_is_set_and_nothing_is_wrong() {
    assert_eq!(
        plan(&[], Target::Main, 0.5, Rules::default()),
        Some((Vec::new(), 0.5))
    );
}

#[test]
fn lit_actual_ignores_blanking_zero_and_powered_down_backlight() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let dir_bl = root.join("class/backlight/panel");
    std::fs::create_dir_all(&dir_bl).expect("create backlight dir");
    let backlight = super::Backlight {
        name: "panel".to_owned(),
        max: 100,
        connector: "DSI-1".to_owned(),
    };

    std::fs::write(dir_bl.join("actual_brightness"), "40\n").expect("write actual");
    assert_eq!(backlight.lit_actual(root), Some(40));

    std::fs::write(dir_bl.join("actual_brightness"), "0\n").expect("write zero");
    assert_eq!(backlight.lit_actual(root), None);

    std::fs::write(dir_bl.join("actual_brightness"), "40\n").expect("restore actual");
    std::fs::write(dir_bl.join("bl_power"), "4\n").expect("write bl_power off");
    assert_eq!(backlight.lit_actual(root), None);

    std::fs::write(dir_bl.join("bl_power"), "0\n").expect("write bl_power on");
    assert_eq!(backlight.lit_actual(root), Some(40));
}

#[test]
fn next_scan_delay_disarms_when_settled_and_schedules_retries() {
    let start = Instant::now();
    let empty = HashMap::new();

    assert_eq!(
        next_scan_delay(true, false, false, &empty, start),
        None,
        "settled connected state with no pending work must arm no timer"
    );
    assert_eq!(
        next_scan_delay(false, false, false, &empty, start),
        Some(SCAN_INTERVAL),
        "disconnected compositor picture must retry at SCAN_INTERVAL"
    );
    assert_eq!(
        next_scan_delay(true, true, false, &empty, start),
        Some(SCAN_INTERVAL),
        "pending DDC probe retries must schedule SCAN_INTERVAL"
    );
    assert_eq!(
        next_scan_delay(true, false, true, &empty, start),
        Some(SCAN_INTERVAL),
        "active HDR switch queries must schedule SCAN_INTERVAL"
    );

    let given_up = HashMap::from([
        ("DP-1".to_owned(), start),
        ("HDMI-A-1".to_owned(), start + Duration::from_secs(20)),
    ]);
    assert_eq!(
        next_scan_delay(
            true,
            false,
            false,
            &given_up,
            start + Duration::from_secs(10)
        ),
        Some(ASK_AGAIN.saturating_sub(Duration::from_secs(10))),
        "only given_up entries must schedule directly at the earliest ASK_AGAIN deadline"
    );
    assert_eq!(
        next_scan_delay(true, false, false, &given_up, start + ASK_AGAIN),
        Some(Duration::ZERO),
        "elapsed given_up entry must not underflow"
    );
}

#[test]
fn backlight_queue_serializes_writes_and_coalesces_to_latest_value() {
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        future::Future,
        pin::Pin,
        rc::Rc,
        task::{Context, Poll, Waker},
    };

    #[derive(Default)]
    struct Gate {
        released: Cell<bool>,
        waker: RefCell<Option<Waker>>,
    }

    impl Gate {
        fn release(&self) {
            self.released.set(true);
            if let Some(waker) = self.waker.borrow_mut().take() {
                waker.wake();
            }
        }
    }

    struct WaitGate(Rc<Gate>);

    impl Future for WaitGate {
        type Output = ();
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0.released.get() {
                Poll::Ready(())
            } else {
                *self.0.waker.borrow_mut() = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    let mut running = meridian_loop::Loop::new().expect("loop");
    let queue = Rc::new(super::BacklightQueue::default());
    let started = Rc::new(RefCell::new(Vec::<u32>::new()));
    let finished = Rc::new(RefCell::new(Vec::<u32>::new()));
    let active = Rc::new(Cell::new(0_usize));
    let max_active = Rc::new(Cell::new(0_usize));
    let settled = Rc::new(Cell::new(0_usize));
    let gates: Rc<RefCell<VecDeque<Rc<Gate>>>> = Rc::default();

    let submit = |value: u32, level: f64| {
        let started = Rc::clone(&started);
        let finished = Rc::clone(&finished);
        let active = Rc::clone(&active);
        let max_active = Rc::clone(&max_active);
        let gates = Rc::clone(&gates);
        let settled = Rc::clone(&settled);
        super::submit_backlight_write(
            &queue,
            value,
            level,
            move |target| {
                let started = Rc::clone(&started);
                let finished = Rc::clone(&finished);
                let active = Rc::clone(&active);
                let max_active = Rc::clone(&max_active);
                let gates = Rc::clone(&gates);
                async move {
                    let gate = Rc::new(Gate::default());
                    gates.borrow_mut().push_back(Rc::clone(&gate));
                    let now = active.get() + 1;
                    active.set(now);
                    max_active.set(max_active.get().max(now));
                    started.borrow_mut().push(target);
                    WaitGate(gate).await;
                    active.set(active.get() - 1);
                    finished.borrow_mut().push(target);
                }
            },
            move || {
                settled.set(settled.get() + 1);
            },
        );
    };

    submit(10, 0.1);
    running.settle().expect("start first write");
    assert!(queue.is_busy());
    assert_eq!(*started.borrow(), vec![10]);

    submit(40, 0.4);
    submit(80, 0.8);
    running.settle().expect("coalesce pending writes");
    assert_eq!(
        *started.borrow(),
        vec![10],
        "only one backlight write may be in flight at a time"
    );
    assert_eq!(max_active.get(), 1);

    let gate_first = gates.borrow_mut().pop_front().expect("first gate");
    gate_first.release();
    running.settle().expect("advance to coalesced write");
    assert_eq!(*started.borrow(), vec![10, 80]);
    assert!(queue.is_busy());
    assert_eq!(settled.get(), 0);

    let gate_second = gates.borrow_mut().pop_front().expect("second gate");
    gate_second.release();
    running.settle().expect("drain queue");
    assert!(!queue.is_busy());
    assert_eq!(*finished.borrow(), vec![10, 80]);
    assert_eq!(settled.get(), 1);
}

#[test]
fn backlight_find_skips_zero_max_and_disabled_firmware_for_raw() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let raw = root.join("class/backlight/amdgpu_bl0");
    std::fs::create_dir_all(&raw).expect("create raw backlight");
    std::fs::write(raw.join("type"), "raw\n").expect("write raw type");
    std::fs::write(raw.join("max_brightness"), "255\n").expect("write raw max");
    std::fs::write(raw.join("actual_brightness"), "128\n").expect("write raw actual");

    let fw = root.join("class/backlight/acpi_video0");
    std::fs::create_dir_all(&fw).expect("create firmware backlight");
    std::fs::write(fw.join("type"), "firmware\n").expect("write fw type");
    std::fs::write(fw.join("max_brightness"), "0\n").expect("write zero max");
    std::fs::write(fw.join("actual_brightness"), "0\n").expect("write zero actual");

    let found = super::Backlight::find(root).expect("must fall back to working raw backlight");
    assert_eq!(found.name, "amdgpu_bl0");
    assert_eq!(found.max, 255);

    std::fs::write(fw.join("max_brightness"), "100\n").expect("write nonzero max");
    std::fs::create_dir_all(fw.join("device")).expect("create device dir");
    std::fs::write(fw.join("device/enabled"), "disabled\n").expect("write disabled");
    let found = super::Backlight::find(root).expect("must skip disabled firmware backlight");
    assert_eq!(found.name, "amdgpu_bl0");

    std::fs::write(fw.join("device/enabled"), "enabled\n").expect("write enabled");
    std::fs::remove_file(fw.join("actual_brightness")).expect("remove actual_brightness");
    let found = super::Backlight::find(root).expect("must skip unreadable firmware backlight");
    assert_eq!(found.name, "amdgpu_bl0");

    std::fs::write(fw.join("actual_brightness"), "50\n").expect("restore actual_brightness");
    let found = super::Backlight::find(root).expect("working firmware backlight preferred");
    assert_eq!(found.name, "acpi_video0");
}

#[test]
fn scan_once_clears_expired_given_up_entry_so_misses_accumulate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(&dir.path().join("bus"));
    let address = bus.address().to_owned();
    let sysfs = dir.path().join("sys");

    let mut main_loop = meridian_loop::Loop::new().expect("main loop");
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .expect("bus address")
            .build()
            .await
            .expect("connect to test bus");
        let shared = std::rc::Rc::new(super::Shared {
            outbox: meridian_loop::bus::Outbox::new(&connection),
            told: std::sync::Arc::default(),
            system: None,
            sysfs,
            backlight: None,
            value: std::cell::Cell::new(0),
            set_to: std::cell::Cell::default(),
            backlight_queue: std::rc::Rc::default(),
            set_by_hand: std::cell::Cell::default(),
            watch: std::cell::RefCell::default(),
            displays: std::cell::RefCell::default(),
            following: std::cell::RefCell::default(),
            externals: std::cell::RefCell::default(),
            plugged: std::cell::RefCell::default(),
            misses: std::cell::RefCell::default(),
            given_up: std::cell::RefCell::new(HashMap::from([(
                "DP-1".to_owned(),
                Instant::now()
                    .checked_sub(ASK_AGAIN + Duration::from_secs(1))
                    .expect("past instant"),
            )])),
            scan: std::cell::RefCell::default(),
            picture: std::cell::RefCell::default(),
            in_hdr: std::cell::RefCell::default(),
            switched: std::cell::RefCell::default(),
            streamed: std::cell::RefCell::default(),
        });

        shared.scan_once();
        assert!(
            !shared.given_up.borrow().contains_key("DP-1"),
            "scan_once must clear expired given_up entry before retrying"
        );

        let transient = std::io::Error::new(std::io::ErrorKind::InvalidData, "not ready");
        shared.missed("DP-1", &transient);
        assert_eq!(shared.misses.borrow().get("DP-1"), Some(&1));

        shared.scan_once();
        assert_eq!(
            shared.misses.borrow().get("DP-1"),
            Some(&1),
            "subsequent scan_once must not reset misses back to 0"
        );

        for _ in 1..super::PROBES {
            shared.missed("DP-1", &transient);
        }
        assert!(shared.given_up.borrow().contains_key("DP-1"));
        assert_eq!(due(&shared.given_up.borrow(), Instant::now()), [""; 0]);
        meridian_loop::quit();
    });
    main_loop.run().expect("run loop");
}

#[test]
fn backlight_watch_poll_stops_on_unreadable_errored_fd() {
    let (reader, writer) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    drop(writer);
    let poller = rustix::event::epoll::create(rustix::event::epoll::CreateFlags::CLOEXEC)
        .expect("epoll create");
    rustix::event::epoll::add(
        &poller,
        &reader,
        rustix::event::epoll::EventData::new_u64(0),
        rustix::event::epoll::EventFlags::PRI | rustix::event::epoll::EventFlags::ERR,
    )
    .expect("epoll add");
    let mut file = std::fs::File::from(std::os::fd::OwnedFd::from(reader));
    let mut contents = Vec::new();
    assert!(!super::backlight::poll_actual_file(
        &poller,
        &mut file,
        &mut contents
    ));
}
