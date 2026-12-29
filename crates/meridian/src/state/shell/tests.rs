use std::time::{Duration, Instant};

use super::UNTIL_DRAWN;
use crate::{
    outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with},
    window::WindowId,
};

fn mapped_window() -> (
    calloop::EventLoop<'static, crate::state::State>,
    crate::state::State,
    MappedHarness,
    WindowId,
) {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), true);
    let (client, ids) =
        MappedHarness::spawn(&mut state, &mut event_loop, vec![TestWindowSpec::default()]);
    // Let initial focus and appear animations settle so only reshape_from/until_drawn remain.
    if let Some(window) = state.shell.window_mut(ids[0]) {
        window.in_use = crate::animation::Animated::at(1.0);
        window.motion = None;
    }
    (event_loop, state, client, ids[0])
}

#[test]
fn reshape_wait_and_until_drawn_do_not_spin_animating_and_schedule_deadline() {
    let (_event_loop, mut state, _client, id) = mapped_window();
    let since = Instant::now();
    let pose = state.shell.window(id).expect("window").rest_pose();

    state.shell.window_mut(id).expect("window").reshape_from = Some((pose, since));
    assert!(
        !state.shell.animating(),
        "waiting on reshape_from must not spin Shell::animating()"
    );
    assert!(
        state.shell.settling(),
        "waiting on reshape_from must keep Shell::settling() true"
    );
    assert_eq!(
        state.shell.next_show_at(since),
        Some(since + UNTIL_DRAWN),
        "reshape_from must schedule one deadline wakeup at since + UNTIL_DRAWN"
    );
    state.shell.finish_animations(since + UNTIL_DRAWN);
    let window = state.shell.window(id).expect("window");
    assert!(
        window.reshape_from.is_none(),
        "reshape_from must play at the exact UNTIL_DRAWN deadline"
    );
    assert!(window.motion.is_some());

    let until_since = since + Duration::from_secs(2);
    let window = state.shell.window_mut(id).expect("window");
    window.motion = None;
    window.until_drawn = Some((pose, until_since));
    assert!(
        !state.shell.animating(),
        "waiting on until_drawn must not spin Shell::animating()"
    );
    assert!(state.shell.settling());
    assert_eq!(
        state.shell.next_show_at(until_since),
        Some(until_since + UNTIL_DRAWN),
        "until_drawn must schedule one deadline wakeup at since + UNTIL_DRAWN"
    );
    state.shell.finish_animations(until_since + UNTIL_DRAWN);
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .until_drawn
            .is_none(),
        "until_drawn must expire at the exact UNTIL_DRAWN deadline"
    );
}
