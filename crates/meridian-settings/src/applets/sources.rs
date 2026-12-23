use std::{path::PathBuf, rc::Rc, time::Duration};

use meridian_applets::{
    Place,
    program::{self, Found, ManifestError},
    settings::{self as applet_settings, Setting},
    sources,
};
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{Answer, View, Widget, card_list, list_row, section};

use super::{
    Applets, Message,
    rows::{applet_icon, flat_button},
};
use crate::{
    config,
    window::{Asked, Message as Shown, Reply, Ui},
};

/// How long the folders programs are put in stay unchanged before they
/// are looked in again: copying an applet in changes them many times.
pub(super) const SETTLED: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub(super) struct Offered {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) icon: String,
    pub(super) once: bool,
    pub(super) program: Option<Found>,
    pub(super) settings: Vec<Setting>,
}

impl Offered {
    pub(super) fn source(&self) -> Option<&str> {
        self.program.as_ref().map(|found| found.source.as_str())
    }
}

impl Applets {
    pub(super) fn look(&mut self) {
        self.looks += 1;
        let panel = config::get::<groups::Panel>();
        let (sender, owner, look) = (self.sender.clone(), self.owner, self.looks);
        meridian_loop::spawn(async move {
            let (found, unreadable) = program::found(&panel).await;
            let found = Message::Found(look, found.into(), unreadable.into());
            sender.send(Shown::Applets(owner, found));
        });
    }

    pub(super) fn watch(&mut self) {
        let roots: Vec<PathBuf> = std::iter::once(program::local_folder())
            .chain(
                sources::sources(&config::get())
                    .into_iter()
                    .filter(|source| source.kind == sources::Kind::Folder)
                    .map(|source| source.folder()),
            )
            .collect();
        let (sender, owner) = (self.sender.clone(), self.owner);
        self.following = Some(self.sender.spawn(async move {
            let folders = meridian_loop::off_thread(move || with_subfolders(roots))
                .await
                .unwrap_or_default();
            match meridian_files::Watch::new() {
                Ok(mut watch) => {
                    for folder in &folders {
                        let _ = watch.folder(folder);
                    }
                    while watch.next().await.is_ok() {
                        sender.send(Shown::Applets(owner, Message::Changed));
                    }
                }
                Err(error) => tracing::warn!("the applets' folders are not followed: {error}"),
            }
            std::future::pending().await
        }));
    }

    pub(super) fn offered(&self, place: Place) -> Vec<Offered> {
        let built_ins = meridian_applets::BUILT_INS
            .iter()
            .filter(|built_in| built_in.places.contains(&place))
            .map(|built_in| Offered {
                id: built_in.id.to_owned(),
                name: built_in.name(),
                description: built_in.description(),
                icon: built_in.icon.to_owned(),
                once: built_in.once,
                program: None,
                settings: applet_settings::built_in(built_in.id),
            });
        let programs = self
            .found
            .iter()
            .filter(|found| found.manifest.places.contains(&place))
            .map(|found| Offered {
                id: found.manifest.id.clone(),
                name: found.manifest.name.clone(),
                description: found.manifest.description.clone(),
                icon: found.manifest.icon.clone(),
                once: false,
                settings: found.manifest.settings.clone(),
                program: Some(found.clone()),
            });
        built_ins.chain(programs).collect()
    }

    pub(super) fn offered_as(&self, kind: &str) -> Option<Offered> {
        let enabled_from = program::enabled(&config::get())
            .remove(kind)
            .map(|(source, _)| source);
        let offered: Vec<Offered> = [Place::Panel, Place::Dock]
            .into_iter()
            .flat_map(|place| self.offered(place))
            .filter(|offered| offered.id == kind)
            .collect();
        let from_enabled = offered
            .iter()
            .position(|offered| offered.source() == enabled_from.as_deref());
        offered.into_iter().nth(from_enabled.unwrap_or(0))
    }

    pub(super) fn disable_unplaced() {
        let dock = config::get::<groups::Dock>();
        config::change::<groups::Panel>(move |panel| program::disable_unplaced(panel, &dock));
    }

    fn found_as_enabled(&self, id: &str) -> Option<Found> {
        let (source, _) = program::enabled(&config::get()).remove(id)?;
        self.found
            .iter()
            .find(|found| found.manifest.id == id && found.source == source)
            .cloned()
    }

    pub(super) fn confirm_revoke(&self, id: &str) {
        let name = self
            .found_as_enabled(id)
            .map_or_else(|| id.to_owned(), |found| found.manifest.name);
        self.sender.send(Shown::Ask(Rc::new(Asked::new(
            tr!("revoke-applet", applet = &name),
            tr!("it-stops-running-and-is-taken"),
            vec![
                Reply::close(tr!("cancel")),
                Reply::new(
                    tr!("revoke"),
                    Answer::Destructive,
                    self.told(Message::RevokeNow(id.to_owned())),
                ),
            ],
        ))));
    }

    pub(super) fn revoke_now(id: &str) {
        meridian_applets::folders::delete(id);
        let docked = config::get::<groups::Dock>();
        let mut dock = docked.clone();
        meridian_applets::take_off_everywhere(&mut config::get::<groups::Panel>(), &mut dock, id);
        let revoked = id.to_owned();
        config::change::<groups::Panel>(move |panel| {
            program::set_enabled(panel, &revoked, None);
            let mut dock = docked.clone();
            for instance in meridian_applets::take_off_everywhere(panel, &mut dock, &revoked) {
                applet_settings::forget(panel, &instance);
            }
        });
        config::change::<groups::Dock>(move |kept| kept.applets = dock.applets);
    }

