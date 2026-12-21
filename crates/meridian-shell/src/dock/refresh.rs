//! What the dock shows, made again from the windows, the apps pinned and
//! the applets placed each time any of them change: the icons already
//! there kept, those that come faded in, and those that go faded out, a
//! window's picture that it comes back out of with its room kept a moment.

use std::{collections::HashMap, fmt::Write as _, time::Duration};

use meridian_applets::Placement;

use super::{
    APPLET_KEY, LAUNCHER_KEY, LINE_KEY, MINIMIZED_KEY, Message, PROGRAM_KEY, Row, SPACE_KEY,
    TRASH_KEY, WINDOW_KEY,
    items::{Item, Kind},
};
use crate::{
    apps::{self, Face},
    config,
    wayland::Window,
};

struct Wanted {
    key: String,
    app: Option<meridian_desktop::DesktopEntry>,
    pinned: bool,
    windows: Vec<u32>,
}

pub(super) fn here(windows: &[Window]) -> Vec<u32> {
    windows
        .iter()
        .filter(|window| {
            window
                .frame
                .is_none_or(|frame| frame.width > 0 && frame.height > 0)
        })
        .map(|window| window.id)
        .collect()
}

impl Row {
    /// The apps to show, pinned ones first, then the ones with windows in
    /// the order they came; and the minimized windows, in the order they
    /// were minimized. As set, only the pinned apps show, only the windows
    /// on the workspace shown count, and an app that cannot have another
    /// window goes while all its windows are minimized, pinned or not,
    /// when their pictures are on the dock to stand for it.
    fn wanted(&mut self, windows: &[Window]) -> (Vec<Wanted>, Vec<u32>) {
        let shown_here = here(windows);
        let windows: Vec<&Window> = if self.settings().current_workspace_only {
            windows
                .iter()
                .filter(|window| shown_here.contains(&window.id))
                .collect()
        } else {
            windows.iter().collect()
        };
        self.shown_here = shown_here;
        let mut wanted: Vec<Wanted> = Vec::new();
        let settling = self.shell.apps.settling();
        for id in apps::pinned() {
            if wanted.iter().any(|entry| entry.key == id) {
                continue;
            }
            if let Some(app) = resolve_pinned_app(crate::apps::find(&id), &self.row, &id, settling)
            {
                wanted.push(Wanted {
                    key: id,
                    app: Some(app),
                    pinned: true,
                    windows: Vec::new(),
                });
            }
        }
        let mut minimized: Vec<u32> = self
            .minimized_order
            .iter()
            .copied()
            .filter(|id| {
                windows
                    .iter()
                    .any(|window| window.id == *id && window.minimized)
            })
            .collect();
        // A dialog goes under the icon of the window it is over.
        let dialog = |window: &&Window| {
            window
                .parent
                .is_some_and(|parent| windows.iter().any(|other| other.id == parent))
        };
        for window in windows.iter().copied().filter(|window| !dialog(window)) {
            let app = resolve_window_app(
                self.shell.apps.for_app_id(&window.app_id),
                &self.row,
                window.id,
            );
            let mut key = app.as_ref().map_or_else(
                || format!("{WINDOW_KEY}{}", window.app_id),
                |app| app.id().to_owned(),
            );
            if app.is_none() && window.app_id.is_empty() {
                let _ = write!(key, "#{}", window.id);
            }
            let index = if let Some(index) = wanted.iter().position(|entry| entry.key == key) {
                index
            } else {
                wanted.push(Wanted {
                    key,
                    app,
                    pinned: false,
                    windows: Vec::new(),
                });
                wanted.len() - 1
            };
            wanted[index].windows.push(window.id);
            if window.minimized && !minimized.contains(&window.id) {
                minimized.push(window.id);
            }
        }
        if !self.settings().show_running_apps {
            wanted.retain(|entry| entry.pinned);
        }
        if self.has_applet("minimized") && self.settings().hide_minimized_apps {
            wanted.retain(|entry| {
                entry.windows.is_empty()
                    || !entry.windows.iter().all(|id| minimized.contains(id))
                    || entry
                        .app
                        .as_ref()
                        .is_some_and(crate::apps::opens_more_windows)
            });
        }
        (wanted, minimized)
    }

