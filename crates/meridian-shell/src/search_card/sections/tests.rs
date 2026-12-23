use std::fs;

use meridian_desktop::DesktopEntry;

use super::{Section, present, sort_apps};
use crate::search::Usage;

fn entry(dir: &std::path::Path, id: &str, name: &str, categories: &str) -> DesktopEntry {
    let path = dir.join(format!("{id}.desktop"));
    fs::write(
        &path,
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true\nCategories={categories}\n"
        ),
    )
    .expect("write desktop entry");
    DesktopEntry::load(format!("{id}.desktop"), &path).expect("parse desktop entry")
}

#[test]
fn an_app_goes_under_the_first_section_taking_one_of_its_categories() {
    assert_eq!(Section::of(&["Game", "Network"]), Section::Web);
    assert_eq!(Section::of(&["Utility", "Graphics"]), Section::Creativity);
    assert_eq!(Section::of(&["GTK", "Science"]), Section::Productivity);
    assert_eq!(
        Section::of(&["System", "TerminalEmulator"]),
        Section::Utilities
    );
}

#[test]
fn an_app_in_no_section_s_category_goes_under_other() {
    assert_eq!(Section::of(&["GTK", "Qt"]), Section::Other);
    assert_eq!(Section::of::<&str>(&[]), Section::Other);
}

#[test]
fn sort_apps_uses_alphabetical_or_usage_with_alphabetical_tie_break() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gamma = entry(dir.path(), "org.example.gamma", "Gamma", "Game;");
    let alpha = entry(dir.path(), "org.example.alpha", "Alpha", "");
    let beta = entry(dir.path(), "org.example.beta", "Beta", "Network;");
    let mut apps = vec![
        (Section::of(&gamma.categories()), gamma),
        (Section::of(&alpha.categories()), alpha),
        (Section::of(&beta.categories()), beta),
    ];
    assert_eq!(
        present(&apps),
        vec![Section::Web, Section::Games, Section::Other]
    );

    sort_apps(&mut apps, None);
    let names: Vec<String> = apps.iter().map(|(_, app)| app.name()).collect();
    assert_eq!(names, ["Alpha", "Beta", "Gamma"]);

    let usage = Usage::of(&[("org.example.gamma.desktop", 3)], &[]);
    sort_apps(&mut apps, Some(&usage));
    let names: Vec<String> = apps.iter().map(|(_, app)| app.name()).collect();
    assert_eq!(names, ["Gamma", "Alpha", "Beta"]);
}
