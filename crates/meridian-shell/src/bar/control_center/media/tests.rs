use super::same_app;

#[test]
fn a_window_and_a_desktop_entry_name_one_app_by_their_last_part() {
    assert!(same_app("org.mozilla.firefox", "firefox"));
    assert!(same_app("Spotify", "spotify.desktop"));
    assert!(!same_app("firefox", ""));
    assert!(!same_app("org.gnome.Music", "org.gnome.Totem"));
}