    pub(super) fn refresh(&mut self) {
        let windows = self.shell.wayland.windows();
        let (mut wanted, mut minimized) = self.wanted(&windows);
        self.minimized_order.clone_from(&minimized);
        let placements = self.placements();
        let placed: Vec<String> = placements
            .iter()
            .map(|placement| placement.instance.clone())
            .collect();
        self.follow_built_ins(&placed);
        self.follow_programs(&placed);
        let has = |kind: &str| placed.iter().any(|instance| instance == kind);
        if !has("apps") {
            wanted.clear();
        }
        // Without their pictures, minimized windows stay in their apps' icons.
        if !has("minimized") {
            minimized.clear();
        }
        let old: Vec<String> = self.row.iter().map(|item| item.key.clone()).collect();
        let mut shown: HashMap<String, Item> = std::mem::take(&mut self.row)
            .into_iter()
            .map(|item| (item.key.clone(), item))
            .collect();
        let coming = self.shown;
        let mut take = |key: String, kind: Kind| reclaim_item(&mut shown, key, kind, coming);
        let mut groups: Vec<(String, Vec<Item>)> = Vec::new();
        for Placement { lane, instance } in &placements {
            let mut group = match instance.as_str() {
                "show-apps" => vec![take(LAUNCHER_KEY.to_owned(), Kind::Launcher)],
                "trash" => vec![take(TRASH_KEY.to_owned(), Kind::Trash)],
                "apps" => std::mem::take(&mut wanted)
                    .into_iter()
                    .map(|entry| {
                        let mut item = take(entry.key, Kind::App);
                        item.app = entry.app;
                        item.pinned = entry.pinned;
                        item.windows = entry.windows;
                        item
                    })
                    .collect(),
                "minimized" => std::mem::take(&mut minimized)
                    .into_iter()
                    .map(|id| {
                        let mut item = take(format!("{MINIMIZED_KEY}{id}"), Kind::Minimized);
                        let app_id = windows
                            .iter()
                            .find(|window| window.id == id)
                            .map(|window| window.app_id.as_str())
                            .unwrap_or_default();
                        item.app = self.shell.apps.for_app_id(app_id).or(item.app);
                        item.windows = vec![id];
                        item
                    })
                    .collect(),
                "folders" => self
                    .folder_uris()
                    .into_iter()
                    .map(|uri| take(format!("{}{uri}", super::STACK_KEY), Kind::Stack))
                    .collect(),
                "drives" => super::devices::keys(&self.shell)
                    .into_iter()
                    .map(|key| take(key, Kind::Device))
                    .collect(),
                instance if meridian_applets::kind(instance) == "separator" => {
                    vec![take(format!("{LINE_KEY}{instance}"), Kind::Line)]
                }
                instance if meridian_applets::kind(instance) == "space" => {
                    let mut space = take(format!("{SPACE_KEY}{instance}"), Kind::Space);
                    space.wide = Some(self.space_width(instance));
                    vec![space]
                }
                instance if self.shows_built_in(instance) => {
                    vec![take(format!("{APPLET_KEY}{instance}"), Kind::Applet)]
                }
                instance if self.runs_program(instance) => {
                    vec![take(format!("{PROGRAM_KEY}{instance}"), Kind::Program)]
                }
                _ => Vec::new(),
            };
            for item in &mut group {
                item.lane = *lane;
            }
            groups.push((instance.clone(), group));
        }
        let goes_kept = |item: &Item| goes_kept(item, &windows);
        let kept = shown.values().any(goes_kept);
        let mut row = drawn_lines(groups, kept, &old, &mut shown);
        let leaving = keep_leaving(&mut row, &old, &mut shown, goes_kept);
        self.row = row;
        for item in &self.row {
            if !item.leaving {
                self.timers.remove(&format!("closed:{}", item.key));
            }
        }
        let row = &self.row;
        self.folders
            .retain(|key, _| row.iter().any(|item| item.key == *key));
        self.prune_device_state();
        self.close_later(leaving);
        self.show_row();
    }

