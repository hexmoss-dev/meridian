//! Which app opens links, mail, events, music, videos, pictures, folders
//! and text, as the mimeapps.list files say: a kind's default among the
//! apps that open it, set for every type of the kind the chosen app
//! opens. The terminal chosen heads xdg-terminals.list.

use meridian_locale::{tr, tr_noop};
use meridian_toolkit::Widget;
use std::{rc::Rc, sync::Arc};

use meridian_desktop::{
    DesktopEntry, Icon,
    defaults::{self, Associations},
    mime::Database,
    terminal,
};
use meridian_toolkit::{
    Align, Choice, Sender, View, WidgetLayout, overlay, search_combo_row, section, sections,
    spinner,
};

use crate::{
    app_catalog::AppCatalog,
    rows::group,
    window::{Message as Shown, Page, Preload, Ui},
};

const VALUE_COLUMN_MIN: f32 = 140.0;
const VALUE_COLUMN_MAX: f32 = 220.0;
// Choice icon (24 px) + gap (8 px) + slack so proportional labels fit before ellipsizing.
const VALUE_ICON_AND_SLACK: f32 = 40.0;
const VALUE_CHAR_WIDTH: f32 = 8.5;

fn shared_value_width<'a>(groups: impl IntoIterator<Item = &'a Apps>) -> f32 {
    let widest = groups
        .into_iter()
        .filter_map(|apps| apps.chosen.and_then(|at| apps.apps.get(at)))
        .map(|app| {
            (VALUE_ICON_AND_SLACK + app.name().chars().count() as f32 * VALUE_CHAR_WIDTH).ceil()
        })
        .fold(0.0_f32, f32::max);
    widest.clamp(VALUE_COLUMN_MIN, VALUE_COLUMN_MAX)
}

struct Kind {
    title: &'static str,
    content_type: &'static str,
    also: &'static [&'static str],
    direct_only: bool,
}

const KINDS: [Kind; 8] = [
    Kind {
        title: tr_noop!("web"),
        content_type: "x-scheme-handler/http",
        also: &["x-scheme-handler/https", "text/html"],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("mail"),
        content_type: "x-scheme-handler/mailto",
        also: &[],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("calendar"),
        content_type: "text/calendar",
        also: &[],
        // text/calendar inherits text/plain; ignore parent types so text editors are excluded.
        direct_only: true,
    },
    Kind {
        title: tr_noop!("music"),
        content_type: "audio/mpeg",
        also: &["audio/"],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("video"),
        content_type: "video/mp4",
        also: &["video/"],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("photos"),
        content_type: "image/jpeg",
        also: &["image/"],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("files"),
        content_type: "inode/directory",
        also: &[],
        direct_only: false,
    },
    Kind {
        title: tr_noop!("text-editor"),
        content_type: "text/plain",
        also: &[],
        direct_only: false,
    },
];

/// Which list an app was chosen from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    Kind(usize),
    Terminal,
}

#[derive(Clone)]
pub enum Message {
    Read(u64, Rc<Loaded>),
    Chosen(List, DesktopEntry),
}

#[derive(Clone)]
struct Apps {
    apps: Vec<DesktopEntry>,
    chosen: Option<usize>,
}

#[derive(Clone, Default)]
pub struct Loaded {
    kinds: Vec<Option<Apps>>,
    terminals: Option<Apps>,
}

struct DefaultApps {
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    generation: u64,
    loaded: bool,
    kinds: Vec<Option<Apps>>,
    terminals: Option<Apps>,
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let generation = 1;
    let catalog = preload.apps();
    let reply = sender.clone();
    catalog.get(move |installed| {
        meridian_loop::spawn(async move {
            if let Ok(loaded) = meridian_loop::off_thread(move || read_all_with(&installed)).await {
                reply.send(Shown::DefaultApps(Message::Read(
                    generation,
                    Rc::new(loaded),
                )));
            }
        });
    });
    Box::new(DefaultApps {
        sender: sender.clone(),
        catalog,
        generation,
        loaded: false,
        kinds: Vec::new(),
        terminals: None,
    })
}

fn read_all_with(installed: &[DesktopEntry]) -> Loaded {
    let types = Database::load();
    let associations = Associations::load();
    let lists = terminal::lists();
    let desktops = meridian_desktop::entry::current_desktops();
    read_all_in(installed, &types, &associations, &lists, &desktops)
}

fn read_all_in(
    installed: &[DesktopEntry],
    types: &Database,
    associations: &Associations,
    terminal_lists: &[std::path::PathBuf],
    desktops: &[String],
) -> Loaded {
    let kinds = KINDS
        .iter()
        .map(|kind| kind_apps(kind, installed, types, associations))
        .collect();
    let candidates: Vec<&DesktopEntry> = installed
        .iter()
        .filter(|app| app.shows_on(desktops) && terminal::is_terminal(app))
        .collect();
    let terminals = apps(
        &candidates,
        terminal::preferred_in(terminal_lists, installed, &[]),
    );
    Loaded { kinds, terminals }
}

fn kind_apps(
    kind: &Kind,
    installed: &[DesktopEntry],
    types: &Database,
    associations: &Associations,
) -> Option<Apps> {
    let candidates = if kind.direct_only {
        associations.recommended_for(kind.content_type, installed, types)
    } else {
        associations.all_for(kind.content_type, installed, types)
    };
    let default = associations.default_for(kind.content_type, installed, types);
    let current = if kind.direct_only {
        default
            .filter(|app| {
                candidates
                    .iter()
                    .any(|candidate| candidate.id() == app.id())
            })
            .or_else(|| candidates.first().copied())
    } else {
        default
    };
    apps(&candidates, current)
}

