use std::path::Path;

use meridian_desktop::{DesktopEntry, KeyFile};

use super::{action_of, resolve_activated, thrown};
use crate::notifications::Activated;

#[test]
fn thrown_accepts_fast_flicks_and_rejects_reversed_drag() {
    let width = 360.0;
    // Slow drag past 1/3 width throws.
    assert!(thrown(130.0, 0.0, width));
    // Short slow drag does not throw.
    assert!(!thrown(60.0, 0.0, width));
    // Short fast flick in drag direction throws via projected coast.
    assert!(thrown(40.0, 800.0, width));
    // Reversing direction mid-drag does not throw via velocity.
    assert!(!thrown(80.0, -1000.0, width));
}

#[test]
fn resolve_activated_matches_entry_and_entry_action() {
    let entry = DesktopEntry::of(
        "org.example.Updates.desktop",
        Path::new("/tmp/org.example.Updates.desktop"),
        KeyFile::parse(
            "[Desktop Entry]\nType=Application\nName=Updates\nDBusActivatable=true\nExec=updates\n",
        ),
    )
    .expect("desktop entry");
    let all = [entry.clone()];

    let action_target = Activated::EntryAction {
        entry: "org.example.Updates".to_owned(),
        action: "show-updates".to_owned(),
    };
    assert_eq!(resolve_activated(&all, &action_target), Some(entry.clone()));
    assert_eq!(action_of(&action_target), Some("show-updates"));

    let entry_target = Activated::Entry("org.example.Updates".to_owned());
    assert_eq!(resolve_activated(&all, &entry_target), Some(entry));
    assert_eq!(action_of(&entry_target), None);
}
