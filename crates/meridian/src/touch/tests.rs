use calloop::EventLoop;

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    grabs::{FingerGrab, MoveGrab},
    window::WindowId,
};

#[test]
fn pointer_finger_is_blocked_while_touch_holds_window() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");

    assert!(matches!(state.pointer_finger(), Finger::Pointer));

    state.hold_window_by_finger(
        1,
        FingerGrab::Move(MoveGrab {
            start: (200.0, 100.0).into(),
            window: WindowId(1),
            origin: (150, 80).into(),
            unfill: false,
            by_touch: true,
        }),
    );
    assert!(matches!(state.pointer_finger(), Finger::Nothing));

    state.touch_up_of(1, InputTime::from_millis(10));
    assert!(matches!(state.pointer_finger(), Finger::Pointer));
}

#[test]
fn single_slot_cancel_preserves_other_slots_in_finger_places() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let now = InputTime::now();

    state.touch_down(1, (100.0, 100.0).into(), now);
    state.touch_down(2, (200.0, 100.0).into(), now);
    state.touch_frame();
    assert!(state.touch_gesture_pending());

    state.touch_cancelled(1);
    assert!(!state.touch.finger_places.contains_key(&1));
    assert!(state.touch.finger_places.contains_key(&2));
    assert!(state.touch_gesture_pending());

    state.touch_down(3, (300.0, 100.0).into(), now);
    state.touch_down(4, (400.0, 100.0).into(), now);
    state.touch_frame();
    assert!(matches!(
        state.touch.touch_gesture,
        Some(crate::touch_gestures::TouchGesture::Fingers(_))
    ));

    state.touch_cancelled(2);
    assert!(!state.touch.finger_places.contains_key(&2));
    assert!(state.touch.finger_places.contains_key(&3));
    assert!(state.touch.finger_places.contains_key(&4));
    assert!(matches!(
        state.touch.touch_gesture,
        Some(crate::touch_gestures::TouchGesture::Spent)
    ));

    state.touch_up(3, now);
    state.touch_up(4, now);
    state.touch_frame();
    assert!(state.touch.finger_places.is_empty());
    assert!(state.touch.touch_gesture.is_none());
}

fn headless_state() -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

#[test]
fn flush_touch_frame_preserves_motion_before_up_and_handles_slot_reuse() {
    let (_event_loop, mut state) = headless_state();
    let now = InputTime::now();

    // Final motion on a lifting slot must apply before the lift ends the gesture.
    state.touch_down(1, (200.0, 200.0).into(), now);
    state.touch_down(2, (260.0, 200.0).into(), now);
    state.touch_down(3, (320.0, 200.0).into(), now);
    state.touch_frame();
    let later = InputTime::from_micros(now.micros() + 20_000);
    state.touch_moved(1, (200.0, 20.0).into(), later);
    state.touch_moved(2, (260.0, 20.0).into(), later);
    state.touch_moved(3, (320.0, 20.0).into(), later);
    state.touch_up(3, later);
    state.touch_frame();
    assert!(
        state.overview_active(),
        "same-frame motion before up was dropped"
    );
    state.touch_up(1, later);
    state.touch_up(2, later);
    state.touch_frame();

    // Up -> Down -> Up on the same slot in one frame must not leave the slot stuck.
    state.touch_down(1, (100.0, 100.0).into(), later);
    state.touch_frame();
    state.touch_up(1, later);
    state.touch_down(1, (120.0, 120.0).into(), later);
    state.touch_up(1, later);
    state.touch_frame();
    assert!(state.touch.finger_places.is_empty());
    assert!(state.touch.touch_gesture.is_none());
}

#[test]
fn mid_frame_cancel_keeps_new_fingers_out_of_spent_and_unframed_cancel_retains_peers() {
    let (_event_loop, mut state) = headless_state();
    let now = InputTime::now();

    // Unframed cancel removes only its own slot while leaving sibling slots queued.
    state.touch_down(1, (100.0, 100.0).into(), now);
    state.touch_down(2, (200.0, 100.0).into(), now);
    state.touch_cancelled(1);
    assert_eq!(state.touch.pending_touch_frame.len(), 1);
    assert_eq!(state.touch.pending_touch_frame[0].id(), 2);
    state.touch_frame();
    assert!(!state.touch.finger_places.contains_key(&1));
    assert!(state.touch.finger_places.contains_key(&2));

    // Cancelling an already-down slot mid-frame must not combine with new Downs into Spent.
    state.touch_down(3, (300.0, 100.0).into(), now);
    state.touch_down(4, (400.0, 100.0).into(), now);
    state.touch_cancelled(2);
    assert!(!state.touch.finger_places.contains_key(&2));
    assert!(state.touch.finger_places.contains_key(&3));
    assert!(state.touch.finger_places.contains_key(&4));
    assert!(
        state.touch_gesture_pending(),
        "new fingers swallowed into {:?}",
        state.touch.touch_gesture
    );
    assert!(state.touch.pending_touch_frame.is_empty());
}

#[test]
fn single_finger_edge_gesture_transitions_to_spent_when_extra_fingers_remain() {
    let (_event_loop, mut state) = headless_state();
    state.shell.desktop.behaviour.bottom_edge_gestures = true;
    let now = InputTime::now();

    // End via lift while an extra swallowed finger stays down.
    state.touch_down(1, (400.0, 595.0).into(), now);
    state.touch_frame();
    state.touch_moved(1, (400.0, 560.0).into(), now);
    state.touch_frame();
    state.touch_down(2, (200.0, 300.0).into(), now);
    state.touch_frame();
    state.touch_up(1, now);
    state.touch_frame();
    assert!(matches!(
        state.touch.touch_gesture,
        Some(crate::touch_gestures::TouchGesture::Spent)
    ));
    state.touch_up(2, now);
    state.touch_frame();
    assert!(state.touch.touch_gesture.is_none());

    // End via cancel while an extra swallowed finger stays down.
    state.touch_down(1, (400.0, 595.0).into(), now);
    state.touch_frame();
    state.touch_moved(1, (400.0, 560.0).into(), now);
    state.touch_frame();
    state.touch_down(2, (200.0, 300.0).into(), now);
    state.touch_frame();
    state.touch_cancelled(1);
    assert!(matches!(
        state.touch.touch_gesture,
        Some(crate::touch_gestures::TouchGesture::Spent)
    ));
    state.touch_up(2, now);
    state.touch_frame();
    assert!(state.touch.touch_gesture.is_none());
}

#[test]
fn batch_cancel_drops_queued_sibling_slots_before_flushing() {
    let (_event_loop, mut state) = headless_state();
    let now = InputTime::now();

    state.touch_down(1, (100.0, 100.0).into(), now);
    state.touch_frame();
    assert!(state.touch.finger_places.contains_key(&1));

    state.touch_down(2, (200.0, 100.0).into(), now);
    state.touch_down(3, (300.0, 100.0).into(), now);
    state.touch_down(4, (400.0, 100.0).into(), now);
    state.touch_cancelled_many(&[1, 2, 3]);

    assert!(!state.touch.finger_places.contains_key(&1));
    assert!(!state.touch.finger_places.contains_key(&2));
    assert!(!state.touch.finger_places.contains_key(&3));
    assert!(state.touch.finger_places.contains_key(&4));
    assert!(state.touch_gesture_pending());
    assert!(state.touch.pending_touch_frame.is_empty());
}
