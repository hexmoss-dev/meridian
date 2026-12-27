use meridian_desktop::StartupWindowMode;

use crate::{
    geometry::Point,
    outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with},
    serial::Serial,
    tiling::Tile,
    workspaces::SCRATCHPAD,
};

#[test]
fn swallow_terminal_cancels_active_window_grab() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Terminal",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Child",
                ..TestWindowSpec::default()
            },
        ],
    );
    let terminal = ids[0];
    let child = ids[1];

    state.start_move(
        terminal,
        Serial::from(1),
        Point::from((100.0, 100.0)),
        false,
    );
    assert!(state.seat.pointer.is_grabbed());

    state.shell.window_mut(child).expect("child").in_place_of = Some(terminal);
    state.swallow_terminal(child);

    assert!(state.shell.window(terminal).expect("terminal").swallowed);
    assert!(
        !state.seat.pointer.is_grabbed(),
        "swallowing a terminal must cancel its active move/resize grab"
    );
    drop(client);
}

#[test]
fn background_autostart_map_does_not_swallow_terminal() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Terminal",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Background",
                ..TestWindowSpec::default()
            },
        ],
    );
    let terminal = ids[0];
    let bg = ids[1];

    let surface = state
        .shell
        .window_mut(bg)
        .map(|window| {
            window.mapped = false;
            window.placed = false;
            window.in_place_of = Some(terminal);
            window.wl_surface().clone()
        })
        .expect("background window");
    state.register_autostart_background(
        StartupWindowMode::Hidden,
        "org.example.Background".to_owned(),
        None,
        None,
        None,
    );
    state.toplevel_committed(&surface, None);

    assert!(
        !state.shell.window(terminal).expect("terminal").swallowed,
        "a background-autostart window must not swallow the visible terminal"
    );
    assert_eq!(
        state.shell.window(bg).expect("background").in_place_of,
        None
    );
    drop(client);
}

#[test]
fn give_terminal_back_avoids_scratchpad_and_refits_on_output_change() {
    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let out1 = state.shell.outputs[0].clone();
    let out2 = state.shell.outputs[1].clone();
    let out2_ws = state
        .shell
        .workspaces
        .row(&out2.name())
        .expect("second output row")
        .ordinary_active();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Terminal",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Child",
                ..TestWindowSpec::default()
            },
        ],
    );
    let terminal = ids[0];
    let child = ids[1];

    state.tile(terminal, &out1, Tile::LEFT);
    state.shell.window_mut(child).expect("child").in_place_of = Some(terminal);
    state.swallow_terminal(child);

    // Move the swallowing child to output 2 and close it.
    state.send_to_workspace(child, out2_ws);
    state.give_terminal_back(child);

    let restored = state.shell.window(terminal).expect("restored terminal");
    assert!(!restored.swallowed);
    assert_eq!(restored.workspace, out2_ws);
    assert_eq!(
        restored.filling(),
        Some(&out2),
        "restored tiled terminal must refit onto the output its child moved to"
    );
    assert!(
        restored.location.x >= 800,
        "restored terminal location must move onto output 2: {:?}",
        restored.location
    );

    // Swallow again, move the child into SCRATCHPAD, and restore: terminal must stay ordinary.
    state.shell.window_mut(child).expect("child").in_place_of = Some(terminal);
    state.swallow_terminal(child);
    state.shell.window_mut(child).expect("child").workspace = SCRATCHPAD;
    state.give_terminal_back(child);

    let restored = state.shell.window(terminal).expect("restored terminal");
    assert_ne!(
        restored.workspace, SCRATCHPAD,
        "closing a swallowing child in SCRATCHPAD must not trap the terminal there"
    );
    drop(client);
}