    fn show_row(&mut self) {
        let keys: Vec<String> = self.row.iter().map(|item| item.key.clone()).collect();
        for key in keys {
            self.update_item(&key);
        }
        if !self.arriving && self.row.iter().any(|item| item.coming) {
            self.arriving = true;
            self.sender.send(Message::Arrived);
        }
        self.fit();
    }

    fn close_later(&mut self, leaving: Vec<String>) {
        let wait = close_delay_for(&config::get());
        if wait.is_zero() {
            for key in leaving {
                self.closed(&key);
            }
            return;
        }
        for key in leaving {
            if !self.timers.contains_key(&format!("closed:{key}")) {
                let timer = self.sender.after(wait, Message::Closed(key.clone()));
                self.timers.insert(format!("closed:{key}"), timer);
            }
        }
    }

    fn space_width(&self, instance: &str) -> f32 {
        meridian_applets::settings::SpaceWidth::of(&config::get(), instance).along(self.length())
    }

    pub(super) fn closed(&mut self, key: &str) {
        self.timers.remove(&format!("closed:{key}"));
        self.row.retain(|item| item.key != key || !item.leaving);
        if !self
            .row
            .iter()
            .any(|item| item.leaving && !matches!(item.kind, Kind::Line | Kind::Space))
        {
            self.row
                .retain(|item| !(item.leaving && matches!(item.kind, Kind::Line | Kind::Space)));
        }
        self.fit();
    }

    pub(super) fn update_item(&mut self, key: &str) {
        let Some(index) = self.row.iter().position(|item| item.key == key) else {
            return;
        };
        let item = &self.row[index];
        let windows = self.windows_of(item);
        let launcher_icon = self.launcher_icon();
        let trash_full = self.trash_full;
        let folder = self.folders.get(key).map(super::stack::Folder::shown);
        let device = (item.kind == Kind::Device)
            .then(|| super::devices::shown(&self.shell, key, self.device_op(key)))
            .flatten();
        let applet_name = (item.kind == Kind::Applet).then(|| self.applet_name(key));
        let program = (item.kind == Kind::Program)
            .then(|| self.program_shown(key))
            .flatten();
        let item = &mut self.row[index];
        match item.kind {
            Kind::Launcher => {
                item.face = launcher_icon;
                item.name = meridian_locale::tr!("show-apps");
            }
            Kind::Trash => {
                item.face = Face::Named(
                    if trash_full {
                        "user-trash-full"
                    } else {
                        "user-trash"
                    }
                    .to_owned(),
                );
                item.name = meridian_locale::tr!("trash");
            }
            Kind::Stack => {
                if let Some((face, name, badge)) = folder {
                    item.face = face;
                    item.name = name;
                    item.badge = badge;
                }
            }
            Kind::Device => {
                if let Some(shown) = device {
                    item.face = shown.face;
                    item.badge = shown.badge;
                    item.name = shown.name;
                    item.dimmed = shown.dimmed;
                    item.spinning = shown.spinning;
                }
            }
            Kind::App | Kind::Minimized => show_app(item, &windows),
            Kind::Applet => item.name = applet_name.unwrap_or_default(),
            Kind::Program => {
                if let Some(shown) = program {
                    item.face = shown.face;
                    item.gauge = shown.gauge;
                    item.name = shown.tooltip;
                    item.spoken = Some(shown.spoken);
                    item.attention = shown.urgent;
                }
            }
            Kind::Line | Kind::Space => {}
        }
        let watched = item.kind != Kind::Stack || self.folders.contains_key(key);
        // A window of an app waited for came.
        let came = item.launched.is_some_and(|launched| {
            launched.leaps.is_none() && item.windows.len() > launched.windows
        });
        if !watched {
            self.watch_folder(key);
        }
        if came {
            self.land_leap(key);
        }
    }

