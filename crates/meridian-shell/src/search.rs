//! What Search and the app grid find, and in which order: apps by their
//! names and keywords, what the session can be asked to do, and how often
//! and how lately each app was started.

use meridian_locale::{tr, tr_noop};
use std::{cmp::Reverse, collections::HashMap};

use meridian_desktop::DesktopEntry;
use serde::{Deserialize, Serialize};

use crate::state;

/// How many of the apps started last are kept.
const RECENT_COUNT: usize = 12;
/// How many apps have their starts counted.
const USAGE_KEPT: usize = 200;
pub(crate) struct SessionAction {
    pub name: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    keywords: &'static [&'static str],
}

pub(crate) const SESSION_ACTIONS: &[SessionAction] = &[
    SessionAction {
        name: "lock",
        title: tr_noop!("lock-screen"),
        icon: "system-lock-screen-symbolic",
        keywords: &[],
    },
    SessionAction {
        name: "suspend",
        title: tr_noop!("suspend"),
        icon: "weather-clear-night-symbolic",
        keywords: &["suspend", "standby"],
    },
    SessionAction {
        name: "restart",
        title: tr_noop!("restart"),
        icon: "system-reboot-symbolic",
        keywords: &["reboot"],
    },
    SessionAction {
        name: "power-off",
        title: tr_noop!("power-off"),
        icon: "system-shutdown-symbolic",
        keywords: &["shut down", "shutdown", "turn off"],
    },
    SessionAction {
        name: "log-out",
        title: tr_noop!("log-out-4"),
        icon: "system-log-out-symbolic",
        keywords: &["logout", "sign out", "exit"],
    },
];

impl SessionAction {
    pub(crate) fn matches(&self, text: &str) -> bool {
        let title = tr!(self.title);
        std::iter::once(title.as_str())
            .chain(self.keywords.iter().copied())
            .flat_map(|name| std::iter::once(name).chain(name.split(' ')))
            .any(|part| part.to_lowercase().starts_with(text))
    }
}

pub(crate) struct Searchable {
    pub(crate) name: String,
    haystack: String,
}

impl Searchable {
    pub(crate) fn of(app: &DesktopEntry) -> Self {
        let mut haystack = String::new();
        for part in [app.generic_name(), app.comment(), app.program()]
            .into_iter()
            .flatten()
            .chain([app.id().to_owned()])
            .chain(app.keywords())
        {
            haystack.push_str(&part.to_lowercase());
            haystack.push('\n');
        }
        Self {
            name: app.name().to_lowercase(),
            haystack,
        }
    }

    pub(crate) fn rank(&self, text: &str) -> Option<u8> {
        if self.name.starts_with(text) {
            Some(0)
        } else if self
            .name
            .split(|character: char| !character.is_alphanumeric())
            .any(|word| word.starts_with(text))
        {
            Some(1)
        } else if self.name.contains(text) {
            Some(2)
        } else if self.haystack.contains(text) {
            Some(3)
        } else {
            None
        }
    }
}

const LAUNCHES: &str = "launches.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Usage {
    #[serde(default)]
    starts: HashMap<String, u32>,
    #[serde(default)]
    recent: Vec<String>,
}

impl Usage {
    pub(crate) async fn read() -> Self {
        state::read(LAUNCHES).await
    }

    pub(crate) fn clear_stored() {
        state::remove(LAUNCHES);
    }

    pub(crate) fn clear(&mut self) {
        self.starts.clear();
        self.recent.clear();
        Self::clear_stored();
    }

    pub(crate) fn starts(&self, id: &str) -> u32 {
        self.starts.get(id).copied().unwrap_or_default()
    }

    pub(crate) fn merge_loaded(&mut self, loaded: Self) {
        for (id, count) in loaded.starts {
            *self.starts.entry(id).or_default() += count;
        }
        for id in loaded.recent {
            if !self.recent.contains(&id) {
                self.recent.push(id);
            }
        }
        self.recent.truncate(RECENT_COUNT);
    }

    pub(crate) fn remember_started(&mut self, app: &DesktopEntry) {
        self.record_start(app.id());
        state::write(LAUNCHES, self);
    }

    fn record_start(&mut self, id: &str) {
        self.recent.retain(|kept| *kept != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(RECENT_COUNT);
        *self.starts.entry(id.to_string()).or_default() += 1;
        if self.starts.len() > USAGE_KEPT {
            let mut entries: Vec<(String, u32)> = self
                .starts
                .iter()
                .map(|(kept, &count)| (kept.clone(), count))
                .collect();
            entries.sort_by(|(left_id, left_count), (right_id, right_count)| {
                (left_id.as_str() != id)
                    .cmp(&(right_id.as_str() != id))
                    .then_with(|| right_count.cmp(left_count))
                    .then_with(|| self.recent_rank(left_id).cmp(&self.recent_rank(right_id)))
                    .then_with(|| left_id.cmp(right_id))
            });
            entries.truncate(USAGE_KEPT);
            self.starts = entries.into_iter().collect();
        }
    }

    fn recent_rank(&self, id: &str) -> usize {
        self.recent
            .iter()
            .position(|kept| kept == id)
            .unwrap_or(usize::MAX)
    }

    #[cfg(test)]
    pub(crate) fn of(starts: &[(&str, u32)], recent: &[&str]) -> Self {
        Self {
            starts: starts
                .iter()
                .map(|&(id, count)| (id.to_owned(), count))
                .collect(),
            recent: recent.iter().map(|&id| id.to_owned()).collect(),
        }
    }

    fn order(&self, id: &str) -> (Reverse<u32>, usize) {
        (
            Reverse(self.starts.get(id).copied().unwrap_or_default()),
            self.recent
                .iter()
                .position(|kept| kept == id)
                .unwrap_or(self.recent.len()),
        )
    }
}

pub(crate) fn find_apps<'a>(
    apps: impl IntoIterator<Item = (&'a str, &'a Searchable)>,
    text: &str,
    usage: &Usage,
) -> Vec<&'a str> {
    let mut found: Vec<_> = apps
        .into_iter()
        .filter_map(|(id, app)| Some((app.rank(text)?, usage.order(id), &app.name, id)))
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, _, id)| id).collect()
}

#[cfg(test)]
mod tests;
