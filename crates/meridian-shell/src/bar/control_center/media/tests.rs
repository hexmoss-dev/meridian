use std::collections::HashSet;

use super::{same_app, suppress_song_osd};
use crate::wayland::{Rect, Window};

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn window(id: u32, app_id: &str, workspace: Option<(&str, &str)>, frame: Option<Rect>) -> Window {
    Window {
        id,
        title: String::new(),
        app_id: app_id.to_owned(),
        activated: false,
        minimized: false,
        fullscreen: false,
        last_active: 0,
        frame,
        corners: 0,
        tiled: false,
        identifier: None,
        icon_name: None,
        icon_image: None,
        preview: None,
        attention: false,
        parent: None,
        workspace: workspace.map(|(output, name)| (output.to_owned(), name.to_owned())),
    }
}

fn active(pairs: &[(&str, &str)]) -> HashSet<(String, String)> {
    pairs
        .iter()
        .map(|(output, name)| ((*output).to_owned(), (*name).to_owned()))
        .collect()
}

#[test]
fn a_window_and_a_desktop_entry_name_one_app_by_their_last_part() {
    assert!(same_app("org.example.browser", "browser"));
    assert!(same_app("Player", "player.desktop"));
    assert!(!same_app("browser", ""));
    assert!(!same_app("org.example.Music", "org.example.Video"));
}

#[test]
fn focused_player_suppresses_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 800, 600)),
    );
    player.activated = true;
    player.last_active = 2;

    assert!(suppress_song_osd(
        false,
        &[player],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_player_visible_beside_focused_window_suppresses_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(960, 0, 960, 1080)),
    );
    player.last_active = 1;
    let mut editor = window(
        2,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 960, 1080)),
    );
    editor.activated = true;
    editor.last_active = 2;

    assert!(suppress_song_osd(
        false,
        &[player, editor],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_player_partially_overlapping_focused_window_suppresses_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(700, 100, 800, 600)),
    );
    player.last_active = 1;
    let mut browser = window(
        2,
        "org.example.Browser",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1100, 1080)),
    );
    browser.activated = true;
    browser.last_active = 2;

    assert!(suppress_song_osd(
        false,
        &[player, browser],
        &active(&[("DP-1", "1")]),
        "player.desktop",
    ));
}

