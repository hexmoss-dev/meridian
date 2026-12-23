use meridian_config::groups::AppShortcut;

use super::{Held, sync_held_accelerators};

#[test]
fn revoked_shortcut_is_cleared_and_marked_changed() {
    let mut held = vec![Held {
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Control>m".to_owned(),
        shortcut: None,
    }];
    let changed = sync_held_accelerators("org.example.App", &mut held, &[]);
    assert_eq!(changed, vec!["mute".to_owned()]);
    assert_eq!(held[0].accelerator, "");

    let updated = vec![AppShortcut {
        app_id: "org.example.App".to_owned(),
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Alt>m".to_owned(),
    }];
    let changed = sync_held_accelerators("org.example.App", &mut held, &updated);
    assert_eq!(changed, vec!["mute".to_owned()]);
    assert_eq!(held[0].accelerator, "<Alt>m");
}
