use std::time::Duration;

use super::{
    ClockSchedule, clock_schedule, merge_detected_availability, should_probe_bus_availability,
};

#[test]
fn clock_uses_wall_clock_minutes_when_seconds_are_hidden() {
    assert_eq!(
        clock_schedule(false, 250_000_000),
        ClockSchedule::EachMinute
    );
    assert_eq!(
        clock_schedule(true, 250_000_000),
        ClockSchedule::After(Duration::from_millis(760))
    );
}

#[test]
fn detected_availability_merge_keeps_live_confirmed_flags() {
    let live = meridian_pages::Availability {
        streaming: true,
        bluetooth: true,
        wifi: false,
    };
    let detected = meridian_pages::Availability {
        streaming: false,
        bluetooth: false,
        wifi: true,
    };
    assert_eq!(
        merge_detected_availability(live, detected),
        meridian_pages::Availability::all()
    );
}

#[test]
fn local_probe_availability_skips_bus_probe_only_when_bluetooth_and_wifi_confirmed() {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let full_probe = meridian_pages::Probe {
        stream_binary: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        wireless_interface: true,
        ..meridian_pages::Probe::default()
    };
    let seeded = meridian_pages::Availability::from_probe(&full_probe);
    assert_eq!(seeded, meridian_pages::Availability::all());
    assert!(!should_probe_bus_availability(seeded, &full_probe));

    let wired_probe = meridian_pages::Probe {
        stream_unit: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        nm_unit: true,
        ..meridian_pages::Probe::default()
    };
    let wired_seeded = meridian_pages::Availability::from_probe(&wired_probe);
    assert!(should_probe_bus_availability(wired_seeded, &wired_probe));
    assert!(!should_probe_bus_availability(
        meridian_pages::Availability {
            wifi: true,
            ..wired_seeded
        },
        &wired_probe
    ));

    let mut future = pin!(meridian_pages::Availability::detect_with(wired_probe, None));
    let mut cx = Context::from_waker(Waker::noop());
    let Poll::Ready(detected) = future.as_mut().poll(&mut cx) else {
        panic!("detect_with without a bus must resolve immediately");
    };
    assert_eq!(
        merge_detected_availability(wired_seeded, detected),
        wired_seeded
    );
}
