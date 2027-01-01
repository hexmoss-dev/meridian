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

fn navigator_entry() -> DesktopEntry {
    entry(
        "org.example.navigator",
        "[Desktop Entry]\nType=Application\nName=Navigator\nExec=navigator %u\nStartupWMClass=navigator\n",
    )
}

fn terminal_entry() -> DesktopEntry {
    entry(
        "term",
        "[Desktop Entry]\nType=Application\nName=Term\nExec=term\nCategories=System;TerminalEmulator;\n",
    )
}

#[test]
fn resolves_vendor_reverse_dns_identity_via_desktop_entry() {
    let entries = [navigator_entry()];
    let resolved = resolve(
        &entries,
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.navigator.instance_1_42",
            desktop_entry: "navigator",
            identity: "Example org.example.navigator",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Navigator");
    assert_eq!(resolved.desktop_entry, "org.example.navigator");
}

#[test]
fn sanitizes_vendor_reverse_dns_identity_without_desktop_entry() {
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.navigator.instance_1_42",
            desktop_entry: "",
            identity: "Example org.example.navigator",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Navigator");
    assert_eq!(resolved.desktop_entry, "org.example.navigator");
}

#[test]
fn resolves_flatpak_app_id_over_generic_identity() {
    let player = entry(
        "com.example.Player",
        "[Desktop Entry]\nType=Application\nName=Example Player\nExec=/usr/bin/flatpak run com.example.Player\nX-Flatpak=com.example.Player\n",
    );
    let peer = PeerInfo {
        flatpak_id: Some("com.example.Player".to_owned()),
        ..PeerInfo::default()
    };
    let resolved = resolve(
        &[player],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.player.instance1234",
            desktop_entry: "player",
            identity: "com.example.Player",
            peer: &peer,
        },
    );
    assert_eq!(resolved.identity, "Example Player");
    assert_eq!(resolved.desktop_entry, "com.example.Player");
}

#[test]
fn strips_instance_suffixes_and_humanizes_bus_name_fallback() {
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.media.instance9876"),
        Some("media")
    );
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.navigator.instance_1_42"),
        Some("navigator")
    );
    assert_eq!(
        bus_player_id("org.mpris.MediaPlayer2.io.example.Chime.instance9"),
        Some("io.example.Chime")
    );
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.io.example.Chime.instance9",
            desktop_entry: "",
            identity: "",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "Chime");

    let player = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.com.example.Player.instance4",
            desktop_entry: "",
            identity: "",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(player.identity, "Example");
}

#[test]
fn parses_systemd_and_snap_scopes_and_ignores_terminal_scopes() {
    assert_eq!(
        scope_app_id_in("0::/user.slice/app-meridian-org.example.navigator\\x2desr-1234.scope\n"),
        Some("org.example.navigator-esr".to_owned())
    );
    assert_eq!(
        snap_app_id_in("0::/user.slice/snap.browser.browser-1234.scope\n"),
        Some("browser_browser".to_owned())
    );
    let entries = [terminal_entry()];
    let peer = PeerInfo {
        scope_app_id: Some("term".to_owned()),
        ..PeerInfo::default()
    };
    let resolved = resolve(
        &entries,
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.audio",
            desktop_entry: "",
            identity: "audio",
            peer: &peer,
        },
    );
    assert_eq!(resolved.identity, "audio");
}

#[test]
fn rejects_web_hostnames_as_reverse_dns_ids() {
    assert!(is_reverse_dns("org.example.navigator"));
    assert!(is_reverse_dns("com.example.Player"));
    assert!(is_reverse_dns("io.example.Chime"));
    assert!(!is_reverse_dns("music.example.com"));
    assert!(!is_reverse_dns("v1.2.3"));
    let resolved = resolve(
        &[],
        &PlayerHints {
            bus_name: "org.mpris.MediaPlayer2.web",
            desktop_entry: "",
            identity: "music.example.com",
            peer: &PeerInfo::default(),
        },
    );
    assert_eq!(resolved.identity, "music.example.com");
}