    pub(super) fn picked(&self, ui: &Ui, kind: &str, source: Option<&str>) {
        let Some(offered) = self
            .offered(self.owner.place())
            .into_iter()
            .find(|offered| offered.id == kind && offered.source() == source)
        else {
            return;
        };
        let approved = program::enabled(&config::get()).remove(&offered.id);
        let to_enable = offered.program.as_ref().filter(|found| {
            approved
                .as_ref()
                .is_none_or(|approved| *approved != (found.source.clone(), found.commit.clone()))
        });
        let Some(found) = to_enable else {
            self.place(ui, kind);
            return;
        };
        let location = sources::sources(&config::get())
            .into_iter()
            .find(|source| source.name == found.source)
            .map(|source| source.location);
        let body = match location {
            Some(location) if !found.commit.is_empty() => tr!(
                "it-is-a-program-from-repository",
                repository = &location,
                commit = sources::Commit::short(&found.commit)
            ),
            _ => tr!(
                "it-is-a-program-in-folder",
                folder = &found.manifest.folder.display().to_string()
            ),
        };
        let body = if approved.is_some_and(|(from, _)| from != found.source) {
            format!("{body}\n\n{}", tr!("it-runs-from-another-source-now"))
        } else {
            body
        };
        self.sender.send(Shown::Ask(Rc::new(Asked::new(
            tr!("run-applet", applet = &found.manifest.name),
            body,
            vec![
                Reply::close(tr!("cancel")),
                Reply::new(
                    tr!("enable"),
                    Answer::Suggested,
                    self.told(Message::Enable(kind.to_owned(), found.source.clone())),
                ),
            ],
        ))));
    }

    pub(super) fn enable(&self, kind: &str, source: &str) {
        let Some(found) = self
            .found
            .iter()
            .find(|found| found.manifest.id == kind && found.source == source)
            .cloned()
        else {
            return;
        };
        let (sender, owner, kind) = (self.sender.clone(), self.owner, kind.to_owned());
        meridian_loop::spawn(async move {
            if !found.commit.is_empty()
                && let Err(error) = sources::check_out(
                    &sources::clone_folder(&found.source),
                    &found.commit,
                    &sources::checkout_folder(&found.source, &found.commit),
                )
                .await
            {
                sender.send(Shown::Ask(Rc::new(Asked::failure(
                    tr!("could-not-enable-the-applet"),
                    error.to_string(),
                ))));
                return;
            }
            let enabled = kind.clone();
            config::change::<groups::Panel>(move |panel| {
                program::set_enabled(panel, &enabled, Some((&found.source, &found.commit)));
            });
            sender.send(Shown::Applets(owner, Message::Place(kind)));
        });
    }

    /// The programs approved to run, each with Revoke; none while there
    /// are none.
    pub fn approved_group(&self) -> Option<View<Shown>> {
        let mut approved: Vec<(String, String, String, String)> = program::enabled(&config::get())
            .into_iter()
            .map(|(id, (source, commit))| {
                let found = (self.found.iter())
                    .find(|found| found.manifest.id == id && found.source == source);
                let (name, icon_name) = found.map_or_else(
                    || (id.clone(), "application-x-executable-symbolic".to_owned()),
                    |found| (found.manifest.name.clone(), found.manifest.icon.clone()),
                );
                let from = if source == program::LOCAL_SOURCE {
                    tr!("from-your-applets-folder")
                } else if commit.is_empty() {
                    tr!("from-source", source = &source)
                } else {
                    tr!(
                        "from-source-at-commit",
                        source = &source,
                        commit = sources::Commit::short(&commit)
                    )
                };
                (name, from, icon_name, id)
            })
            .collect();
        if approved.is_empty() {
            return None;
        }
        approved.sort();
        let revoke = tr!("revoke");
        let rows = approved.into_iter().map(|(name, from, icon_name, id)| {
            let button = flat_button(
                None,
                Some(revoke.clone()),
                &revoke,
                self.told(Message::Revoke(id.clone())),
            );
            list_row(name)
                .subtitle(from)
                .prefix(applet_icon(&icon_name))
                .suffix(button)
                .key(id)
        });
        Some(
            section(tr!("approved-applets"))
                .description(tr!("programs-you-allowed-to-run-placing"))
                .contents(Some(card_list(rows)))
                .key("approved")
                .into(),
        )
    }
}

pub(super) fn unread_because(error: &ManifestError) -> String {
    match error {
        ManifestError::Unreadable { source, .. } => tr!(
            "its-manifest-cannot-be-read-error",
            error = &source.to_string()
        ),
        ManifestError::Missing { key, .. } => {
            tr!("its-manifest-has-no-key", key = key)
        }
        ManifestError::Id { id, .. } => {
            tr!("its-id-id-is-not-an", id = id)
        }
        ManifestError::Outside { exec, .. } => tr!("its-program-program-is-not-in", program = exec),
        ManifestError::Protocol { protocol, .. } => {
            tr!("it-is-written-for-protocol-protocol", protocol = protocol)
        }
    }
}

fn with_subfolders(folders: Vec<PathBuf>) -> Vec<PathBuf> {
    folders
        .into_iter()
        .flat_map(|folder| {
            let inside: Vec<PathBuf> = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            std::iter::once(folder).chain(inside)
        })
        .collect()
}
