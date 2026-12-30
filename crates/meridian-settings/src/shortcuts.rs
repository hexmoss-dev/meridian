//! The shortcuts meridian takes before the focused window sees the keys.

mod dialogs;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use meridian_config::groups::{AppShortcut, CustomShortcut, Shortcuts as Kept};
use meridian_desktop::DesktopEntry;
use meridian_locale::{tr, tr_noop};
use meridian_toolkit::{
    Keystroke, Keysym, Modifiers, Sender, View, Widget, WidgetInput, WidgetLook, accelerator,
    card_list, label, list_row, section, sections,
};

use crate::{
    app_catalog::AppCatalog,
    applets::flat_button,
    config,
    rows::row_button,
    window::{Message as Shown, Page, Preload, Ui},
};

struct Action {
    key: &'static str,
    title: &'static str,
    group: &'static str,
    subtitle: Option<&'static str>,
}

const fn action(key: &'static str, title: &'static str, group: &'static str) -> Action {
    Action {
        key,
        title,
        group,
        subtitle: None,
    }
}

const ACTIONS: [Action; 70] = [
    action("close", tr_noop!("close-window"), "windows"),
    action("switch-applications", tr_noop!("switch-windows"), "windows"),
    action(
        "switch-applications-backward",
        tr_noop!("switch-windows-backwards"),
        "windows",
    ),
    action(
        "switch-group",
        tr_noop!("switch-windows-of-an-app"),
        "windows",
    ),
    action(
        "switch-group-backward",
        tr_noop!("switch-windows-of-an-app-backwards"),
        "windows",
    ),
    action("minimize", tr_noop!("minimize-window"), "windows"),
    action("maximize", tr_noop!("maximize-window"), "windows"),
    action("unmaximize", tr_noop!("restore-window"), "windows"),
    action("tile-left", tr_noop!("tile-window-left"), "windows"),
    action("tile-right", tr_noop!("tile-window-right"), "windows"),
    action(
        "toggle-maximized",
        tr_noop!("maximize-or-restore-window"),
        "windows",
    ),
    action(
        "toggle-fullscreen",
        tr_noop!("fullscreen-or-restore-window"),
        "windows",
    ),
    action(
        "switch-to-workspace-left",
        tr_noop!("switch-to-left-workspace"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-right",
        tr_noop!("switch-to-right-workspace"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-1",
        tr_noop!("switch-to-workspace-1"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-2",
        tr_noop!("switch-to-workspace-2"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-3",
        tr_noop!("switch-to-workspace-3"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-4",
        tr_noop!("switch-to-workspace-4"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-5",
        tr_noop!("switch-to-workspace-5"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-6",
        tr_noop!("switch-to-workspace-6"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-7",
        tr_noop!("switch-to-workspace-7"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-8",
        tr_noop!("switch-to-workspace-8"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-9",
        tr_noop!("switch-to-workspace-9"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-10",
        tr_noop!("switch-to-workspace-10"),
        "workspaces",
    ),
    action(
        "switch-to-workspace-last",
        tr_noop!("switch-to-last-workspace"),
        "workspaces",
    ),
    action(
        "move-to-workspace-left",
        tr_noop!("move-window-to-left-workspace"),
        "workspaces",
    ),
    action(
        "move-to-workspace-right",
        tr_noop!("move-window-to-right-workspace"),
        "workspaces",
    ),
    action(
        "move-to-workspace-1",
        tr_noop!("move-window-to-workspace-1"),
        "workspaces",
    ),
    action(
        "move-to-workspace-2",
        tr_noop!("move-window-to-workspace-2"),
        "workspaces",
    ),
    action(
        "move-to-workspace-3",
        tr_noop!("move-window-to-workspace-3"),
        "workspaces",
    ),
    action(
        "move-to-workspace-4",
        tr_noop!("move-window-to-workspace-4"),
        "workspaces",
    ),
    action(
        "move-to-workspace-5",
        tr_noop!("move-window-to-workspace-5"),
        "workspaces",
    ),
    action(
        "move-to-workspace-6",
        tr_noop!("move-window-to-workspace-6"),
        "workspaces",
    ),
    action(
        "move-to-workspace-7",
        tr_noop!("move-window-to-workspace-7"),
        "workspaces",
    ),
    action(
        "move-to-workspace-8",
        tr_noop!("move-window-to-workspace-8"),
        "workspaces",
    ),
    action(
        "move-to-workspace-9",
        tr_noop!("move-window-to-workspace-9"),
        "workspaces",
    ),
    action(
        "move-to-workspace-10",
        tr_noop!("move-window-to-workspace-10"),
        "workspaces",
    ),
    action(
        "move-to-workspace-last",
        tr_noop!("move-window-to-last-workspace"),
        "workspaces",
    ),
    action(
        "scratchpad",
        tr_noop!("show-or-hide-the-scratchpad"),
        "workspaces",
    ),
    action(
        "move-to-scratchpad",
        tr_noop!("move-window-to-or-from-the"),
        "workspaces",
    ),
    action(
        "switch-input-source",
        tr_noop!("next-input-source"),
        "typing",
    ),
    action(
        "switch-input-source-backward",
        tr_noop!("previous-input-source"),
        "typing",
    ),
    action("terminal", tr_noop!("open-terminal"), "system"),
    action("home-folder", tr_noop!("open-home-folder"), "system"),
    action("lock-screen", tr_noop!("lock-screen"), "system"),
    Action {
        subtitle: Some(tr_noop!("pressing-super-alone-shows-it-too")),
        ..action("overview", tr_noop!("show-the-overview"), "system")
    },
    action("show-desktop", tr_noop!("show-the-desktop"), "system"),
    Action {
        subtitle: Some(tr_noop!("from-a-window-that-has-every")),
        ..action(
            "restore-shortcuts",
            tr_noop!("take-back-shortcuts"),
            "system",
        )
    },
    action("show-apps", tr_noop!("show-the-apps"), "system"),
    action("search", tr_noop!("search"), "system"),
    action("screenshot", tr_noop!("take-a-screenshot-2"), "system"),
    action(
        "screenshot-screen",
        tr_noop!("take-a-screenshot-of-the-screen"),
        "system",
    ),
    action(
        "screenshot-window",
        tr_noop!("take-a-screenshot-of-a-window"),
        "system",
    ),
    action("record-screen", tr_noop!("record-the-screen"), "system"),
    action(
        "clipboard-history",
        tr_noop!("show-the-clipboard-history"),
        "system",
    ),
    action("emoji-picker", tr_noop!("pick-an-emoji"), "system"),
    action(
        "pick-color",
        tr_noop!("pick-a-colour-on-the-screen"),
        "system",
    ),
    action(
        "performance-overlay",
        tr_noop!("show-frame-rate-and-delays"),
        "system",
    ),
    action(
        "toggle-style",
        tr_noop!("switch-between-light-and-dark"),
        "system",
    ),
    action("volume-up", tr_noop!("volume-up"), "media"),
    action("volume-down", tr_noop!("volume-down"), "media"),
    action("volume-mute", tr_noop!("mute"), "media"),
    action("mic-mute", tr_noop!("mute-microphone"), "media"),
    action("play-pause", tr_noop!("play-or-pause"), "media"),
    action("media-pause", tr_noop!("pause-playback"), "media"),
    action("media-stop", tr_noop!("stop-playback"), "media"),
    action("next-track", tr_noop!("next-track"), "media"),
    action("previous-track", tr_noop!("previous-track"), "media"),
    action("brightness-up", tr_noop!("brightness-up"), "media"),
    action("brightness-down", tr_noop!("brightness-down"), "media"),
];

const GROUPS: [(&str, &str); 5] = [
    ("windows", tr_noop!("windows")),
    ("workspaces", tr_noop!("workspaces")),
    ("typing", tr_noop!("typing")),
    ("system", tr_noop!("system")),
    ("media", tr_noop!("sound-media-and-brightness")),
];

/// What a shortcut can belong to: an action of [`ACTIONS`], the custom
/// shortcut at an index of custom-shortcuts, or the app's shortcut at an
/// index of app-shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    Action(usize),
    Custom(usize),
    App(usize),
}

#[derive(Clone)]
pub(super) struct Taken {
    pub(super) accelerator: String,
    pub(super) holder: Holder,
}

pub(super) struct Recording {
    pub(super) target: Holder,
    pub(super) taken: Option<Taken>,
}

pub(super) struct Editing {
    pub(super) index: Option<usize>,
    pub(super) name: String,
    pub(super) command: String,
}

#[derive(Clone)]
pub enum Message {
    Record(Holder),
    Replace,
    Reset,
    CloseRecording,
    Edit(Option<usize>),
    Name(String),
    Command(String),
    Save,
    CloseEditing,
    RemoveCustom(usize),
    RemoveCustomNow(usize, CustomShortcut),
    RemoveApp(usize),
    RemoveAppNow(usize, String, String),
    AllowDeniedApp(String),
    AppNames(Rc<HashMap<String, String>>),
}

struct Shortcuts {
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    app_names: Rc<HashMap<String, String>>,
    recording: Option<Recording>,
    editing: Option<Editing>,
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let catalog = preload.apps();
    let app_names = catalog
        .cached()
        .map(|entries| Rc::new(map_app_names(&entries)))
        .unwrap_or_default();
    let page = Shortcuts {
        sender: sender.clone(),
        catalog,
        app_names,
        recording: None,
        editing: None,
    };
    if page.app_names.is_empty() {
        page.load_app_names();
    }
    Box::new(page)
}

impl Shortcuts {
    fn load_app_names(&self) {
        let sender = self.sender.clone();
        self.catalog.get(move |entries| {
            sender.send(Shown::Shortcuts(Message::AppNames(Rc::new(map_app_names(
                &entries,
            )))));
        });
    }

    fn app_name(&self, app_id: &str) -> String {
        let trimmed = app_id.strip_suffix(".desktop").unwrap_or(app_id);
        self.app_names
            .get(app_id)
            .or_else(|| self.app_names.get(trimmed))
            .cloned()
            .unwrap_or_else(|| app_id.to_owned())
    }
    fn actions() -> impl Iterator<Item = (usize, &'static Action)> {
        ACTIONS.iter().enumerate()
    }

    fn accelerators_of(holder: Holder) -> Vec<String> {
        accelerators_in(&config::get::<Kept>(), holder)
    }

    fn set_accelerators(holder: Holder, accelerators: &[String]) {
        let accelerators = accelerators.to_vec();
        config::change::<Kept>(move |kept| apply_accelerators(kept, holder, &accelerators));
    }

    fn title_of(holder: Holder) -> String {
        match holder {
            Holder::Action(index) => tr!(ACTIONS[index].title),
            Holder::Custom(index) => Self::custom_shortcuts()
                .get(index)
                .map(|shortcut| shortcut.title().to_owned())
                .unwrap_or_default(),
            Holder::App(index) => Self::app_shortcuts()
                .get(index)
                .map(|shortcut| shortcut.description.clone())
                .unwrap_or_default(),
        }
    }

    fn custom_shortcuts() -> Vec<CustomShortcut> {
        config::get::<Kept>().custom
    }

    fn set_custom_shortcuts(shortcuts: &[CustomShortcut]) {
        let shortcuts = shortcuts.to_vec();
        config::change::<Kept>(move |kept| kept.custom = shortcuts);
    }

    fn app_shortcuts() -> Vec<AppShortcut> {
        config::get::<Kept>().apps
    }

    fn holder_of(accelerator: &str, except: Holder) -> Option<Holder> {
        let holds = |holder: Holder| {
            holder != except
                && Self::accelerators_of(holder)
                    .iter()
                    .any(|candidate| accelerator::same(candidate, accelerator))
        };
        let actions = Self::actions().map(|(index, _)| Holder::Action(index));
        let custom = (0..Self::custom_shortcuts().len()).map(Holder::Custom);
        let apps = (0..Self::app_shortcuts().len()).map(Holder::App);
        actions
            .chain(custom)
            .chain(apps)
            .find(|holder| holds(*holder))
    }

    fn restore_shortcut() -> Option<String> {
        config::get::<Kept>()
            .of("restore-shortcuts")
            .into_iter()
            .next()
    }

    fn record(&mut self, accelerator: &str) {
        let Some(target) = self.recording.as_ref().map(|recording| recording.target) else {
            return;
        };
        match Self::holder_of(accelerator, target) {
            None => {
                Self::set_accelerators(target, &[accelerator.to_owned()]);
                self.recording = None;
            }
            Some(holder) => {
                if let Some(recording) = &mut self.recording {
                    recording.taken = Some(Taken {
                        accelerator: accelerator.to_owned(),
                        holder,
                    });
                }
            }
        }
    }

    fn struck(&mut self, keystroke: &Keystroke) {
        if !keystroke.pressed {
            return;
        }
        let held = shortcut_modifiers(keystroke.modifiers);
        let bare = held == Modifiers::default();
        if bare && keystroke.keysym == Keysym::Escape {
            self.recording = None;
            return;
        }
        if bare && keystroke.keysym == Keysym::BackSpace {
            if let Some(recording) = self.recording.take() {
                Self::set_accelerators(recording.target, &[]);
            }
            return;
        }
        // A key that types something would stop typing it.
        let shifted_at_most = !held.control && !held.alt && !held.logo;
        if shifted_at_most
            && keystroke
                .keysym
                .key_char()
                .is_some_and(|typed| !typed.is_control())
        {
            return;
        }
        if let Some(accelerator) = accelerator::of(keystroke) {
            self.record(&accelerator);
        }
    }

    fn action_row(index: usize, action: &Action) -> View<Shown> {
        let subtitle = action
            .subtitle
            .map(|subtitle| tr!(subtitle))
            .unwrap_or_default();
        list_row(tr!(action.title))
            .subtitle(subtitle)
            .suffix(keycaps(&Self::accelerators_of(Holder::Action(index))))
            .on_press(Shown::Shortcuts(Message::Record(Holder::Action(index))))
            .key(action.key)
            .into()
    }

    fn custom_group() -> View<Shown> {
        let rows: Vec<View<Shown>> = Self::custom_shortcuts()
            .into_iter()
            .enumerate()
            .map(|(index, shortcut)| {
                let subtitle = if shortcut.name.is_empty() {
                    String::new()
                } else {
                    shortcut.command.clone()
                };
                list_row(shortcut.title())
                    .subtitle(subtitle)
                    .suffix(keycaps(&Self::accelerators_of(Holder::Custom(index))))
                    .suffix(row_button(
                        "document-edit-symbolic",
                        &tr!("edit"),
                        Shown::Shortcuts(Message::Edit(Some(index))),
                    ))
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("remove"),
                        Shown::Shortcuts(Message::RemoveCustom(index)),
                    ))
                    .on_press(Shown::Shortcuts(Message::Record(Holder::Custom(index))))
                    .key(("custom", index))
            })
            .map(Into::into)
            .collect();
        let add = flat_button(
            Some("list-add-symbolic"),
            None,
            &tr!("add-shortcut"),
            Shown::Shortcuts(Message::Edit(None)),
        )
        .key("add");
        section(tr!("custom-shortcuts"))
            .description(tr!("run-a-command-of-your-own"))
            .suffix(add)
            .contents((!rows.is_empty()).then(|| card_list(rows)))
            .key("custom")
            .into()
    }

    fn apps_group(&self) -> Option<View<Shown>> {
        self.apps_group_in(&config::get::<Kept>())
    }

    fn apps_group_in(&self, kept: &Kept) -> Option<View<Shown>> {
        let mut rows: Vec<View<Shown>> = kept
            .apps
            .iter()
            .enumerate()
            .map(|(index, shortcut)| {
                list_row(shortcut.description.clone())
                    .subtitle(self.app_name(&shortcut.app_id))
                    .suffix(keycaps(&accelerators_in(kept, Holder::App(index))))
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("remove"),
                        Shown::Shortcuts(Message::RemoveApp(index)),
                    ))
                    .on_press(Shown::Shortcuts(Message::Record(Holder::App(index))))
                    .key(("app", index))
                    .into()
            })
            .collect();
        let mut seen_denied = HashSet::new();
        for (index, app_id) in kept.denied_apps.iter().enumerate() {
            if app_id.is_empty() || !seen_denied.insert(app_id.as_str()) {
                continue;
            }
            rows.push(
                list_row(self.app_name(app_id))
                    .subtitle(tr!("global-shortcuts-declined"))
                    .suffix(
                        meridian_toolkit::button(tr!("reset"))
                            .on_press(Shown::Shortcuts(Message::AllowDeniedApp(app_id.clone())))
                            .key("reset"),
                    )
                    .key(("denied-app", index))
                    .into(),
            );
        }
        (!rows.is_empty()).then(|| {
            section(tr!("apps"))
                .description(tr!("shortcuts-apps-were-allowed-to-have"))
                .rows(rows)
                .key("apps")
                .into()
        })
    }

    fn recording_dialog(recording: &Recording) -> View<Shown> {
        // A custom or an app's shortcut has no default to go back to.
        let customized = match recording.target {
            Holder::Action(index) => config::get::<Kept>().is_set(ACTIONS[index].key),
            Holder::Custom(_) | Holder::App(_) => false,
        };
        let title = Self::title_of(recording.target);
        let taken_title = recording
            .taken
            .as_ref()
            .map(|taken| Self::title_of(taken.holder));
        dialogs::recording_dialog(recording, customized, title, taken_title)
    }

    fn start_editing(&mut self, index: Option<usize>) {
        let shortcuts = Self::custom_shortcuts();
        let editing = index.and_then(|index| shortcuts.get(index).map(|shown| (index, shown)));
        self.editing = Some(match editing {
            Some((index, shortcut)) => Editing {
                index: Some(index),
                name: shortcut.name.clone(),
                command: shortcut.command.clone(),
            },
            None => Editing {
                index: None,
                name: String::new(),
                command: String::new(),
            },
        });
    }

    fn save_editing(&mut self) {
        let Some(editing) = self
            .editing
            .take_if(|editing| !editing.command.trim().is_empty())
        else {
            return;
        };
        let mut shortcuts = Self::custom_shortcuts();
        let (name, command) = (
            editing.name.trim().to_owned(),
            editing.command.trim().to_owned(),
        );
        let added = if let Some(shortcut) = editing.index.and_then(|index| shortcuts.get_mut(index))
        {
            shortcut.name = name;
            shortcut.command = command;
            None
        } else {
            shortcuts.push(CustomShortcut {
                name,
                command,
                accelerator: String::new(),
            });
            Some(shortcuts.len() - 1)
        };
        Self::set_custom_shortcuts(&shortcuts);
        // A new one is no use until it has a shortcut.
        if let Some(added) = added {
            self.recording = Some(Recording {
                target: Holder::Custom(added),
                taken: None,
            });
        }
    }

    fn confirm_remove_custom(&self, index: usize) {
        self.confirm_remove_custom_in(&config::get::<Kept>(), index);
    }

    fn confirm_remove_custom_in(&self, kept: &Kept, index: usize) {
        let Some(shortcut) = kept.custom.get(index) else {
            return;
        };
        let asked = dialogs::remove_custom_prompt(index, shortcut);
        self.sender.send(Shown::Ask(Rc::new(asked)));
    }

    fn confirm_remove_app(&self, index: usize) {
        self.confirm_remove_app_in(&config::get::<Kept>(), index);
    }

    fn confirm_remove_app_in(&self, kept: &Kept, index: usize) {
        let Some(shortcut) = kept.apps.get(index) else {
            return;
        };
        let app_name = self.app_name(&shortcut.app_id);
        let asked = dialogs::remove_app_prompt(index, shortcut, &app_name);
        self.sender.send(Shown::Ask(Rc::new(asked)));
    }

    fn remove_custom_now(index: usize, expected: &CustomShortcut) {
        let expected = expected.clone();
        config::change::<Kept>(move |kept| {
            remove_custom_in(kept, index, &expected);
        });
    }

    fn remove_app_now(index: usize, app_id: &str, id: &str) {
        let (app_id, id) = (app_id.to_owned(), id.to_owned());
        config::change::<Kept>(move |kept| {
            remove_app_in(kept, index, &app_id, &id);
        });
    }

    fn allow_denied_app(app_id: &str) {
        let app_id = app_id.to_owned();
        config::change::<Kept>(move |kept| {
            allow_denied_app_in(kept, &app_id);
        });
    }
}

impl Page for Shortcuts {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Shortcuts(message) => message,
            Shown::Struck(keystroke) if self.recording.is_some() => {
                self.struck(keystroke);
                return;
            }
            &Shown::ShortcutsTakenBack(held) => {
                // Meridian keeps them until the window is focused again, so
                // while this one waits on Replace, any other shortcut pressed
                // is meridian's.
                if self.recording.is_some()
                    && let Some(restore) = Self::restore_shortcut()
                    && accelerator::modifiers(&restore) == Some(shortcut_modifiers(held))
                {
                    self.record(&restore);
                }
                return;
            }
            Shown::Escape if self.editing.is_some() => &Message::CloseEditing,
            _ => return,
        };
        match message {
            &Message::Record(target) => {
                self.recording = Some(Recording {
                    target,
                    taken: None,
                });
            }
            Message::Replace => {
                if let Some((
                    target,
                    Taken {
                        accelerator,
                        holder,
                    },
                )) = self
                    .recording
                    .as_mut()
                    .and_then(|recording| Some((recording.target, recording.taken.take()?)))
                {
                    // Release the prior holder and bind the target in one atomic write so
                    // compositor and portal watchers never observe a half-applied state.
                    config::change::<Kept>(move |kept| {
                        replace_accelerator(kept, holder, target, &accelerator);
                    });
                    self.recording = None;
                }
            }
            Message::Reset => {
                if let Some(Recording {
                    target: Holder::Action(index),
                    ..
                }) = self.recording.take()
                {
                    config::change::<Kept>(move |kept| {
                        kept.actions.remove(ACTIONS[index].key);
                    });
                }
            }
            Message::CloseRecording => self.recording = None,
            &Message::Edit(index) => self.start_editing(index),
            Message::Name(text) => {
                if let Some(editing) = &mut self.editing {
                    editing.name.clone_from(text);
                }
            }
            Message::Command(text) => {
                if let Some(editing) = &mut self.editing {
                    editing.command.clone_from(text);
                }
            }
            Message::Save => self.save_editing(),
            Message::CloseEditing => self.editing = None,
            &Message::RemoveCustom(index) => self.confirm_remove_custom(index),
            Message::RemoveCustomNow(index, expected) => Self::remove_custom_now(*index, expected),
            &Message::RemoveApp(index) => self.confirm_remove_app(index),
            Message::RemoveAppNow(index, app_id, id) => Self::remove_app_now(*index, app_id, id),
            Message::AllowDeniedApp(app_id) => Self::allow_denied_app(app_id),
            Message::AppNames(names) => self.app_names = Rc::clone(names),
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let mut groups: Vec<View<Shown>> = GROUPS
            .iter()
            .filter_map(|&(id, title)| {
                let rows: Vec<View<Shown>> = Self::actions()
                    .filter(|(_, action)| action.group == id)
                    .map(|(index, action)| Self::action_row(index, action))
                    .collect();
                (!rows.is_empty()).then(|| section(tr!(title)).rows(rows).key(id))
            })
            .map(Into::into)
            .collect();
        groups.push(Self::custom_group());
        groups.extend(self.apps_group());
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        if let Some(recording) = &self.recording {
            return Some(Self::recording_dialog(recording));
        }
        let editing = self.editing.as_ref()?;
        Some(dialogs::editing_dialog(ui, editing))
    }

    fn keeps_keys(&self) -> bool {
        self.recording.is_some()
    }
}

fn accelerators_in(kept: &Kept, holder: Holder) -> Vec<String> {
    match holder {
        Holder::Action(index) => kept.of(ACTIONS[index].key),
        Holder::Custom(index) => kept
            .custom
            .get(index)
            .filter(|shortcut| !shortcut.accelerator.is_empty())
            .map(|shortcut| shortcut.accelerator.clone())
            .into_iter()
            .collect(),
        Holder::App(index) => kept
            .apps
            .get(index)
            .filter(|shortcut| !shortcut.accelerator.is_empty())
            .map(|shortcut| shortcut.accelerator.clone())
            .into_iter()
            .collect(),
    }
}

fn apply_accelerators(kept: &mut Kept, holder: Holder, accelerators: &[String]) {
    let first = accelerators.first().cloned().unwrap_or_default();
    match holder {
        Holder::Action(index) => kept.set(ACTIONS[index].key, accelerators.to_vec()),
        Holder::Custom(index) => {
            if let Some(shortcut) = kept.custom.get_mut(index) {
                shortcut.accelerator = first;
            }
        }
        Holder::App(index) => {
            if let Some(shortcut) = kept.apps.get_mut(index) {
                shortcut.accelerator = first;
            }
        }
    }
}

fn replace_accelerator(kept: &mut Kept, from: Holder, to: Holder, accelerator: &str) {
    let remaining: Vec<String> = accelerators_in(kept, from)
        .into_iter()
        .filter(|candidate| !accelerator::same(candidate, accelerator))
        .collect();
    apply_accelerators(kept, from, &remaining);
    apply_accelerators(kept, to, &[accelerator.to_owned()]);
}

fn remove_custom_in(kept: &mut Kept, index: usize, expected: &CustomShortcut) -> bool {
    let position = kept
        .custom
        .get(index)
        .filter(|shortcut| *shortcut == expected)
        .map(|_| index)
        .or_else(|| kept.custom.iter().position(|shortcut| shortcut == expected));
    let Some(position) = position else {
        return false;
    };
    kept.custom.remove(position);
    true
}

fn remove_app_in(kept: &mut Kept, index: usize, app_id: &str, id: &str) -> bool {
    let matches = |shortcut: &AppShortcut| shortcut.app_id == app_id && shortcut.id == id;
    let position = kept
        .apps
        .get(index)
        .filter(|shortcut| matches(shortcut))
        .map(|_| index)
        .or_else(|| kept.apps.iter().position(matches));
    let Some(position) = position else {
        return false;
    };
    kept.apps.remove(position);
    true
}

fn allow_denied_app_in(kept: &mut Kept, app_id: &str) -> bool {
    let before = kept.denied_apps.len();
    kept.denied_apps.retain(|existing| existing != app_id);
    kept.denied_apps.len() != before
}

const fn shortcut_modifiers(held: Modifiers) -> Modifiers {
    Modifiers {
        shift: held.shift,
        control: held.control,
        alt: held.alt,
        logo: held.logo,
        caps_lock: false,
        num_lock: false,
        altgr: false,
    }
}

fn map_app_names(entries: &[DesktopEntry]) -> HashMap<String, String> {
    let mut names = HashMap::with_capacity(entries.len() * 2);
    for entry in entries {
        let name = entry.name();
        names.insert(entry.id().to_owned(), name.clone());
        names.insert(entry.app_id().to_owned(), name);
    }
    names
}

/// The keys of the shortcuts `accelerator::listed` picks, so a row keeps room
/// for its title, each in a cap; Disabled for none.
fn keycaps(accelerators: &[String]) -> View<Shown> {
    if accelerator::listed(accelerators).is_empty() {
        return label(tr!("disabled"))
            .opacity(meridian_toolkit::style::DIM)
            .into();
    }
    meridian_toolkit::keycaps(accelerators)
}

#[cfg(test)]
mod tests;
