//! Category filter chips for the app launcher, derived from each app's
//! `Categories=` key in its desktop entry: a small fixed set of sections,
//! with Other taking the rest.

use std::cmp::Reverse;

use meridian_desktop::DesktopEntry;
use meridian_locale::tr_noop;

use crate::search::Usage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Section {
    Web,
    Media,
    Creativity,
    Productivity,
    Games,
    Development,
    Utilities,
    Other,
}

impl Section {
    pub(super) const ALL: [Self; 8] = [
        Self::Web,
        Self::Media,
        Self::Creativity,
        Self::Productivity,
        Self::Games,
        Self::Development,
        Self::Utilities,
        Self::Other,
    ];

    fn categories(self) -> &'static [&'static str] {
        match self {
            Self::Web => &["Network"],
            Self::Media => &["AudioVideo", "Audio", "Video"],
            Self::Creativity => &["Graphics"],
            Self::Productivity => &["Office", "Education", "Science"],
            Self::Games => &["Game"],
            Self::Development => &["Development"],
            Self::Utilities => &["Utility", "System", "Settings"],
            Self::Other => &[],
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Web => tr_noop!("web-and-social"),
            Self::Media => tr_noop!("media"),
            Self::Creativity => tr_noop!("creativity"),
            Self::Productivity => tr_noop!("productivity"),
            Self::Games => tr_noop!("games"),
            Self::Development => tr_noop!("development"),
            Self::Utilities => tr_noop!("utilities"),
            Self::Other => tr_noop!("other"),
        }
    }

    pub(super) fn of<S: AsRef<str>>(categories: &[S]) -> Self {
        Self::ALL
            .into_iter()
            .find(|section| {
                categories
                    .iter()
                    .any(|category| section.categories().contains(&category.as_ref()))
            })
            .unwrap_or(Self::Other)
    }
}

pub(super) fn present(apps: &[(Section, DesktopEntry)]) -> Vec<Section> {
    Section::ALL
        .into_iter()
        .filter(|section| apps.iter().any(|(assigned, _)| assigned == section))
        .collect()
}

pub(super) fn sort_apps(apps: &mut [(Section, DesktopEntry)], usage: Option<&Usage>) {
    match usage {
        Some(usage) => apps.sort_by_cached_key(|(_, app)| {
            (
                Reverse(usage.starts(app.id())),
                app.name().to_lowercase(),
                app.id().to_owned(),
            )
        }),
        None => {
            apps.sort_by_cached_key(|(_, app)| (app.name().to_lowercase(), app.id().to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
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
}
