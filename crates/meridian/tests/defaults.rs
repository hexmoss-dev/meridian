//! Default session handlers shipped in data/, as `GLib` reads them, with
//! the user's own choice above.

#![expect(
    clippy::unwrap_used,
    reason = "helpers fail the test by panicking, as the tests do"
)]

use std::{fs, path::Path, process::Command};

const SPIRAL: &str = "io.github.meridian_de.spiral.desktop";
const FRAME: &str = "io.github.meridian_de.frame.desktop";
const PULSE: &str = "io.github.meridian_de.pulse.desktop";
const REEL: &str = "io.github.meridian_de.reel.desktop";
const CHORD: &str = "io.github.meridian_de.chord.desktop";
const BLINK: &str = "io.github.meridian_de.blink.desktop";
const CARET: &str = "io.github.meridian_de.caret.desktop";
const OTHER: &str = "org.example.Other.desktop";
const OTHER_TERMINAL: &str = "org.example.Terminal.desktop";

fn entry(directory: &Path, id: &str, mime: &str) {
    fs::write(
        directory.join(id),
        format!(
            "[Desktop Entry]\nType=Application\nName=Handler\nExec=true %U\nMimeType={mime};\n"
        ),
    )
    .expect("an entry written");
}

struct Desktop {
    directory: tempfile::TempDir,
}

impl Desktop {
    fn with(installed: &[&str]) -> Self {
        Self::with_mime("inode/directory", installed)
    }

    fn with_mime(mime: &str, installed: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let applications = directory.path().join("share/applications");
        fs::create_dir_all(&applications).unwrap();
        fs::create_dir_all(directory.path().join("config")).unwrap();
        for id in installed {
            entry(&applications, id, mime);
        }
        fs::write(
            applications.join("mimeapps.list"),
            format!("[Default Applications]\n{mime}={OTHER};\n"),
        )
        .unwrap();
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/meridian-mimeapps.list"),
            applications.join("meridian-mimeapps.list"),
        )
        .unwrap();
        Self { directory }
    }

    fn opened_by_gio(&self, desktop: &str) -> Option<String> {
        let root = self.directory.path();
        let marker = root.join("marker");
        let script = root.join("record.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\necho \"$1\" >> {}\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::write(
            root.join("share/applications").join(SPIRAL),
            format!(
                "[Desktop Entry]\nType=Application\nName=Files\nMimeType=inode/directory;\n\
                 Exec={} %u\n",
                script.display()
            ),
        )
        .unwrap();
        self.gio(desktop).arg("open").arg(root).status().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&marker) {
                return Some(text.trim().to_owned());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        None
    }

    fn gio(&self, desktop: &str) -> Command {
        let root = self.directory.path();
        let mut command = Command::new("gio");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("XDG_CURRENT_DESKTOP", desktop)
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_CONFIG_DIRS", root.join("nowhere"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_DATA_DIRS", root.join("share"))
            .env("HOME", root);
        command
    }

    fn user_chooses(&self, id: &str) {
        fs::write(
            self.directory.path().join("config/mimeapps.list"),
            format!("[Default Applications]\ninode/directory={id};\n"),
        )
        .unwrap();
    }

    fn default_for(&self, desktop: &str, mime: &str) -> String {
        let output = self
            .gio(desktop)
            .args(["mime", mime])
            .output()
            .expect("gio runs");
        let prefix = format!("Default application for “{mime}”: ");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap_or_default()
            .to_owned()
    }

    fn folders_in(&self, desktop: &str) -> String {
        self.default_for(desktop, "inode/directory")
    }
}

#[test]
fn spiral_opens_folders_in_a_meridian_session() {
    let desktop = Desktop::with(&[SPIRAL, OTHER]);
    assert_eq!(desktop.folders_in("meridian"), SPIRAL);
}

#[test]
fn elsewhere_the_system_default_stays() {
    let desktop = Desktop::with(&[SPIRAL, OTHER]);
    assert_eq!(desktop.folders_in("other"), OTHER);
}

#[test]
fn without_spiral_installed_the_next_handler_opens_folders() {
    let desktop = Desktop::with(&[OTHER]);
    assert_eq!(desktop.folders_in("meridian"), OTHER);
}

#[test]
fn a_users_own_choice_wins() {
    let desktop = Desktop::with(&[SPIRAL, OTHER]);
    desktop.user_chooses(OTHER);
    assert_eq!(desktop.folders_in("meridian"), OTHER);
}

#[test]
fn a_folder_opened_from_a_session_goes_to_spiral() {
    let desktop = Desktop::with(&[SPIRAL, OTHER]);
    let opened = desktop.opened_by_gio("meridian").expect("Spiral started");
    assert!(
        opened.starts_with("file://") || opened.starts_with('/'),
        "{opened}"
    );
}

