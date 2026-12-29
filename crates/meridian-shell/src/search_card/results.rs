use std::rc::Rc;

use meridian_config::groups;
use meridian_desktop::DesktopEntry;
use meridian_locale::{tr, tr_noop};
use meridian_pages::Page;

use super::Card;
use crate::{
    apps::{self, AppChoice, Face},
    calculator, config,
    search::{SESSION_ACTIONS, find_apps},
};

const MAX_APPS: usize = 10;
const MAX_WINDOWS: usize = 6;
const MAX_PAGES: usize = 5;

pub(super) enum Opens {
    App(DesktopEntry),
    Sum(String),
    Window(u32),
    Page(&'static str),
    Action(&'static str),
}

pub(super) struct Hit {
    pub(super) opens: Opens,
    pub(super) title: String,
    pub(super) kind: &'static str,
    pub(super) icon: Face,
}

impl Hit {
    pub(super) fn symbolic(&self) -> bool {
        matches!(
            self.opens,
            Opens::Sum(_) | Opens::Page(_) | Opens::Action(_)
        )
    }

    pub(super) fn app(&self) -> Option<&DesktopEntry> {
        match &self.opens {
            Opens::App(app) => Some(app),
            _ => None,
        }
    }
}

impl Card {
    /// What the field's text finds, the first chosen; emptied, what it
    /// found stays to fold away. Exact session action matches rank ahead of
    /// Settings pages while partial action matches stay last, so Enter on a
    /// half-typed word does not restart.
    pub(super) fn find(&mut self) {
        let text = self.text.trim().to_lowercase();
        if text.is_empty() {
            return;
        }
        let mut hits = Vec::new();
        let finds = config::get::<groups::Search>();
        if finds.sums
            && let Some(value) = calculator::evaluate(&text)
        {
            let result = calculator::written(value);
            hits.push(Hit {
                title: format!("= {result}"),
                kind: tr_noop!("enter-copies-it"),
                icon: themed("accessories-calculator-symbolic"),
                opens: Opens::Sum(result),
            });
        }
        let found = find_apps(
            self.apps
                .iter()
                .map(|(id, _, searchable)| (id.as_str(), searchable)),
            &text,
            &self.usage,
        );
        hits.extend(
            found
                .into_iter()
                .take(MAX_APPS)
                .filter_map(|id| self.apps.iter().find(|(kept, _, _)| kept == id))
                .map(|(_, app, _)| Hit {
                    title: app.name(),
                    kind: tr_noop!("application"),
                    icon: apps::app_face(Some(app)),
                    opens: Opens::App(app.clone()),
                }),
        );
        if finds.open_windows {
            hits.extend(self.windows_found(&text));
        }
        let (exact_actions, other_actions): (Vec<Hit>, Vec<Hit>) = SESSION_ACTIONS
            .iter()
            .filter(|action| action.matches(&text))
            .map(|action| Hit {
                title: tr!(action.title),
                kind: tr_noop!("action"),
                icon: themed(action.icon),
                opens: Opens::Action(action.name),
            })
            .partition(|hit| hit.title.to_lowercase() == text);
        hits.extend(exact_actions);
        if finds.settings_pages {
            let availability = self.shell.availability.get();
            let modem = self.shell.modem.get();
            hits.extend(
                matching_settings_pages(&text, availability, modem)
                    .into_iter()
                    .map(|page| Hit {
                        title: tr!(page.title),
                        kind: tr_noop!("settings-2"),
                        icon: themed(page.icon),
                        opens: Opens::Page(page.name),
                    }),
            );
        }
        hits.extend(other_actions);
        self.hits = Rc::new(hits);
        self.menu = None;
        self.select(0);
    }

    fn windows_found(&self, text: &str) -> Vec<Hit> {
        self.shell
            .wayland
            .windows()
            .into_iter()
            .filter(|window| {
                window.title.to_lowercase().contains(text)
                    || window.app_id.to_lowercase().contains(text)
            })
            .take(MAX_WINDOWS)
            .map(|window| {
                let app = self.shell.apps.for_app_id(&window.app_id);
                Hit {
                    icon: apps::app_face(app.as_ref()),
                    title: if window.title.is_empty() {
                        app.map_or(window.app_id, |app| app.name())
                    } else {
                        window.title
                    },
                    kind: tr_noop!("window"),
                    opens: Opens::Window(window.id),
                }
            })
            .collect()
    }

    pub(super) fn finding(&self) -> bool {
        self.listed && !self.text.trim().is_empty()
    }

    pub(super) fn select(&mut self, index: usize) {
        self.selected = index;
        self.sight += 1;
    }

    pub(super) fn move_by(&mut self, by: isize) {
        let count = self.hits.len();
        if self.finding() && count > 0 {
            self.select(self.selected.saturating_add_signed(by).min(count - 1));
        }
    }

    pub(super) fn choose(&mut self, index: usize) {
        if !self.finding() {
            if let Some(app) = self.chosen_app().filter(|_| self.browsing) {
                self.start(&app);
                self.done();
            }
            return;
        }
        let Some(hit) = self.hits.get(index) else {
            return;
        };
        let launched = match &hit.opens {
            Opens::App(app) => Some(app.clone()),
            Opens::Sum(result) => {
                self.shell.wayland.copy(result);
                None
            }
            Opens::Window(id) => {
                self.shell.wayland.activate(*id);
                None
            }
            Opens::Page(page) => {
                apps::open_settings_page(page);
                None
            }
            Opens::Action(action) => {
                self.application.activate(action, None);
                None
            }
        };
        if let Some(app) = launched {
            self.start(&app);
        }
        self.done();
    }

    pub(super) fn app_chose(&mut self, index: usize, choice: &AppChoice) {
        self.menu = None;
        if let Some(app) = self.hits.get(index).and_then(Hit::app).cloned() {
            self.app_did(&app, choice);
        }
    }

    pub(super) fn app_did(&mut self, app: &DesktopEntry, choice: &AppChoice) {
        let app = app.clone();
        let started = match choice {
            AppChoice::Pin(pinned) => {
                apps::pin_to_dock(app.id(), *pinned);
                false
            }
            AppChoice::NewWindow => {
                apps::launch(&app, true);
                true
            }
            AppChoice::Run(action) => {
                apps::run_action(&app, action);
                true
            }
        };
        if started {
            self.record_launch(&app);
            self.done();
        }
    }
}

pub(super) fn matching_settings_pages(
    text: &str,
    availability: meridian_pages::Availability,
    modem: bool,
) -> Vec<&'static Page> {
    meridian_pages::PAGES
        .iter()
        .filter(|page| {
            availability.lists_page(page, modem) && page.matches_with(text, availability, modem)
        })
        .take(MAX_PAGES)
        .collect()
}

pub(super) fn themed(name: &str) -> Face {
    Face::Named(name.to_owned())
}
