use meridian_desktop::KeyFile;

use super::*;

fn entry(id: &str, body: &str) -> DesktopEntry {
    DesktopEntry::of(
        format!("{id}.desktop"),
        Path::new("/tmp"),
        KeyFile::parse(body),
    )
    .expect("valid desktop entry")
}

fn firefox_entry() -> DesktopEntry {
    entry(
        "org.mozilla.firefox",
        "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\nStartupWMClass=firefox\n",
    )
}

fn terminal_entry() -> DesktopEntry {
    entry(
        "foot",
        "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\nCategories=System;TerminalEmulator;\n",
    )
}

#[test]
fn resolves_mozilla_reverse_dns_identity_via_desktop_entry() {
    let entries = [firefox_entry()];
    let resolved = resolve(
        &entries,
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.firefox.instance_1_42",
            desktop_entry: "firefox",
            identity: "Mozilla org.mozilla.firefox",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Firefox");
    assert_eq!(resolved.desktop_entry, "org.mozilla.firefox");
}

#[test]
fn sanitizes_mozilla_reverse_dns_identity_without_desktop_entry() {
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.firefox.instance_1_42",
            desktop_entry: "",
            identity: "Mozilla org.mozilla.firefox",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Firefox");
    assert_eq!(resolved.desktop_entry, "org.mozilla.firefox");
}

#[test]
fn resolves_flatpak_app_id_over_generic_identity() {
    let spotify = entry(
        "com.spotify.Client",
        "[Desktop Entry]\nType=Application\nName=Spotify\nExec=/usr/bin/flatpak run com.spotify.Client\nX-Flatpak=com.spotify.Client\n",
    );
    let peer = PeerInfo {
        flatpak_id: Some("com.spotify.Client".to_owned()),
        ..PeerInfo::default()
    };
    let resolved = resolve(
        &[spotify],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.spotify.instance1234",
            desktop_entry: "spotify",
            identity: "com.spotify.Client",
            peer: &peer,
        },
    );
    assert_eq!(resolved.identity, "Spotify");
    assert_eq!(resolved.desktop_entry, "com.spotify.Client");
}

#[test]
fn strips_instance_suffixes_and_humanizes_bus_name_fallback() {
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.vlc.instance9876"),
        Some("vlc")
    );
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.firefox.instance_1_42"),
        Some("firefox")
    );
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.io.bassi.Amberol.instance9"),
        Some("io.bassi.Amberol")
    );
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.io.bassi.Amberol.instance9",
            desktop_entry: "",
            identity: "",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Amberol");

    let spotify = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.com.spotify.Client.instance4",
            desktop_entry: "",
            identity: "",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(spotify.identity, "Spotify");
}

#[test]
fn parses_systemd_and_snap_scopes_and_ignores_terminal_scopes() {
    assert_eq!(
        scope_app_id_in("0::/user.slice/app-meridian-org.mozilla.firefox\\x2desr-1234.scope\n"),
        Some("org.mozilla.firefox-esr".to_owned())
    );
    assert_eq!(
        snap_app_id_in("0::/user.slice/snap.firefox.firefox-1234.scope\n"),
        Some("firefox_firefox".to_owned())
    );
    let entries = [terminal_entry()];
    let peer = PeerInfo {
        scope_app_id: Some("foot".to_owned()),
        ..PeerInfo::default()
    };
    let resolved = resolve(
        &entries,
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.mpv",
            desktop_entry: "",
            identity: "mpv",
            peer: &peer,
        },
    );
    assert_eq!(resolved.identity, "mpv");
}

#[test]
fn rejects_web_hostnames_as_reverse_dns_ids() {
    assert!(is_reverse_dns("org.mozilla.firefox"));
    assert!(is_reverse_dns("com.spotify.Client"));
    assert!(is_reverse_dns("io.bassi.Amberol"));
    assert!(!is_reverse_dns("music.youtube.com"));
    assert!(!is_reverse_dns("v1.2.3"));
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.web",
            desktop_entry: "",
            identity: "music.youtube.com",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "music.youtube.com");
}
