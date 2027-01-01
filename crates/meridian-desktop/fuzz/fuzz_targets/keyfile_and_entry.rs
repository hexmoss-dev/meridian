//! KeyFile parser, DesktopEntry accessors, and notification icon parsing.

#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use meridian_desktop::{DesktopEntry, Icon, KeyFile};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    let _ = Icon::from_notification(text);
    let _ = Icon::of(text);

    let keyfile = KeyFile::parse(text);
    let locales = ["en_US".to_owned(), "en".to_owned()];
    let groups: Vec<String> = keyfile.groups().map(str::to_owned).collect();
    for group in &groups {
        for key in keyfile.keys(group) {
            let _ = keyfile.string(group, key);
            let _ = keyfile.strings(group, key);
            let _ = keyfile.boolean(group, key);
            let _ = keyfile.locale_string_in(group, key, &locales);
        }
    }
    let _ = keyfile.to_string();

    if let Some(entry) = DesktopEntry::of("fuzz.desktop", Path::new("/fuzz.desktop"), keyfile) {
        let _ = entry.kind();
        let _ = entry.name();
        let _ = entry.generic_name();
        let _ = entry.comment();
        let _ = entry.icon();
        let _ = entry.exec();
        let _ = entry.program();
        let _ = entry.working_folder();
        let _ = entry.terminal();
        let _ = entry.categories();
        let _ = entry.keywords();
        let _ = entry.mime_types();
    }
});
