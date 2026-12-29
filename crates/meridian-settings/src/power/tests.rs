use std::fs;

use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;

struct PowerHarness {
    page: Power,
    ui: Ui,
    ignore_results: bool,
}

impl App for PowerHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Show(ref name) = message {
            self.page.showing(name == "power");
            return;
        }
        if self.ignore_results
            && matches!(
                message,
                Shown::Power(Message::ModeResult { .. } | Message::LimitResult { .. })
            )
        {
            return;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

fn held_at_its_limit() -> Charge {
    Charge {
        percentage: 81.0,
        state: 2,
        to_empty: 7_948_800,
        to_full: 0,
        energy_rate: 0.0,
    }
}

#[test]
fn the_time_left_is_told_while_the_computer_runs_on_the_battery() {
    assert_eq!(
        describe_charge(&held_at_its_limit(), true),
        "81% · Discharging · 2208 h left"
    );
    assert_eq!(describe_time(5_400), "1 h 30 min");
}

#[test]
fn no_time_left_is_told_while_plugged_in() {
    assert_eq!(
        describe_charge(&held_at_its_limit(), false),
        "81% · Discharging"
    );
}

struct FakeProfiles {
    active: String,
    reject: bool,
}

#[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl FakeProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.active.clone()
    }

    #[zbus(property)]
    fn set_active_profile(&mut self, profile: String) -> zbus::fdo::Result<()> {
        if self.reject {
            return Err(zbus::fdo::Error::AccessDenied("denied".to_owned()));
        }
        self.active = profile;
        Ok(())
    }
}

struct FakeBattery {
    limit_enabled: bool,
    reject: bool,
    history: Vec<(u32, f64, u32)>,
    history_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[zbus::interface(name = "org.freedesktop.UPower.Device")]
impl FakeBattery {
    #[zbus(property)]
    fn charge_threshold_enabled(&self) -> bool {
        self.limit_enabled
    }

    fn enable_charge_threshold(&mut self, enabled: bool) -> zbus::fdo::Result<()> {
        if self.reject {
            return Err(zbus::fdo::Error::AccessDenied("polkit canceled".to_owned()));
        }
        self.limit_enabled = enabled;
        Ok(())
    }

    fn get_history(
        &self,
        kind: &str,
        timespan: u32,
        resolution: u32,
    ) -> zbus::fdo::Result<Vec<(u32, f64, u32)>> {
        if kind != "charge" || timespan == 0 || resolution == 0 {
            return Err(zbus::fdo::Error::InvalidArgs(
                "invalid history query".to_owned(),
            ));
        }
        self.history_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.history.clone())
    }
}

fn fake_power_bus(
    device_path: &str,
    active: &str,
    limit_enabled: bool,
) -> (
    tempfile::TempDir,
    meridian_testing::Bus,
    zbus::Connection,
    zbus::Connection,
) {
    let (dir, bus, server, client, _) =
        fake_power_bus_with_history(device_path, active, limit_enabled, Vec::new());
    (dir, bus, server, client)
}

fn fake_power_bus_with_history(
    device_path: &str,
    active: &str,
    limit_enabled: bool,
    history: Vec<(u32, f64, u32)>,
) -> (
    tempfile::TempDir,
    meridian_testing::Bus,
    zbus::Connection,
    zbus::Connection,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let (server, client) = zbus::block_on(async {
        let server = zbus::connection::Builder::address(bus.address())
            .serve_at(
                PROFILES_PATH,
                FakeProfiles {
                    active: active.to_owned(),
                    reject: true,
                },
            )
            .serve_at(
                device_path,
                FakeBattery {
                    limit_enabled,
                    reject: true,
                    history,
                    history_calls: std::sync::Arc::clone(&calls),
                },
            )
            .name(PROFILES)
            .name(UPOWER)
            .build()
            .await
            .expect("server connection");
        let client = zbus::connection::Builder::address(bus.address())
            .build()
            .await
            .expect("client connection");
        (server, client)
    });
    (dir, bus, server, client, calls)
}

