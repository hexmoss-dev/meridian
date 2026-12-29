use crate::{
    geometry::Size,
    handlers::tests::{WindowCmd, headless_state, spawn_shm_window, turn_until},
};

#[test]
fn subsurface_extended_floating_window_does_not_trigger_self_resize_snapshot() {
    let (mut event_loop, mut state) = headless_state(1, (1280, 720), true);
    let client = spawn_shm_window(&mut state, (1, 1), Some((640, 480)), 0xFF30_60C0);

    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped && window.geometry().size == Size::from((640, 480)))
    });
    state.frame();
    state.shell.windows[0].motion = None;

    let (id, root) = {
        let window = &state.shell.windows[0];
        assert!(window.drawn());
        assert!(window.resized.is_none());
        (window.id, window.wl_surface().clone())
    };
    assert!(
        state.prepare_self_resize(&root, 1.0).is_none(),
        "subsurface-extended floating window must not trigger prepare_self_resize or allocate a Resized snapshot"
    );

    let before_root = state.shell.window(id).expect("window").commits;
    client.send(WindowCmd::CommitRoot(1, 1));
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(id)
            .is_some_and(|window| window.commits > before_root)
    });
    let window = state.shell.window(id).expect("window");
    assert!(window.motion.is_none());
    assert!(window.resized.is_none());

    // An unsynced subsurface commit must skip prepare_self_resize entirely.
    client.send(WindowCmd::CommitSub(400, 300));
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(id)
            .is_some_and(|window| window.geometry().size == Size::from((400, 300)))
    });
    let window = state.shell.window(id).expect("window");
    assert!(window.motion.is_none());
    assert!(window.resized.is_none());
}

#[test]
fn true_floating_collapse_and_expand_still_animate_self_resize() {
    let (mut event_loop, mut state) = headless_state(1, (1280, 720), true);
    let client = spawn_shm_window(&mut state, (400, 300), None, 0xFF30_60C0);

    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped && window.geometry().size == Size::from((400, 300)))
    });
    state.frame();
    state.shell.windows[0].motion = None;

    let id = state.shell.windows[0].id;
    client.send(WindowCmd::CommitRoot(700, 300));
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(id)
            .is_some_and(|window| window.geometry().size == Size::from((700, 300)))
    });
    {
        let window = state.shell.window_mut(id).expect("window");
        assert!(
            window.motion.is_some_and(|motion| motion.is_resize()),
            "floating expand must animate Kind::Resize"
        );
        assert!(
            window.resized.is_none(),
            "floating expand must not allocate a Resized snapshot"
        );
        window.motion = None;
    }

    client.send(WindowCmd::CommitRoot(400, 300));
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .window(id)
            .is_some_and(|window| window.geometry().size == Size::from((400, 300)))
    });
    let window = state.shell.window(id).expect("window");
    assert!(
        window.motion.is_some_and(|motion| motion.is_resize()),
        "floating collapse must animate Kind::Resize"
    );
    assert!(
        window.resized.is_some(),
        "floating collapse must preserve a Resized snapshot"
    );
}
