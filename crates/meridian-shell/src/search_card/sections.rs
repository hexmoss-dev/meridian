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
mod tests;