    pub(super) fn show_pictures(&mut self) {
        for index in 0..self.row.len() {
            if self.row[index].kind != Kind::Minimized {
                continue;
            }
            let picture = self
                .windows_of(&self.row[index])
                .into_iter()
                .next()
                .and_then(|window| window.preview);
            self.row[index].picture = picture;
        }
    }

    fn launcher_icon(&self) -> Face {
        let icon = self.settings().launcher_icon.clone();
        meridian_desktop::exec::path_of_uri(&icon).map_or(Face::Named(icon), Face::Picture)
    }
}

fn show_app(item: &mut Item, windows: &[Window]) {
    item.face = apps::face_of(item.app.as_ref(), windows);
    let app_name = item.app.as_ref().map(meridian_desktop::DesktopEntry::name);
    item.name = if item.kind == Kind::Minimized {
        let window = windows.first();
        item.picture = window.and_then(|window| window.preview.clone());
        window
            .map(|window| window.title.clone())
            .filter(|title| !title.is_empty())
            .or(app_name)
            .or_else(|| window.map(|window| window.app_id.clone()))
            .unwrap_or_default()
    } else {
        app_name
            .or_else(|| {
                windows.first().map(|window| {
                    if window.title.is_empty() {
                        window.app_id.clone()
                    } else {
                        window.title.clone()
                    }
                })
            })
            .unwrap_or_default()
    };
    item.running = !windows.is_empty() && item.kind != Kind::Minimized;
    item.focused = windows.iter().any(|window| window.activated);
    item.attention = windows.iter().any(|window| window.attention);
}

fn drawn_lines(
    groups: Vec<(String, Vec<Item>)>,
    kept: bool,
    old: &[String],
    shown: &mut HashMap<String, Item>,
) -> Vec<Item> {
    let mut row = Vec::new();
    let (mut after_one, mut waiting) = (false, None);
    let mut lines_going = Vec::new();
    let mut in_lane = None;
    for (instance, mut group) in groups {
        // Lines part groups within a part of the dock, not one part from
        // the next.
        let group_lane = group.first().map(|item| item.lane);
        if group_lane.is_some() && group_lane != in_lane {
            lines_going.extend(waiting.take());
            after_one = false;
            in_lane = group_lane;
        }
        if meridian_applets::kind(&instance) == "separator" {
            let line = group.pop();
            if after_one && waiting.is_none() {
                waiting = line;
            } else {
                lines_going.extend(line);
            }
            continue;
        }
        if group.iter().any(|item| !item.leaving) {
            row.extend(waiting.take());
            after_one = true;
        }
        row.extend(group);
    }
    lines_going.extend(waiting);
    for mut line in lines_going {
        if kept && old.contains(&line.key) {
            line.leaving = true;
            shown.insert(line.key.clone(), line);
        }
    }
    row
}

fn goes_kept(item: &Item, windows: &[Window]) -> bool {
    item.leaving
        || (item.kind == Kind::Minimized
            && item
                .windows
                .iter()
                .any(|id| windows.iter().any(|window| window.id == *id)))
}

fn keep_leaving(
    row: &mut Vec<Item>,
    old: &[String],
    shown: &mut HashMap<String, Item>,
    goes_kept: impl Fn(&Item) -> bool,
) -> Vec<String> {
    let leaving: Vec<String> = old
        .iter()
        .filter(|key| shown.get(*key).is_some_and(&goes_kept))
        .cloned()
        .collect();
    for key in &leaving {
        let Some(mut item) = shown.remove(key) else {
            continue;
        };
        let was = old.iter().position(|kept| kept == key).unwrap_or_default();
        let after = old[..was]
            .iter()
            .rev()
            .find_map(|before| row.iter().position(|item| item.key == *before));
        item.leaving = true;
        row.insert(after.map_or(0, |at| at + 1), item);
    }
    leaving
}

fn resolve_pinned_app(
    found: Option<meridian_desktop::DesktopEntry>,
    row: &[Item],
    id: &str,
    settling: bool,
) -> Option<meridian_desktop::DesktopEntry> {
    found.or_else(|| {
        settling.then(|| {
            row.iter()
                .find(|item| {
                    item.kind == Kind::App && item.pinned && !item.leaving && item.key == id
                })
                .and_then(|item| item.app.clone())
        })?
    })
}

