use std::{fs, path::Path};

use super::*;
use crate::KeyFile;

fn app(id: &str, text: &str) -> DesktopEntry {
    DesktopEntry::of(
        id,
        Path::new("/usr/share/applications").join(id).as_path(),
        KeyFile::parse(&format!(
            "[Desktop Entry]\nType=Application\nName={id}\n{text}"
        )),
    )
    .unwrap()
}

#[test]
fn the_lists_then_the_fallbacks_choose_the_terminal() {
    let root = tempfile::tempdir().unwrap();
    let apps = [
        app("editor.desktop", "Exec=editor\nCategories=Utility;\n"),
        app(
            "one.desktop",
            "Exec=one\nCategories=System;TerminalEmulator;\n",
        ),
        app(
            "two.desktop",
            "Exec=two --x\nCategories=TerminalEmulator;\nX-TerminalArgExec=--\n",
        ),
    ];
    let (desktop, generic) = (root.path().join("a.list"), root.path().join("b.list"));
    fs::write(
        &desktop,
        "# mine\n-one.desktop\neditor.desktop\nmissing.desktop\n",
    )
    .unwrap();
    fs::write(&generic, "+one.desktop:new-window\ntwo.desktop\n").unwrap();
    let lists = [desktop.clone(), generic.clone()];
    assert_eq!(
        preferred_in(&lists, &apps, &[]).map(DesktopEntry::id),
        Some("two.desktop")
    );
    assert_eq!(
        preferred_in(&[generic], &apps, &[]).map(DesktopEntry::id),
        Some("one.desktop")
    );
    assert_eq!(
        preferred_in(&[], &apps, &["missing.desktop", "two.desktop"]).map(DesktopEntry::id),
        Some("two.desktop")
    );
    assert_eq!(
        preferred_in(
            std::slice::from_ref(&desktop),
            &apps,
            &["one.desktop", "two.desktop"],
        )
        .map(DesktopEntry::id),
        Some("two.desktop")
    );
    let command = ["top".to_owned()];
    assert_eq!(
        wrap(&apps[2], &command),
        Some(vec![
            "two".to_owned(),
            "--x".to_owned(),
            "--".to_owned(),
            "top".to_owned()
        ])
    );
    assert_eq!(
        wrap(&apps[1], &command),
        Some(vec!["one".to_owned(), "-e".to_owned(), "top".to_owned()])
    );

    set_preferred_in(&desktop, "one.desktop").unwrap();
    assert_eq!(
        fs::read_to_string(&desktop).unwrap(),
        "one.desktop\n# mine\neditor.desktop\nmissing.desktop\n"
    );
    assert_eq!(
        preferred_in(&[desktop], &apps, &[]).map(DesktopEntry::id),
        Some("one.desktop")
    );
}

#[test]
fn preferred_in_skips_oversized_and_fifo_terminal_lists() {
    use std::{os::unix::fs::OpenOptionsExt as _, sync::mpsc, time::Duration};

    let root = tempfile::tempdir().unwrap();
    let apps = [
        app(
            "one.desktop",
            "Exec=one\nCategories=System;TerminalEmulator;\n",
        ),
        app(
            "two.desktop",
            "Exec=two\nCategories=System;TerminalEmulator;\n",
        ),
    ];
    let oversized = root.path().join("oversized.list");
    let mut text = "# ".to_owned();
    text.push_str(&"a".repeat(64 * 1024 + 64));
    text.push_str("\none.desktop\n");
    fs::write(&oversized, text).unwrap();
    assert_eq!(
        preferred_in(&[oversized], &apps, &["two.desktop"]).map(DesktopEntry::id),
        Some("two.desktop")
    );

    let fifo = root.path().join("fifo.list");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let fifo_for_thread = fifo.clone();
    let handle = std::thread::spawn(move || {
        let chosen = preferred_in(&[fifo_for_thread], &apps, &["two.desktop"])
            .map(|app| app.id().to_owned());
        let _ = tx.send(chosen);
    });
    let received = rx.recv_timeout(Duration::from_millis(300));
    if received.is_err() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    assert_eq!(
        received
            .expect("preferred_in must not block on FIFO")
            .as_deref(),
        Some("two.desktop")
    );
}

#[test]
fn set_preferred_in_propagates_read_error_without_clobbering() {
    use std::os::unix::fs::PermissionsExt;

    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let list = root.path().join("xdg-terminals.list");
    let original = "keep.desktop\n";
    fs::write(&list, original).unwrap();
    fs::set_permissions(&list, fs::Permissions::from_mode(0o000)).unwrap();

    let result = set_preferred_in(&list, "other.desktop");
    fs::set_permissions(&list, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        result.is_err(),
        "unreadable xdg-terminals.list must fail instead of overwriting"
    );
    assert_eq!(fs::read_to_string(&list).unwrap(), original);
}
