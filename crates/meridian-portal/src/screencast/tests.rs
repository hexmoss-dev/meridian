use super::{RestoreEntry, restore, restore_data, screen_title};
use crate::portal::Properties;
use zbus::zvariant::Value;

#[test]
fn restore_data_is_read_as_it_was_written() {
    let entries: Vec<RestoreEntry> = vec![(2, "7".into(), "org.example.App".into(), "Red".into())];
    let options = Properties::from([(
        "restore_data".to_owned(),
        restore(Value::from(entries.clone())),
    )]);
    assert_eq!(
        restore_data::<Vec<RestoreEntry>>(&options),
        Some(entries.clone())
    );
    let options = Properties::from([(
        "restore_data".to_owned(),
        restore(Value::from((3u32, true, entries.clone()))),
    )]);
    assert_eq!(
        restore_data::<(u32, bool, Vec<RestoreEntry>)>(&options),
        Some((3, true, entries))
    );
}

#[test]
fn a_screen_goes_by_its_make_and_model_or_its_connector() {
    assert_eq!(
        screen_title("Dell Inc. - DELL U2720Q - DP-1", "DP-1"),
        "Dell Inc. DELL U2720Q"
    );
    assert_eq!(screen_title(" -  - HEADLESS-1", "HEADLESS-1"), "HEADLESS-1");
    assert_eq!(screen_title("", "eDP-1"), "eDP-1");
}