#[test]
fn failed_set_mode_reverts_optimistic_active_mode() {
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Modes {
        offered: vec![
            "performance".to_owned(),
            "balanced".to_owned(),
            "power-saver".to_owned(),
        ],
        active: Some("balanced".to_owned()),
    }));
    app.send(Shown::Power(Message::SetMode("invalid-test-mode")));
    app.run_until("active power mode reverted", |driver| {
        driver.with(|harness| harness.page.active.as_deref() == Some("balanced"))
    });
}

#[test]
fn failed_limit_charging_reverts_optimistic_switch() {
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Device(
        "/org/freedesktop/UPower/devices/battery_TEST_NONEXISTENT".to_owned(),
        Health {
            capacity: 95.0,
            cycles: 10,
            energy_rate: 0.0,
            limit: Some((false, 75, 80)),
        },
    )));
    app.send(Shown::Power(Message::LimitCharging(true)));
    app.run_until("charge limit reverted", |driver| {
        driver.with(|harness| {
            harness
                .page
                .device
                .as_ref()
                .and_then(|(_, health)| health.limit)
                .is_some_and(|(on, ..)| !on)
        })
    });
}

#[test]
fn rejected_dbus_calls_requery_actual_daemon_state() {
    let device_path = "/org/freedesktop/UPower/devices/battery_BAT0";
    let (dir, bus, server, client) = fake_power_bus(device_path, "power-saver", false);
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Modes {
        offered: vec![
            "performance".to_owned(),
            "balanced".to_owned(),
            "power-saver".to_owned(),
        ],
        active: Some("balanced".to_owned()),
    }));
    app.send(Shown::Power(Message::SetMode("performance")));
    app.run_until("active mode synced from daemon", |driver| {
        driver.with(|harness| harness.page.active.as_deref() == Some("power-saver"))
    });

    app.send(Shown::Power(Message::Device(
        device_path.to_owned(),
        Health {
            capacity: 98.0,
            cycles: 12,
            energy_rate: 0.0,
            limit: Some((false, 75, 80)),
        },
    )));
    app.send(Shown::Power(Message::LimitCharging(true)));
    app.run_until("charge limit synced from daemon", |driver| {
        driver.with(|harness| {
            harness
                .page
                .device
                .as_ref()
                .and_then(|(_, health)| health.limit)
                .is_some_and(|(on, ..)| !on)
        })
    });
    drop((server, bus, dir));
}

#[test]
fn stale_mode_failure_does_not_overwrite_newer_choice() {
    let (dir, bus, server, client) = fake_power_bus(
        "/org/freedesktop/UPower/devices/battery_BAT0",
        "balanced",
        false,
    );
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: true,
    });
    app.send(Shown::Power(Message::Modes {
        offered: vec![
            "performance".to_owned(),
            "balanced".to_owned(),
            "power-saver".to_owned(),
        ],
        active: Some("balanced".to_owned()),
    }));
    app.send(Shown::Power(Message::SetMode("performance")));
    let first = app.with(|harness| harness.page.mode_request);
    app.send(Shown::Power(Message::SetMode("power-saver")));
    let second = app.with(|harness| harness.page.mode_request);

    let ui = Ui::default();
    let stale = Shown::Power(Message::ModeResult {
        request: first,
        outcome: ModeOutcome::Reverted(Some("balanced".to_owned())),
        dismissed: false,
    });
    let latest = Shown::Power(Message::ModeResult {
        request: second,
        outcome: ModeOutcome::Reverted(None),
        dismissed: false,
    });
    app.with(|harness| assert_eq!(harness.page.active.as_deref(), Some("power-saver")));
    // Deliver out-of-order results directly so the background fake bus cannot race.
    let mut page = app.with(|harness| harness.page.clone());
    page.update(&ui, &stale);
    assert_eq!(page.active.as_deref(), Some("power-saver"));
    page.update(&ui, &latest);
    assert_eq!(page.active.as_deref(), Some("balanced"));
    drop((server, bus, dir));
}