#[test]
fn unfocused_player_visible_on_second_monitor_active_workspace_suppresses_song_osd() {
    let mut editor = window(
        1,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    editor.activated = true;
    editor.last_active = 2;
    let mut player = window(
        2,
        "org.example.Player",
        Some(("DP-2", "2")),
        Some(rect(1920, 0, 1280, 720)),
    );
    player.last_active = 1;

    assert!(suppress_song_osd(
        false,
        &[editor, player],
        &active(&[("DP-1", "1"), ("DP-2", "2")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_player_buried_behind_maximized_window_shows_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 800, 600)),
    );
    player.last_active = 1;
    let mut browser = window(
        2,
        "org.example.Browser",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    browser.activated = true;
    browser.last_active = 2;

    assert!(!suppress_song_osd(
        false,
        &[player, browser],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_player_buried_behind_two_tiled_windows_shows_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(200, 100, 1400, 800)),
    );
    player.last_active = 1;
    let mut left_tile = window(
        2,
        "org.example.Terminal",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 960, 1080)),
    );
    left_tile.last_active = 2;
    left_tile.tiled = true;
    let mut right_tile = window(
        3,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(960, 0, 960, 1080)),
    );
    right_tile.activated = true;
    right_tile.last_active = 3;
    right_tile.tiled = true;

    assert!(!suppress_song_osd(
        false,
        &[player, left_tile, right_tile],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn player_on_inactive_workspace_shows_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "2")),
        Some(rect(0, 0, 800, 600)),
    );
    player.last_active = 1;
    let mut editor = window(
        2,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 960, 1080)),
    );
    editor.activated = true;
    editor.last_active = 2;

    assert!(!suppress_song_osd(
        false,
        &[player, editor],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn minimized_player_shows_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 800, 600)),
    );
    player.minimized = true;
    player.last_active = 1;

    assert!(!suppress_song_osd(
        false,
        &[player],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn missing_player_window_shows_song_osd() {
    let mut editor = window(
        1,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 960, 1080)),
    );
    editor.activated = true;
    editor.last_active = 1;

    assert!(!suppress_song_osd(
        false,
        &[editor],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn focused_fullscreen_unrelated_window_suppresses_song_osd() {
    let mut game = window(
        1,
        "org.example.Game",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    game.activated = true;
    game.fullscreen = true;
    game.last_active = 2;

    assert!(suppress_song_osd(
        false,
        &[game],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn open_control_center_suppresses_song_osd() {
    assert!(suppress_song_osd(
        true,
        &[],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn player_stacked_above_maximized_window_while_small_window_focused_suppresses_song_osd() {
    let mut maximized = window(
        1,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    maximized.last_active = 1;
    let mut player = window(
        2,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 600, 400)),
    );
    player.last_active = 2;
    let mut chat = window(
        3,
        "org.example.Chat",
        Some(("DP-1", "1")),
        Some(rect(1200, 100, 600, 400)),
    );
    chat.activated = true;
    chat.last_active = 3;

    assert!(suppress_song_osd(
        false,
        &[maximized, player, chat],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn player_without_frame_is_visible_only_when_activated() {
    let mut unfocused = window(1, "org.example.Player", Some(("DP-1", "1")), None);
    unfocused.last_active = 1;
    assert!(!suppress_song_osd(
        false,
        &[unfocused],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));

    let mut focused = window(1, "org.example.Player", Some(("DP-1", "1")), None);
    focused.activated = true;
    focused.last_active = 1;
    assert!(suppress_song_osd(
        false,
        &[focused],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_player_with_zero_size_frame_shows_song_osd() {
    let player = window(1, "org.example.Player", None, Some(rect(100, 100, 0, 0)));
    assert!(!suppress_song_osd(
        false,
        &[player],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn sticky_unfocused_player_visible_on_active_display_suppresses_song_osd() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "*")),
        Some(rect(1000, 100, 600, 400)),
    );
    player.last_active = 1;
    let mut editor = window(
        2,
        "org.example.Editor",
        Some(("DP-1", "2")),
        Some(rect(0, 0, 900, 1080)),
    );
    editor.activated = true;
    editor.last_active = 2;

    assert!(suppress_song_osd(
        false,
        &[player, editor],
        &active(&[("DP-1", "2")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn empty_active_workspaces_falls_back_to_geometry_visibility() {
    let mut player = window(1, "org.example.Player", None, Some(rect(960, 0, 960, 1080)));
    player.last_active = 1;
    let mut side = window(2, "org.example.Editor", None, Some(rect(0, 0, 960, 1080)));
    side.activated = true;
    side.last_active = 2;
    assert!(suppress_song_osd(
        false,
        &[player.clone(), side],
        &HashSet::new(),
        "org.example.Player.desktop",
    ));

    let mut cover = window(3, "org.example.Editor", None, Some(rect(0, 0, 1920, 1080)));
    cover.activated = true;
    cover.last_active = 2;
    assert!(!suppress_song_osd(
        false,
        &[player, cover],
        &HashSet::new(),
        "org.example.Player.desktop",
    ));
}

#[test]
fn equal_last_active_uses_higher_window_id_as_stacking_tiebreaker() {
    let low_player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 600, 400)),
    );
    let high_cover = window(
        2,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    assert!(!suppress_song_osd(
        false,
        &[low_player, high_cover],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));

    let low_cover = window(
        1,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    let high_player = window(
        2,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 600, 400)),
    );
    assert!(suppress_song_osd(
        false,
        &[low_cover, high_player],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn four_windows_with_center_gap_leave_player_visible_until_gap_covered() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 400, 400)),
    );
    player.last_active = 1;
    let mut top = window(2, "a", Some(("DP-1", "1")), Some(rect(100, 100, 400, 150)));
    top.last_active = 2;
    let mut bottom = window(3, "b", Some(("DP-1", "1")), Some(rect(100, 350, 400, 150)));
    bottom.last_active = 3;
    let mut left = window(4, "c", Some(("DP-1", "1")), Some(rect(100, 250, 150, 100)));
    left.last_active = 4;
    let mut right = window(5, "d", Some(("DP-1", "1")), Some(rect(350, 250, 150, 100)));
    right.activated = true;
    right.last_active = 5;

    assert!(suppress_song_osd(
        false,
        &[
            player.clone(),
            top.clone(),
            bottom.clone(),
            left.clone(),
            right.clone(),
        ],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));

    let mut patch = window(6, "e", Some(("DP-1", "1")), Some(rect(250, 250, 100, 100)));
    patch.last_active = 6;
    assert!(!suppress_song_osd(
        false,
        &[player, top, bottom, left, right, patch],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn minimized_and_inactive_workspace_windows_do_not_occlude_player() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-1", "1")),
        Some(rect(100, 100, 600, 400)),
    );
    player.last_active = 1;
    let mut minimized_cover = window(2, "a", Some(("DP-1", "1")), Some(rect(0, 0, 1920, 1080)));
    minimized_cover.minimized = true;
    minimized_cover.last_active = 5;
    let mut other_ws_cover = window(3, "b", Some(("DP-1", "2")), Some(rect(0, 0, 1920, 1080)));
    other_ws_cover.last_active = 6;

    assert!(suppress_song_osd(
        false,
        &[player, minimized_cover, other_ws_cover],
        &active(&[("DP-1", "1")]),
        "org.example.Player.desktop",
    ));
}

#[test]
fn unfocused_fullscreen_window_on_same_workspace_occludes_player() {
    let mut player = window(
        1,
        "org.example.Player",
        Some(("DP-2", "1")),
        Some(rect(1920, 0, 800, 600)),
    );
    player.last_active = 5;
    let mut fullscreen = window(
        2,
        "org.example.Video",
        Some(("DP-2", "1")),
        Some(rect(1920, 0, 1920, 1080)),
    );
    fullscreen.fullscreen = true;
    fullscreen.last_active = 1;
    let mut editor = window(
        3,
        "org.example.Editor",
        Some(("DP-1", "1")),
        Some(rect(0, 0, 1920, 1080)),
    );
    editor.activated = true;
    editor.last_active = 10;

    assert!(!suppress_song_osd(
        false,
        &[player, fullscreen, editor],
        &active(&[("DP-1", "1"), ("DP-2", "1")]),
        "org.example.Player.desktop",
    ));
}
