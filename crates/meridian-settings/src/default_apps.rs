//! Which app opens links, mail, events, music, videos, pictures, folders
//! and text, as the mimeapps.list files say: a kind's default among the
//! apps that open it, set for every type of the kind the chosen app
//! opens. The terminal chosen heads xdg-terminals.list.

use meridian_locale::{tr, tr_noop};
use meridian_toolkit::Widget;
use std::rc::Rc;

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
    rows::group,
    window::{Message as Shown, Page, Ui},
};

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
    generation: u64,
    loaded: bool,
    kinds: Vec<Option<Apps>>,
    terminals: Option<Apps>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let generation = 1;
    let reply = sender.clone();
    meridian_loop::spawn(async move {
        if let Ok(loaded) = meridian_loop::off_thread(read_all).await {
            reply.send(Shown::DefaultApps(Message::Read(
                generation,
                Rc::new(loaded),
            )));
        }
    });
    Box::new(DefaultApps {
        sender: sender.clone(),
        generation,
        loaded: false,
        kinds: Vec::new(),
        terminals: None,
    })
}

fn read_all() -> Loaded {
    let installed = meridian_desktop::apps::all();
    let types = Database::load();
    let associations = Associations::load();
    let lists = terminal::lists();
    let desktops = meridian_desktop::entry::current_desktops();
    read_all_in(&installed, &types, &associations, &lists, &desktops)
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
                        (saved, read_all())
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
mod tests {
    use std::{fs, path::Path};

    use meridian_desktop::KeyFile;

    use super::*;

    const REEL_MIME: &str = "video/mp4;video/x-matroska;video/webm;video/quicktime;\
        video/x-m4v;video/mp2t;application/vnd.apple.mpegurl;application/x-mpegurl;";
    const PULSE_MIME: &str = "audio/mpeg;audio/flac;audio/x-flac;audio/ogg;\
        audio/x-vorbis+ogg;audio/opus;audio/mp4;audio/aac;audio/x-aac;\
        audio/wav;audio/x-wav;audio/x-matroska;audio/webm;";

    fn app_entry(id: &str, name: &str, mime_types: &str) -> DesktopEntry {
        DesktopEntry::of(
            id,
            Path::new("/usr/share/applications").join(id).as_path(),
            KeyFile::parse(&format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=true %U\n\
                 MimeType={mime_types}\n"
            )),
        )
        .unwrap()
    }

    fn mime_database(root: &Path) -> Database {
        let mime = root.join("mime");
        fs::create_dir_all(&mime).unwrap();
        fs::write(
            mime.join("subclasses"),
            "text/calendar text/plain\n\
             audio/x-vorbis+ogg audio/ogg\n\
             audio/ogg application/ogg\n\
             video/x-ogm+ogg video/ogg\n\
             video/ogg application/ogg\n",
        )
        .unwrap();
        fs::write(
            mime.join("aliases"),
            "application/ics text/calendar\n\
             text/x-vcalendar text/calendar\n\
             audio/mp3 audio/mpeg\n\
             video/x-m4v video/mp4\n\
             video/x-matroska video/matroska\n",
        )
        .unwrap();
        Database::load_from(&[mime])
    }

    fn shipped_mimeapps_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/meridian-mimeapps.list")
    }

    fn shipped_associations() -> Associations {
        Associations::load_from(&[shipped_mimeapps_path()])
    }

    fn kind_by_title(title: &str) -> &'static Kind {
        KINDS
            .iter()
            .find(|kind| kind.title == title)
            .expect("known default-app kind")
    }

    fn listed_ids(listed: &Apps) -> Vec<&str> {
        listed.apps.iter().map(DesktopEntry::id).collect()
    }

    #[test]
    fn apps_includes_current_default_absent_from_candidates() {
        let other = app_entry("org.example.Other.desktop", "Other Player", "video/mp4;");
        let reel = app_entry("io.github.meridian_de.reel.desktop", "Reel", REEL_MIME);

        let listed = apps(&[&other], Some(&reel)).expect("row present");
        let chosen = listed.chosen.expect("row must have a selected app");
        assert_eq!(listed.apps[chosen].id(), reel.id());
        assert_eq!(listed_ids(&listed), [other.id(), reel.id()]);

        let only_current = apps(&[], Some(&reel)).expect("configured default shown");
        assert_eq!(only_current.chosen, Some(0));
        assert_eq!(listed_ids(&only_current), [reel.id()]);

        let fallback = apps(&[&other], None).expect("candidate row present");
        assert_eq!(fallback.chosen, Some(0));
        assert_eq!(listed_ids(&fallback), [other.id()]);

        assert!(apps(&[], None).is_none());
    }

    #[test]
    fn video_kind_selects_reel_with_its_real_mime_types() {
        let root = tempfile::tempdir().unwrap();
        let types = mime_database(root.path());
        let associations = shipped_associations();
        let video = kind_by_title("video");

        let reel = app_entry("io.github.meridian_de.reel.desktop", "Reel", REEL_MIME);
        let ogg_handler = app_entry("org.example.Ogg.desktop", "Ogg Handler", "video/ogg;");
        let other_player = app_entry(
            "org.example.Player.desktop",
            "Other Player",
            "video/mp4;video/x-matroska;",
        );

        let with_ogg = kind_apps(video, &[reel.clone(), ogg_handler], &types, &associations)
            .expect("video row present");
        assert_eq!(listed_ids(&with_ogg), [reel.id()]);
        assert_eq!(with_ogg.chosen, Some(0));

        let with_other = kind_apps(
            video,
            &[reel.clone(), other_player.clone()],
            &types,
            &associations,
        )
        .expect("video row present");
        assert_eq!(listed_ids(&with_other), [other_player.id(), reel.id()]);
        assert_eq!(with_other.chosen, Some(1));
    }

    #[test]
    fn music_kind_selects_pulse_without_ogg_container_handlers() {
        let root = tempfile::tempdir().unwrap();
        let types = mime_database(root.path());
        let associations = shipped_associations();
        let music = kind_by_title("music");

        let pulse = app_entry("io.github.meridian_de.pulse.desktop", "Pulse", PULSE_MIME);
        let mp3_player = app_entry("org.example.Mp3.desktop", "MP3 Player", "audio/mpeg;");
        let ogg_tool = app_entry(
            "org.example.OggTool.desktop",
            "Ogg Tool",
            "application/ogg;",
        );

        let listed = kind_apps(
            music,
            &[pulse.clone(), mp3_player.clone(), ogg_tool],
            &types,
            &associations,
        )
        .expect("music row present");
        assert_eq!(listed_ids(&listed), [mp3_player.id(), pulse.id()]);
        assert_eq!(listed.chosen, Some(1));
    }

    #[test]
    fn calendar_kind_ignores_plain_text_handlers() {
        let root = tempfile::tempdir().unwrap();
        let types = mime_database(root.path());
        let shipped = shipped_mimeapps_path();
        let associations = Associations::load_from(std::slice::from_ref(&shipped));
        let calendar = kind_by_title("calendar");

        let chord = app_entry(
            "io.github.meridian_de.chord.desktop",
            "Chord",
            "text/plain;",
        );
        let calendar_app = app_entry("org.example.Calendar.desktop", "Alpha", "text/calendar;");
        let events_app = app_entry("org.example.Events.desktop", "Beta", "application/ics;");

        let only_chord = [chord.clone()];
        assert!(kind_apps(calendar, &only_chord, &types, &associations).is_none());

        let single_apps = [chord.clone(), calendar_app.clone()];
        let single = kind_apps(calendar, &single_apps, &types, &associations).expect("row present");
        assert_eq!(listed_ids(&single), [calendar_app.id()]);
        assert_eq!(single.chosen, Some(0));

        let user_list = root.path().join("mimeapps.list");
        fs::write(
            &user_list,
            "[Default Applications]\ntext/calendar=org.example.Events.desktop;\n",
        )
        .unwrap();
        let with_user = Associations::load_from(&[user_list, shipped]);
        let multi_apps = [chord, calendar_app.clone(), events_app.clone()];
        let multi = kind_apps(calendar, &multi_apps, &types, &with_user).expect("row present");
        assert_eq!(listed_ids(&multi), [calendar_app.id(), events_app.id()]);
        assert_eq!(multi.chosen, Some(1));
    }

    fn terminal_entry(id: &str, name: &str) -> DesktopEntry {
        DesktopEntry::of(
            id,
            Path::new("/usr/share/applications").join(id).as_path(),
            KeyFile::parse(&format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=true\n\
                 Categories=System;TerminalEmulator;\n"
            )),
        )
        .unwrap()
    }

    #[test]
    fn terminal_picker_shows_without_xdg_terminal_exec() {
        use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

        struct DefaultAppsHarness {
            page: DefaultApps,
            ui: Ui,
        }

        impl App for DefaultAppsHarness {
            type Message = Shown;

            fn update(&mut self, message: Self::Message) {
                self.page.update(&self.ui, &message);
            }

            fn body(&self, _cx: &Context) -> Body<Self::Message> {
                Body::page(ToolkitPage::new(self.page.view(&self.ui)))
            }
        }

        let root = tempfile::tempdir().unwrap();
        let types = mime_database(root.path());
        let associations = Associations::load_from(&[]);
        let list = root.path().join("xdg-terminals.list");
        fs::write(&list, "second-term.desktop\n").unwrap();

        let first = terminal_entry("first-term.desktop", "Alpha Terminal");
        let second = terminal_entry("second-term.desktop", "Beta Terminal");
        let loaded = read_all_in(
            &[first.clone(), second.clone()],
            &types,
            &associations,
            &[list],
            &["Meridian".to_owned()],
        );
        let terminals = loaded
            .terminals
            .as_ref()
            .expect("terminal picker populated without xdg-terminal-exec");
        assert_eq!(listed_ids(terminals), [first.id(), second.id()]);
        assert_eq!(terminals.chosen, Some(1));

        let mut driver = AppDriver::new(|sender| DefaultAppsHarness {
            page: DefaultApps {
                sender,
                generation: 1,
                loaded: false,
                kinds: Vec::new(),
                terminals: None,
            },
            ui: Ui::default(),
        });
        driver.send(Shown::DefaultApps(Message::Read(1, Rc::new(loaded))));
        assert!(driver.shows("Terminal"));
        assert_eq!(
            driver.value_of("Terminal").as_deref(),
            Some("Beta Terminal")
        );

        let without_terminals = read_all_in(&[], &types, &associations, &[], &[]);
        assert!(without_terminals.terminals.is_none());
    }
}