#[test]
fn stale_limit_failure_does_not_overwrite_newer_choice() {
    let (dir, bus, server, client) = fake_power_bus(
        "/org/freedesktop/UPower/devices/battery_BAT0",
        "balanced",
        false,
    );
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: true,
    });
    app.send(Shown::Power(Message::Device(
        "/org/freedesktop/UPower/devices/battery_BAT0".to_owned(),
        Health {
            capacity: 95.0,
            cycles: 10,
            energy_rate: 0.0,
            limit: Some((false, 75, 80)),
        },
    )));
    app.send(Shown::Power(Message::LimitCharging(true)));
    let first = app.with(|harness| harness.page.limit_request);
    app.send(Shown::Power(Message::LimitCharging(false)));
    let second = app.with(|harness| harness.page.limit_request);

    let ui = Ui::default();
    let mut page = app.with(|harness| harness.page.clone());
    page.update(
        &ui,
        &Shown::Power(Message::LimitResult {
            request: first,
            outcome: LimitOutcome::Reverted(Some(true)),
            dismissed: false,
        }),
    );
    assert_eq!(
        page.device.as_ref().and_then(|(_, health)| health.limit),
        Some((false, 75, 80))
    );
    page.update(
        &ui,
        &Shown::Power(Message::LimitResult {
            request: second,
            outcome: LimitOutcome::Applied(false),
            dismissed: false,
        }),
    );
    assert_eq!(page.confirmed_limit, Some(false));
    page.update(
        &ui,
        &Shown::Power(Message::LimitResult {
            request: second,
            outcome: LimitOutcome::Reverted(Some(true)),
            dismissed: false,
        }),
    );
    assert_eq!(
        page.device.as_ref().and_then(|(_, health)| health.limit),
        Some((true, 75, 80))
    );
    drop((server, bus, dir));
}

#[test]
fn sw_lid_capability_matches_bit_zero_of_lowest_word() {
    assert!(has_sw_lid_capability("1\n"));
    assert!(has_sw_lid_capability("3"));
    assert!(has_sw_lid_capability("10 1"));
    assert!(!has_sw_lid_capability("0"));
    assert!(!has_sw_lid_capability("2"));
    assert!(!has_sw_lid_capability("10 0"));
    assert!(!has_sw_lid_capability(""));
    assert!(!has_sw_lid_capability("not-hex"));
}

#[test]
fn sysfs_lid_scanner_checks_event_devices() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tablet_mode = dir.path().join("event2/device/capabilities");
    fs::create_dir_all(&tablet_mode).expect("tablet mode dir");
    fs::write(tablet_mode.join("sw"), "2\n").expect("write tablet mode");
    assert!(!sysfs_has_lid_switch_in(dir.path()));

    let lid = dir.path().join("event3/device/capabilities");
    fs::create_dir_all(&lid).expect("lid dir");
    fs::write(lid.join("sw"), "1\n").expect("write lid");
    assert!(sysfs_has_lid_switch_in(dir.path()));
}

struct DevicePowerHarness {
    page: Power,
    ui: Ui,
    handheld: bool,
    subpage: Option<String>,
}

impl App for DevicePowerHarness {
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
                .subpage_for(self.handheld, id)
                .map_or_else(|| self.page.view_for(self.handheld), |sub| sub.content),
            None => self.page.view_for(self.handheld),
        };
        Body::page(ToolkitPage::new(content))
    }
}

#[test]
fn automatic_suspend_section_is_hidden_on_handhelds_and_shown_on_desktop() {
    let mut desktop = AppDriver::new(|sender| DevicePowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        handheld: false,
        subpage: Some(SUBPAGE_SCREEN_SLEEP.to_owned()),
    });
    assert!(desktop.shows(&tr!("automatic-suspend")));
    assert!(desktop.shows(&tr!("plugged-in")));
    desktop.send(Shown::PushSubpage(SUBPAGE_BUTTONS_LID.to_owned()));
    assert!(desktop.shows(&tr!("power-button")));
    assert!(!desktop.shows(&tr!("double-tap-to-wake")));

    let mut handheld = AppDriver::new(|sender| DevicePowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        handheld: true,
        subpage: Some(SUBPAGE_SCREEN_SLEEP.to_owned()),
    });
    assert!(!handheld.shows(&tr!("automatic-suspend")));
    assert!(!handheld.shows(&tr!("plugged-in")));
    handheld.send(Shown::PushSubpage(SUBPAGE_BUTTONS_LID.to_owned()));
    assert!(!handheld.shows(&tr!("power-button")));
    assert!(handheld.shows(&tr!("double-tap-to-wake")));
}