fn resolve_window_app(
    found: Option<meridian_desktop::DesktopEntry>,
    row: &[Item],
    window_id: u32,
) -> Option<meridian_desktop::DesktopEntry> {
    found.or_else(|| {
        row.iter()
            .find(|item| {
                item.kind == Kind::App && !item.leaving && item.windows.contains(&window_id)
            })
            .and_then(|item| item.app.clone())
    })
}

fn reclaim_item(shown: &mut HashMap<String, Item>, key: String, kind: Kind, coming: bool) -> Item {
    if let Some(mut item) = shown.remove(&key) {
        item.leaving = false;
        return item;
    }
    let mut item = Item::new(kind, key);
    item.coming = coming;
    item
}

fn close_delay_for(motion: &meridian_config::groups::Motion) -> Duration {
    crate::motion::settles_for(motion, meridian_toolkit::Spring::SWIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_entry(id: &str, icon: &str) -> meridian_desktop::DesktopEntry {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(id);
        std::fs::write(
            &path,
            format!("[Desktop Entry]\nType=Application\nName=App\nIcon={icon}\nExec=app\n"),
        )
        .expect("write desktop entry");
        meridian_desktop::DesktopEntry::load(id.to_owned(), &path).expect("load desktop entry")
    }

    #[test]
    fn running_window_keeps_app_identity_on_transient_desktop_absence() {
        let entry = test_entry("org.example.Browser.desktop", "web-browser");
        let mut item = Item::new(Kind::App, entry.id().to_owned());
        item.app = Some(entry.clone());
        item.windows = vec![42];
        item.coming = false;

        let kept = resolve_window_app(None, &[item], 42).expect("running app preserved");
        assert_eq!(kept.id(), entry.id());
        assert_eq!(kept.icon(), entry.icon());
    }

    #[test]
    fn pinned_app_stays_while_settling_and_drops_once_settled() {
        let entry = test_entry("org.example.Pinned.desktop", "starred");
        let mut item = Item::new(Kind::App, entry.id().to_owned());
        item.app = Some(entry.clone());
        item.pinned = true;
        item.coming = false;
        let row = [item];

        let during_burst = resolve_pinned_app(None, &row, entry.id(), true);
        assert_eq!(
            during_burst
                .as_ref()
                .map(meridian_desktop::DesktopEntry::id),
            Some(entry.id()),
            "pinned item must stay while app catalog burst is still settling"
        );
        let after_settled = resolve_pinned_app(None, &row, entry.id(), false);
        assert_eq!(
            after_settled, None,
            "removed pinned app must drop once catalog has settled"
        );
    }

    #[test]
    fn reclaiming_returning_item_clears_leaving_without_retriggering_enter() {
        let mut item = Item::new(Kind::App, "org.example.App.desktop".to_owned());
        item.coming = false;
        item.leaving = true;
        let mut shown = HashMap::from([(item.key.clone(), item)]);

        let reclaimed = reclaim_item(
            &mut shown,
            "org.example.App.desktop".to_owned(),
            Kind::App,
            true,
        );
        assert!(!reclaimed.leaving, "returning item must not remain leaving");
        assert!(
            !reclaimed.coming,
            "existing item must not replay fade-in animation"
        );
    }

    #[test]
    fn close_delay_uses_full_swift_settle_and_zero_when_animations_off() {
        let normal = meridian_config::groups::Motion::default();
        let wait = close_delay_for(&normal);
        assert_eq!(
            wait,
            crate::motion::settles_for(&normal, meridian_toolkit::Spring::SWIFT)
        );
        assert!(wait > crate::motion::lingers_for(&normal, meridian_toolkit::Spring::QUICK));

        let off = meridian_config::groups::Motion {
            animations: false,
            ..meridian_config::groups::Motion::default()
        };
        assert_eq!(close_delay_for(&off), Duration::ZERO);
    }
}
