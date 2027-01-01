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

#[test]
fn is_terminal_caches_desktop_lookup_and_invalidates_on_data_dir_change() {
    let (_event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let first_dir = tempfile::tempdir().expect("first xdg data home");
    let apps = first_dir.path().join("applications");
    std::fs::create_dir_all(&apps).expect("applications dir");
    let term_entry = apps.join("org.example.CachedTerm.desktop");
    std::fs::write(
        &term_entry,
        "[Desktop Entry]\nType=Application\nName=CachedTerm\nCategories=System;TerminalEmulator;\n",
    )
    .expect("write terminal entry");

    state
        .environment
        .push(("XDG_DATA_HOME".into(), first_dir.path().as_os_str().into()));
    state.environment.push(("XDG_DATA_DIRS".into(), "".into()));

    assert!(state.is_terminal("org.example.CachedTerm"));
    // Deleting the desktop file proves a repeated lookup serves from cache.
    std::fs::remove_file(&term_entry).expect("remove desktop file");
    assert!(
        state.is_terminal("org.example.CachedTerm"),
        "cached terminal lookup must not re-read disk while fresh"
    );

    // Negative lookup is also cached.
    assert!(!state.is_terminal("org.example.LateTerm"));
    let late_entry = apps.join("org.example.LateTerm.desktop");
    std::fs::write(
        &late_entry,
        "[Desktop Entry]\nType=Application\nName=LateTerm\nCategories=TerminalEmulator;\n",
    )
    .expect("write late terminal entry");
    assert!(
        !state.is_terminal("org.example.LateTerm"),
        "negative lookup must stay cached while fresh"
    );

    // Changing XDG_DATA_HOME invalidates the cache so new directories take effect.
    let second_dir = tempfile::tempdir().expect("second xdg data home");
    let second_apps = second_dir.path().join("applications");
    std::fs::create_dir_all(&second_apps).expect("second apps dir");
    std::fs::write(
        second_apps.join("org.example.LateTerm.desktop"),
        "[Desktop Entry]\nType=Application\nName=LateTerm\nCategories=TerminalEmulator;\n",
    )
    .expect("write second terminal entry");
    state
        .environment
        .push(("XDG_DATA_HOME".into(), second_dir.path().as_os_str().into()));
    assert!(
        state.is_terminal("org.example.LateTerm"),
        "changing XDG_DATA_HOME must invalidate cached desktop lookups"
    );
    assert!(
        !state.is_terminal("org.example.CachedTerm"),
        "removed entry must not persist across XDG_DATA_HOME change"
    );

    // TTL expiration refreshes from disk, and entry count stays bounded.
    let now = std::time::Instant::now();
    let later = now + super::TERMINAL_CACHE_TTL + std::time::Duration::from_secs(1);
    std::fs::remove_file(second_apps.join("org.example.LateTerm.desktop")).expect("remove late");
    assert!(
        state.is_terminal_at("org.example.LateTerm", now),
        "entry must remain cached before TTL expires"
    );
    assert!(
        !state.is_terminal_at("org.example.LateTerm", later),
        "entry must refresh from disk once TTL expires"
    );

    for index in 0..super::MAX_TERMINAL_CACHE + 32 {
        assert!(!state.is_terminal_at(&format!("org.example.App{index}"), later));
    }
    assert_eq!(
        state.shell.terminal_apps.len(),
        super::MAX_TERMINAL_CACHE,
        "terminal lookup cache must stay bounded at MAX_TERMINAL_CACHE"
    );
}