#[test]
fn lid_and_cover_rows_follow_device_kind_and_switch_presence() {
    let lid_label = tr!("lid-close");
    let cover_label = tr!("sleep-on-cover-close");
    let power_button = tr!("power-button");
    let double_tap = tr!("double-tap-to-wake");

    let mut laptop = AppDriver::new(|sender| DevicePowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        handheld: false,
        subpage: Some(SUBPAGE_BUTTONS_LID.to_owned()),
    });
    assert!(laptop.shows(&power_button));
    assert!(!laptop.shows(&lid_label));
    assert!(!laptop.shows(&cover_label));

    laptop.send(Shown::Power(Message::LidSwitch(true)));
    assert!(laptop.shows(&lid_label));
    assert!(!laptop.shows(&cover_label));

    let mut tablet = AppDriver::new(|sender| DevicePowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        handheld: true,
        subpage: Some(SUBPAGE_BUTTONS_LID.to_owned()),
    });
    assert!(tablet.shows(&double_tap));
    assert!(!tablet.shows(&lid_label));
    assert!(!tablet.shows(&cover_label));

    tablet.send(Shown::Power(Message::LidSwitch(true)));
    assert!(tablet.shows(&cover_label));
    assert!(!tablet.shows(&lid_label));
}

#[test]
fn energy_rate_formatting_guards_bounds_and_charging_sign() {
    assert_eq!(describe_energy_rate(4.24, 2).as_deref(), Some("4.2 W"));
    assert_eq!(describe_energy_rate(18.5, 1).as_deref(), Some("+18.5 W"));
    assert_eq!(describe_energy_rate(0.0, 2), None);
    assert_eq!(describe_energy_rate(0.05, 2), None);
    assert_eq!(describe_energy_rate(-1.2, 2), None);
    assert_eq!(describe_energy_rate(f64::NAN, 1), None);
    assert_eq!(describe_energy_rate(f64::INFINITY, 2), None);
}

#[test]
fn history_fetches_lazily_while_showing_and_ignores_stale_replies() {
    let device_path = "/org/freedesktop/UPower/devices/battery_BAT0";
    let now = u32::try_from(graph::now_unix()).unwrap_or(1_000_000);
    let samples = vec![(now - 3_600, 62.0, 2), (now - 1_800, 74.0, 1)];
    let (dir, bus, server, client, calls) =
        fake_power_bus_with_history(device_path, "balanced", false, samples);

    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Device(
        device_path.to_owned(),
        Health {
            capacity: 95.0,
            cycles: 10,
            energy_rate: 6.4,
            limit: None,
        },
    )));
    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 74.0,
        state: 1,
        to_empty: 0,
        to_full: 1_800,
        energy_rate: 18.5,
    }))));
    // Page is not active yet: no GetHistory D-Bus query is issued.
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    app.send(Shown::Show("power".to_owned()));
    app.run_until("history loaded while showing", |driver| {
        driver.with(|harness| harness.page.history.has_data())
    });
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(app.shows("Battery History"));
    assert!(app.shows("+18.5 W"));
    assert!(!app.shows("Not enough history yet"));

    let previous_request = app.with(|harness| harness.page.history_request);
    app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
    app.run_until("week range loaded", |driver| {
        driver.with(|harness| {
            harness.page.history_range == HistoryRange::Week && harness.page.history_loaded
        })
    });
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

    // Stale reply from an older request must not overwrite active history.
    let stale_empty = History::empty(HistoryRange::Week, u64::from(now));
    app.send(Shown::Power(Message::HistoryLoaded {
        request: previous_request,
        range: HistoryRange::Week,
        history: stale_empty,
    }));
    assert!(app.with(|harness| harness.page.history.has_data()));

    // Switching away stops further fetches on battery updates.
    app.send(Shown::Show("other".to_owned()));
    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 75.0,
        state: 1,
        to_empty: 0,
        to_full: 1_700,
        energy_rate: 18.5,
    }))));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    drop((server, bus, dir));
}