impl Page for DefaultApps {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let Shown::DefaultApps(message) = message else {
            return;
        };
        match message {
            Message::Read(generation, loaded) => {
                if *generation == self.generation {
                    self.loaded = true;
                    self.kinds.clone_from(&loaded.kinds);
                    self.terminals.clone_from(&loaded.terminals);
                }
            }
            Message::Chosen(list, app) => {
                self.generation += 1;
                let generation = self.generation;
                let list = *list;
                let app = app.clone();
                let reply = self.sender.clone();
                let cached: Option<Arc<[DesktopEntry]>> = self.catalog.cached();
                meridian_loop::spawn(async move {
                    if let Ok((saved, loaded)) = meridian_loop::off_thread(move || {
                        let saved = match list {
                            List::Kind(at) => set_default(&KINDS[at], &app),
                            List::Terminal => match terminal::set_preferred(app.id()) {
                                Ok(()) => true,
                                Err(error) => {
                                    tracing::warn!(
                                        "cannot put {} first among the terminals: {error}",
                                        app.id()
                                    );
                                    false
                                }
                            },
                        };
                        let loaded = match cached {
                            Some(installed) => read_all_with(&installed),
                            None => read_all_with(&meridian_desktop::apps::all()),
                        };
                        (saved, loaded)
                    })
                    .await
                    {
                        if !saved {
                            reply.send(Shown::Toast(tr!("could-not-update-default-app")));
                        }
                        reply.send(Shown::DefaultApps(Message::Read(
                            generation,
                            Rc::new(loaded),
                        )));
                    }
                });
            }
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        if !self.loaded {
            return sections([section(tr!("default-apps"))
                .description(tr!("the-apps-links-files-and-media"))
                .content(
                    overlay![spinner().align(Align::Center, Align::Center)].min_size(0.0, 96.0),
                )
                .key("loading")])
            .into();
        }
        let value_width =
            shared_value_width(self.kinds.iter().flatten().chain(self.terminals.iter()));
        let mut rows = Vec::new();
        let mut add = |list: List, title: String, apps: &Apps| {
            let id = match list {
                List::Kind(at) => format!("default:{}", KINDS[at].content_type),
                List::Terminal => "default:terminal".to_owned(),
            };
            let search_id = format!("{id}:search");
            let choices: Vec<_> = apps
                .apps
                .iter()
                .map(|app| {
                    Choice::new(app.name()).icon(
                        app.icon()
                            .unwrap_or_else(|| Icon::Named("application-x-executable".to_owned())),
                    )
                })
                .collect();
            let listed = Rc::new(apps.apps.clone());
            let searched = search_id.clone();
            rows.push(
                search_combo_row(
                    title,
                    &choices,
                    apps.chosen,
                    ui.draft(&search_id).unwrap_or_default(),
                    move |text| Shown::Draft(searched.clone(), text),
                    move |at| Shown::DefaultApps(Message::Chosen(list, listed[at].clone())),
                )
                .value_width(value_width)
                .on_open(Shown::Undraft(search_id.clone()))
                .key(id),
            );
        };
        for (at, apps) in self.kinds.iter().enumerate() {
            if let Some(apps) = apps {
                add(List::Kind(at), tr!(KINDS[at].title), apps);
            }
            if at == 0
                && let Some(terminals) = &self.terminals
            {
                add(List::Terminal, tr!("terminal"), terminals);
            }
        }
        if rows.is_empty() {
            return sections([section(tr!("default-apps"))
                .description(tr!("no-default-apps-found"))
                .key("empty")])
            .into();
        }
        sections([group(
            tr!("default-apps"),
            tr!("the-apps-links-files-and-media"),
            rows,
        )])
        .into()
    }
}

fn apps(candidates: &[&DesktopEntry], current: Option<&DesktopEntry>) -> Option<Apps> {
    let mut list: Vec<DesktopEntry> = candidates.iter().copied().cloned().collect();
    if let Some(selected) = current
        && !list.iter().any(|app| app.id() == selected.id())
    {
        list.push(selected.clone());
    }
    list.sort_by_cached_key(|app| app.name().to_lowercase());
    list.dedup_by(|first, second| first.id() == second.id());
    if list.is_empty() {
        return None;
    }
    let chosen = current
        .and_then(|selected| list.iter().position(|app| app.id() == selected.id()))
        .or(Some(0));
    Some(Apps { apps: list, chosen })
}

fn set_default(kind: &Kind, app: &DesktopEntry) -> bool {
    let opened = app.mime_types();
    let types: Vec<&str> = std::iter::once(kind.content_type)
        .chain(kind.also.iter().copied())
        .flat_map(|content_type| {
            if content_type.ends_with('/') {
                opened
                    .iter()
                    .map(String::as_str)
                    .filter(|opened| opened.starts_with(content_type))
                    .collect()
            } else {
                vec![content_type]
            }
        })
        .collect();
    if let Err(error) = defaults::set_default(&types, app.id()) {
        tracing::warn!(
            "cannot open {} with {}: {error}",
            kind.content_type,
            app.id()
        );
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
