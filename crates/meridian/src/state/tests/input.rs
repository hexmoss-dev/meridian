use super::headless_state;

#[test]
fn pointer_drawn_in_scene_blocks_software_cursor_motion_but_not_hidden_cursor() {
    let (_loop, mut state, _output) = headless_state();
    state.pacing.pointer_drawn = state.shell.pointer;
    assert!(!state.pointer_drawn_in_scene());

    state.shell.pointer.x += 12.0;
    assert!(
        state.pointer_drawn_in_scene(),
        "moved software cursor blocks hand_to_gpu"
    );

    state.shell.cursor.status = crate::cursor::CursorImage::Hidden;
    assert!(
        !state.pointer_drawn_in_scene(),
        "hidden cursor motion stays still"
    );
}

#[test]
fn kill_window_mode_holds_crosshair_cursor_and_restores_on_cancel() {
    use crate::cursor::{CursorIcon, CursorImage};

    let (_event_loop, mut state, _output) = headless_state();
    state.shell.cursor.set(CursorImage::Named(CursorIcon::Text));
    state.shell.cursor.rest();
    assert_eq!(state.shell.cursor.shown(), CursorImage::Hidden);

    state.start_kill_window();
    assert!(state.picking());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Crosshair)
    );

    state.give_up_pick(crate::seat::events::InputTime::now());
    assert!(!state.picking());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Text)
    );
}