#[test]
fn battery_graph_renders_empty_state_with_battery_and_hides_without_battery() {
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    // Desktop without a battery hides the history section cleanly.
    assert!(!app.shows("Battery History"));
    assert!(!app.shows("Power Rate"));

    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 55.0,
        state: 2,
        to_empty: 7_200,
        to_full: 0,
        energy_rate: 0.0,
    }))));
    assert!(app.shows("Battery History"));
    assert!(app.shows("24 Hours"));
    assert!(app.shows("7 Days"));
    assert!(app.shows("Not enough history yet"));
    assert!(!app.shows("Power Rate"));

    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 54.0,
        state: 2,
        to_empty: 7_100,
        to_full: 0,
        energy_rate: 4.2,
    }))));
    assert!(app.shows("Power Rate"));
    assert!(app.shows("4.2 W"));
    assert!(app.shows("Now"));

    // Switching to 7 Days without a physical device updates the x-axis immediately.
    app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
    assert!(app.shows("Today"));
    assert!(!app.shows("Now"));
}

#[test]
fn failed_history_fetch_clears_stale_range_data() {
    let now = graph::now_unix();
    let day_history = graph::sanitize(
        vec![
            (u32::try_from(now - 3_600).unwrap_or(100), 65.0, 2),
            (u32::try_from(now - 1_800).unwrap_or(200), 75.0, 1),
        ],
        HistoryRange::Day,
        now,
        None,
    );
    let mut app = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Show("power".to_owned()));
    app.send(Shown::Power(Message::Device(
        "/org/freedesktop/UPower/devices/battery_TEST_NONEXISTENT".to_owned(),
        Health {
            capacity: 95.0,
            cycles: 10,
            energy_rate: 0.0,
            limit: None,
        },
    )));
    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 75.0,
        state: 1,
        to_empty: 0,
        to_full: 1_800,
        energy_rate: 0.0,
    }))));
    let request = app.with(|harness| harness.page.history_request);
    app.send(Shown::Power(Message::HistoryLoaded {
        request,
        range: HistoryRange::Day,
        history: day_history,
    }));
    assert!(app.with(|harness| harness.page.history.has_data()));

    // Switching to 7 Days against a nonexistent device resolves to empty week history.
    app.send(Shown::Power(Message::HistoryRange(HistoryRange::Week)));
    app.run_until("failed week fetch resolves to empty history", |driver| {
        driver.with(|harness| {
            harness.page.history_range == HistoryRange::Week && harness.page.history_loaded
        })
    });
    assert!(!app.with(|harness| harness.page.history.has_data()));
    assert!(app.shows("Not enough history yet"));
    assert!(app.shows("Today"));
}

#[test]
fn graph_pointer_skips_redraw_when_hovered_sample_is_unchanged() {
    let now = 100_000;
    let history = graph::sanitize(
        vec![(13_600, 20.0, 2), (56_800, 60.0, 1), (100_000, 95.0, 2)],
        HistoryRange::Day,
        now,
        None,
    );
    let driver = AppDriver::new(|sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    let ui = Ui::default();
    let mut page = Power::new(&driver.sender(), None);
    page.history = history;

    let rect = Placed {
        x: 100.0,
        y: 20.0,
        width: 400.0,
        height: 140.0,
    };
    assert!(page.update_changed(&ui, &Shown::Power(Message::GraphPlaced(rect))));
    assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPlaced(rect))));

    // Outside the plot area while already None triggers no rebuild.
    assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
    assert!(!page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((50.0, 80.0))))
    ));
    assert!(!page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((300.0, 5.0))))
    ));

    // Entering the middle sample bucket triggers one rebuild; jitter inside it does not.
    assert!(page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((300.0, 80.0))))
    ));
    assert!(!page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((305.0, 92.0))))
    ));

    // Crossing into the newest sample bucket triggers a rebuild; jitter inside it does not.
    assert!(page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((490.0, 80.0))))
    ));
    assert!(!page.update_changed(
        &ui,
        &Shown::Power(Message::GraphPointer(Some((495.0, 82.0))))
    ));

    // Leaving the plot clears the hovered sample once; repeated None does not rebuild.
    assert!(page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
    assert!(!page.update_changed(&ui, &Shown::Power(Message::GraphPointer(None))));
}

