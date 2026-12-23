use super::*;

#[test]
fn rename_tracks_added_variables_for_unset_without_duplicates() {
    let mut session = DesktopSession {
        exported: vec![
            ("WAYLAND_DISPLAY".to_owned(), "wayland-1".to_owned()),
            (DATA_DIRS.to_owned(), "/usr/share".to_owned()),
        ],
        accent_icons: AccentIcons::default(),
    };

    session.record_renamed(&[
        ("XCURSOR_THEME", "cursor-a".to_owned()),
        ("XCURSOR_SIZE", "24".to_owned()),
    ]);
    assert_eq!(
        session.unset_names(),
        vec!["WAYLAND_DISPLAY", "XCURSOR_THEME", "XCURSOR_SIZE"]
    );

    session.record_renamed(&[
        ("XCURSOR_THEME", "cursor-b".to_owned()),
        ("XCURSOR_SIZE", "32".to_owned()),
    ]);
    assert_eq!(
        session.unset_names(),
        vec!["WAYLAND_DISPLAY", "XCURSOR_THEME", "XCURSOR_SIZE"]
    );
    assert!(
        session
            .exported
            .contains(&("XCURSOR_THEME".to_owned(), "cursor-b".to_owned()))
    );
    assert!(
        session
            .exported
            .contains(&("XCURSOR_SIZE".to_owned(), "32".to_owned()))
    );
}
