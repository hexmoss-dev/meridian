use crate::{
    outputs::{
        Setting,
        tests::{MappedHarness, TestWindowSpec, headless_state_with},
    },
    workspaces::SCRATCHPAD,
};

#[test]
fn disabling_scratchpad_output_clears_scratchpad_state() {
    let (mut event_loop, mut state) = headless_state_with(2, (800, 600), false);
    let second = state.shell.outputs[1].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.One",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Two",
                ..TestWindowSpec::default()
            },
        ],
    );
    state.focus(Some(ids[1]));
    state.move_to_scratchpad();
    state.show_scratchpad(&second);
    assert_eq!(
        state.shell.workspaces.scratchpad(),
        Some(second.name().as_str())
    );

    state
        .configure_outputs(vec![(second, Setting::Disabled)], false)
        .expect("disable second output");

    assert_eq!(state.shell.workspaces.scratchpad(), None);
    assert!(!state.shell.workspaces.is_active(SCRATCHPAD));
    assert!(!state.desktop_out_of_reach());
    drop(client);
}

#[test]
fn move_to_scratchpad_floats_fitted_windows_and_moves_modal_parent_family() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Maximized",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Parent",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Modal",
                parent: Some(1),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let max_id = ids[0];
    let parent_id = ids[1];
    let modal_id = ids[2];

    state.focus(Some(max_id));
    state.set_maximized(max_id, true);
    assert!(state.shell.window(max_id).expect("maximized").fitted());
    state.move_to_scratchpad();
    let moved = state.shell.window(max_id).expect("moved");
    assert_eq!(moved.workspace, SCRATCHPAD);
    assert!(
        !moved.fitted(),
        "moving a maximized window to scratchpad must float it"
    );

    state.focus(Some(modal_id));
    assert_eq!(state.focused(), Some(modal_id));
    state.move_to_scratchpad();
    assert_eq!(
        state.shell.window(parent_id).expect("parent").workspace,
        SCRATCHPAD,
        "moving an attached modal to scratchpad must move its root parent too"
    );
    assert_eq!(
        state.shell.window(modal_id).expect("modal").workspace,
        SCRATCHPAD
    );

    drop(client);
}

#[test]
fn closing_last_unfocused_scratchpad_window_hides_scratchpad() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let output = state.shell.outputs[0].clone();
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "org.example.Desktop",
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "org.example.Scratch",
                ..TestWindowSpec::default()
            },
        ],
    );
    let scratch_id = ids[1];
    state.focus(Some(scratch_id));
    state.move_to_scratchpad();
    state.show_scratchpad(&output);
    assert_eq!(
        state.shell.workspaces.scratchpad(),
        Some(output.name().as_str())
    );

    let surface = state
        .shell
        .window_mut(scratch_id)
        .map(|window| {
            window.activated = false;
            window.wl_surface().clone()
        })
        .expect("scratchpad window");
    state.remove_window(&surface);

    assert_eq!(
        state.shell.workspaces.scratchpad(),
        None,
        "closing the sole unfocused scratchpad window must hide the empty scratchpad"
    );
    drop(client);
}