#[test]
fn power_omits_daemon_backed_controls_when_ppd_and_upower_are_absent() {
    let mut app = AppDriver::with_size(800.0, 900.0, |sender| PowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        ignore_results: false,
    });
    assert!(!app.shows("Power Mode"));
    assert!(!app.shows("Battery"));
    assert!(!app.shows("Power Saver When Low"));
    assert!(app.shows("Screen & Sleep"));
    assert!(app.shows("Power Buttons & Lid"));

    // Battery without power-profiles-daemon shows low-battery thresholds without power saver.
    app.send(Shown::Power(Message::Battery(Some(Charge {
        percentage: 60.0,
        state: 2,
        to_empty: 3600,
        to_full: 0,
        energy_rate: 0.0,
    }))));
    assert!(app.shows("Low At"));
    assert!(app.shows("Critical At"));
    assert!(!app.shows("Power Saver When Low"));

    // Adding power-saver profile restores the Power Saver When Low control.
    app.send(Shown::Power(Message::Modes {
        offered: vec!["power-saver".to_owned(), "balanced".to_owned()],
        active: Some("balanced".to_owned()),
    }));
    assert!(app.shows("Power Mode"));
    assert!(app.shows("Power Saver When Low"));
}

#[test]
fn atomic_snapshot_populates_power_mode_battery_health_history_and_lid_together() {
    let now = graph::now_unix();
    let history = graph::sanitize(
        vec![
            (u32::try_from(now - 3_600).unwrap_or(100), 70.0, 2),
            (u32::try_from(now - 1_800).unwrap_or(200), 82.0, 1),
        ],
        HistoryRange::Day,
        now,
        Some((82.0, 1)),
    );
    let mut app = AppDriver::with_size(800.0, 1200.0, |sender| DevicePowerHarness {
        page: Power::new(&sender, None),
        ui: Ui::default(),
        handheld: false,
        subpage: None,
    });
    assert!(app.with(|harness| !harness.page.loaded));

    app.send(Shown::Power(Message::Snapshot(Rc::new(Snapshot {
        offered: vec!["power-saver".to_owned(), "balanced".to_owned()],
        active: Some("balanced".to_owned()),
        battery: Some(Charge {
            percentage: 82.0,
            state: 1,
            to_empty: 0,
            to_full: 1_800,
            energy_rate: 15.0,
        }),
        on_battery: false,
        device: Some((
            "/org/freedesktop/UPower/devices/battery_BAT0".to_owned(),
            Health {
                capacity: 97.0,
                cycles: 42,
                energy_rate: 15.0,
                limit: Some((true, 75, 80)),
            },
        )),
        history: Some(history),
        has_lid: true,
        profiles_watched: true,
        upower_watched: true,
    }))));

    assert!(app.with(|harness| harness.page.loaded && harness.page.history_loaded));
    assert!(app.shows("Power Mode"));
    assert!(app.shows("Battery"));
    assert!(app.shows("Battery History"));
    assert!(app.shows("+15.0 W"));
    assert!(app.shows("Limit Charging"));
    app.send(Shown::PushSubpage(SUBPAGE_BUTTONS_LID.to_owned()));
    assert!(app.shows(&tr!("lid-close")));
}