#[test]
fn core_apps_open_media_and_text_types_in_a_meridian_session() {
    let cases = [
        ("image/png", FRAME),
        ("image/jpeg", FRAME),
        ("image/webp", FRAME),
        ("image/svg+xml", FRAME),
        ("audio/mpeg", PULSE),
        ("audio/flac", PULSE),
        ("audio/x-vorbis+ogg", PULSE),
        ("video/mp4", REEL),
        ("video/x-matroska", REEL),
        ("video/x-m4v", REEL),
        ("video/webm", REEL),
        ("video/quicktime", REEL),
        ("video/mp2t", REEL),
        ("application/vnd.apple.mpegurl", REEL),
        ("application/x-mpegurl", REEL),
        ("text/plain", CHORD),
        ("text/markdown", BLINK),
        ("text/x-markdown", BLINK),
    ];
    for (mime, expected) in cases {
        let desktop = Desktop::with_mime(mime, &[expected, OTHER]);
        assert_eq!(desktop.default_for("meridian", mime), expected, "{mime}");
        assert_eq!(desktop.default_for("other", mime), OTHER, "{mime}");

        let fallback = Desktop::with_mime(mime, &[OTHER]);
        assert_eq!(fallback.default_for("meridian", mime), OTHER, "{mime}");
    }
}

#[test]
fn reel_is_not_assigned_unsupported_video_types() {
    for mime in [
        "video/x-ogm+ogg",
        "video/ogg",
        "video/x-theora+ogg",
        "video/mpeg",
    ] {
        let desktop = Desktop::with_mime(mime, &[REEL, OTHER]);
        assert_eq!(desktop.default_for("meridian", mime), OTHER, "{mime}");
    }
}

#[test]
fn hls_playlists_open_in_reel_instead_of_chord() {
    let root = tempfile::tempdir().unwrap();
    let applications = root.path().join("applications");
    let mime_dir = root.path().join("mime");
    fs::create_dir_all(&applications).unwrap();
    fs::create_dir_all(&mime_dir).unwrap();
    entry(
        &applications,
        REEL,
        "application/vnd.apple.mpegurl;application/x-mpegurl",
    );
    entry(&applications, CHORD, "text/plain");
    fs::write(
        mime_dir.join("subclasses"),
        "application/vnd.apple.mpegurl text/plain\n",
    )
    .unwrap();

    let installed = meridian_desktop::apps::all_in(&[applications]);
    let types = meridian_desktop::mime::Database::load_from(&[mime_dir]);
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/meridian-mimeapps.list");
    let associations = meridian_desktop::defaults::Associations::load_from(&[shipped]);

    for hls_mime in ["application/vnd.apple.mpegurl", "application/x-mpegurl"] {
        assert_eq!(
            associations
                .default_for(hls_mime, &installed, &types)
                .map(meridian_desktop::DesktopEntry::id),
            Some(REEL),
            "{hls_mime}"
        );
    }
}

#[test]
fn caret_is_the_default_terminal_in_a_meridian_session() {
    let root = tempfile::tempdir().unwrap();
    let applications = root.path().join("share/applications");
    let terminals_dir = root.path().join("share/xdg-terminal-exec");
    let config_dir = root.path().join("config");
    fs::create_dir_all(&applications).unwrap();
    fs::create_dir_all(&terminals_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    for (id, name) in [(CARET, "Caret"), (OTHER_TERMINAL, "Other Terminal")] {
        fs::write(
            applications.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=true\n\
                 Categories=System;TerminalEmulator;\n"
            ),
        )
        .unwrap();
    }
    let shipped =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/meridian-xdg-terminals.list");
    let meridian_list = terminals_dir.join("meridian-xdg-terminals.list");
    fs::copy(&shipped, &meridian_list).expect("shipped meridian-xdg-terminals.list must exist");
    let generic_list = terminals_dir.join("xdg-terminals.list");
    fs::write(&generic_list, format!("{OTHER_TERMINAL}\n")).unwrap();

    let installed = meridian_desktop::apps::all_in(&[applications]);
    assert_eq!(
        meridian_desktop::terminal::preferred_in(
            &[meridian_list.clone(), generic_list.clone()],
            &installed,
            &[],
        )
        .map(meridian_desktop::DesktopEntry::id),
        Some(CARET)
    );

    let without_caret: Vec<_> = installed
        .iter()
        .filter(|entry| entry.id() != CARET)
        .cloned()
        .collect();
    assert_eq!(
        meridian_desktop::terminal::preferred_in(
            &[meridian_list.clone(), generic_list.clone()],
            &without_caret,
            &[],
        )
        .map(meridian_desktop::DesktopEntry::id),
        Some(OTHER_TERMINAL)
    );

    let user_list = config_dir.join("xdg-terminals.list");
    fs::write(&user_list, format!("{OTHER_TERMINAL}\n")).unwrap();
    assert_eq!(
        meridian_desktop::terminal::preferred_in(
            &[user_list, meridian_list, generic_list],
            &installed,
            &[],
        )
        .map(meridian_desktop::DesktopEntry::id),
        Some(OTHER_TERMINAL)
    );
}
