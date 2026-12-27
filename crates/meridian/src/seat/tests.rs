use calloop::EventLoop;

use super::{Capability, Seat, keyboard::XkbConfig};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[test]
fn seat_omits_pointer_capability_until_pointer_is_present() {
    let mut seat = Seat::new(XkbConfig::default(), 25, 600).expect("seat");
    assert!(
        !seat.capabilities().contains(Capability::Pointer),
        "pointer capability must be absent without an attached pointer source"
    );
    assert!(seat.capabilities().contains(Capability::Keyboard));

    seat.set_pointer(true);
    assert!(seat.capabilities().contains(Capability::Pointer));
    seat.set_pointer(false);
    assert!(!seat.capabilities().contains(Capability::Pointer));
}

#[test]
fn pointer_count_toggles_seat_capability_on_zero_boundary() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    assert_eq!(state.pointers, 1);
    assert!(state.seat.has_pointer);

    state.add_pointer();
    assert_eq!(state.pointers, 2);
    assert!(state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointers, 1);
    assert!(state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointers, 0);
    assert!(!state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointers, 0);
    assert!(!state.seat.has_pointer);

    state.add_pointer();
    assert_eq!(state.pointers, 1);
    assert!(state.seat.has_pointer);
}