const PARTIAL_PROFILES_XML: &str = r#"<node><interface name="org.freedesktop.UPower.PowerProfiles">
  <property name="ActiveProfile" type="s" access="readwrite"/>
  <property name="Profiles" type="aa{sv}" access="read"/>
</interface></node>"#;
const PARTIAL_DISPLAY_XML: &str = r#"<node><interface name="org.freedesktop.UPower.Device">
  <property name="IsPresent" type="b" access="read"/>
  <property name="Percentage" type="d" access="read"/>
  <property name="State" type="u" access="read"/>
  <property name="TimeToEmpty" type="x" access="read"/>
  <property name="TimeToFull" type="x" access="read"/>
</interface></node>"#;
const PARTIAL_UPOWER_XML: &str = r#"<node><interface name="org.freedesktop.UPower">
  <method name="EnumerateDevices"><arg type="ao" direction="out"/></method>
  <property name="OnBattery" type="b" access="read"/>
</interface></node>"#;
const PARTIAL_CELL_XML: &str = r#"<node><interface name="org.freedesktop.UPower.Device">
  <method name="GetHistory">
    <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="u" direction="in"/>
    <arg type="a(udu)" direction="out"/>
  </method>
  <property name="Type" type="u" access="read"/>
  <property name="PowerSupply" type="b" access="read"/>
  <property name="Capacity" type="d" access="read"/>
  <property name="ChargeCycles" type="i" access="read"/>
  <property name="ChargeThresholdSupported" type="b" access="read"/>
  <property name="ChargeThresholdEnabled" type="b" access="read"/>
  <property name="ChargeStartThreshold" type="u" access="read"/>
  <property name="ChargeEndThreshold" type="u" access="read"/>
</interface></node>"#;

fn start_partial_profiles(address: &str) -> meridian_testing::Service {
    use std::collections::HashMap;
    use zbus::Variant;

    let profiles = ["power-saver", "balanced", "performance"]
        .iter()
        .map(|profile| HashMap::from([("Profile", Variant::from(*profile))]))
        .collect::<Vec<_>>();
    meridian_testing::Service::builder(PROFILES)
        .properties(
            PROFILES_PATH,
            PARTIAL_PROFILES_XML,
            [
                ("ActiveProfile", meridian_testing::value("balanced")),
                ("Profiles", meridian_testing::value(profiles)),
            ],
        )
        .start(address)
}

fn start_partial_upower(address: &str) -> meridian_testing::Service {
    use meridian_services::upower::PATH as UPOWER_PATH;
    use meridian_testing::{Reply, Service, value};
    use zbus::OwnedObjectPath;

    let cell = "/org/freedesktop/UPower/devices/battery_BAT0";
    Service::builder(UPOWER)
        .properties(
            "/org/freedesktop/UPower/devices/DisplayDevice",
            PARTIAL_DISPLAY_XML,
            [
                ("IsPresent", value(true)),
                ("Percentage", value(77.0_f64)),
                ("State", value(2_u32)),
                ("TimeToEmpty", value(12_000_i64)),
                ("TimeToFull", value(0_i64)),
            ],
        )
        .object_with_properties(
            UPOWER_PATH,
            PARTIAL_UPOWER_XML,
            [("OnBattery", value(true))],
            move |_, _| {
                let paths = vec![OwnedObjectPath::try_from(cell).expect("cell path")];
                Ok(Reply::with((paths,)))
            },
        )
        .object_with_properties(
            cell,
            PARTIAL_CELL_XML,
            [
                ("Type", value(2_u32)),
                ("PowerSupply", value(true)),
                ("Capacity", value(96.0_f64)),
                ("ChargeCycles", value(145_i32)),
                ("ChargeThresholdSupported", value(true)),
                ("ChargeThresholdEnabled", value(false)),
                ("ChargeStartThreshold", value(75_u32)),
                ("ChargeEndThreshold", value(80_u32)),
            ],
            |_, _| Ok(Reply::with((Vec::<(u32, f64, u32)>::new(),))),
        )
        .start(address)
}

