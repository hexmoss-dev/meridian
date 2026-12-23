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