fn preload_partial_power(address: &str) -> (zbus::Connection, Snapshot) {
    let client = zbus::block_on(zbus::connection::Builder::address(address).build())
        .expect("client connection");
    let (snapshot, _streams) =
        zbus::block_on(bus::read_initial_snapshot(&client, true, Some(false)))
            .expect("partial preload snapshot");
    (client, snapshot)
}

#[test]
fn partial_ownership_upower_only_still_loads_power_mode_on_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let test_bus = meridian_testing::Bus::start(dir.path());
    let upower = start_partial_upower(test_bus.address());
    let (client, snapshot) = preload_partial_power(test_bus.address());
    assert!(snapshot.upower_watched && !snapshot.profiles_watched);
    assert!(snapshot.battery.is_some() && snapshot.offered.is_empty());

    let profiles = start_partial_profiles(test_bus.address());
    let mut app = AppDriver::with_size(800.0, 1200.0, |sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Snapshot(Rc::new(snapshot))));
    assert!(app.shows("Battery"));
    app.run_until("unwatched profiles loaded on open", |driver| {
        driver.shows("Power Mode") && driver.shows("Balanced")
    });
    drop((profiles, upower, test_bus, dir));
}

#[test]
fn partial_ownership_profiles_only_still_loads_battery_on_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let test_bus = meridian_testing::Bus::start(dir.path());
    let profiles = start_partial_profiles(test_bus.address());
    let (client, snapshot) = preload_partial_power(test_bus.address());
    assert!(snapshot.profiles_watched && !snapshot.upower_watched);
    assert!(!snapshot.offered.is_empty() && snapshot.battery.is_none());

    let upower = start_partial_upower(test_bus.address());
    let mut app = AppDriver::with_size(800.0, 1200.0, |sender| PowerHarness {
        page: Power::new(&sender, Some(client)),
        ui: Ui::default(),
        ignore_results: false,
    });
    app.send(Shown::Power(Message::Snapshot(Rc::new(snapshot))));
    assert!(app.shows("Power Mode"));
    app.run_until("unwatched upower loaded on open", |driver| {
        driver.shows("Battery") && driver.shows("Limit Charging")
    });
    assert!(app.with(|h| {
        h.page
            .battery
            .as_ref()
            .is_some_and(|charge| (charge.percentage - 77.0).abs() < f64::EPSILON)
    }));
    drop((upower, profiles, test_bus, dir));
}

#[test]
fn failed_mode_and_limit_emit_toast_unless_dismissed() {
    use std::{cell::RefCell, rc::Rc};

    struct ToastCapture {
        toasts: Rc<RefCell<Vec<String>>>,
    }
    impl App for ToastCapture {
        type Message = Shown;
        fn update(&mut self, message: Self::Message) {
            if let Shown::Toast(text) = message {
                self.toasts.borrow_mut().push(text);
            }
        }
        fn body(&self, _: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(meridian_toolkit::empty()))
        }
    }

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&toasts);
    let mut app = AppDriver::new(move |_| ToastCapture { toasts: captured });
    let mut page = Power::new(&app.sender(), None);
    let ui = Ui::default();

    page.update(
        &ui,
        &Shown::Power(Message::ModeResult {
            request: page.mode_request,
            outcome: ModeOutcome::Reverted(None),
            dismissed: true,
        }),
    );
    page.update(
        &ui,
        &Shown::Power(Message::LimitResult {
            request: page.limit_request,
            outcome: LimitOutcome::Reverted(None),
            dismissed: true,
        }),
    );
    app.settle();
    assert_eq!(toasts.borrow().len(), 0);

    page.update(
        &ui,
        &Shown::Power(Message::ModeResult {
            request: page.mode_request,
            outcome: ModeOutcome::Reverted(None),
            dismissed: false,
        }),
    );
    page.update(
        &ui,
        &Shown::Power(Message::LimitResult {
            request: page.limit_request,
            outcome: LimitOutcome::Reverted(None),
            dismissed: false,
        }),
    );
    app.settle();
    assert_eq!(toasts.borrow().len(), 2);
}
