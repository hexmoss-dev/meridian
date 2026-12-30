use std::{collections::HashMap, rc::Rc};

use meridian_locale::tr;
use meridian_toolkit::{
    Answer, Context, View,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;
use crate::window::Asked;

struct Empty;
impl Component for Empty {
    type Message = Shown;
    fn update(&mut self, _: Shown) {}
    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

struct ConfirmHarness {
    page: Shortcuts,
    kept: Kept,
    asked: Option<Rc<Asked>>,
}

impl ConfirmHarness {
    fn new(sender: Sender<Shown>, kept: Kept, app_names: HashMap<String, String>) -> Self {
        Self {
            page: Shortcuts {
                sender,
                catalog: AppCatalog::new(),
                app_names: Rc::new(app_names),
                recording: None,
                editing: None,
            },
            kept,
            asked: None,
        }
    }
}

impl Component for ConfirmHarness {
    type Message = Shown;

    fn update(&mut self, message: Shown) {
        match message {
            Shown::Ask(asked) => self.asked = Some(asked),
            Shown::Escape => self.asked = None,
            Shown::Answer(at) => {
                if let Some(asked) = self.asked.take()
                    && let Some(reply) = asked.answers.get(at)
                {
                    let follow = (reply.told)("");
                    self.update(follow);
                }
            }
            Shown::Shortcuts(Message::RemoveCustom(index)) => {
                self.page.confirm_remove_custom_in(&self.kept, index);
            }
            Shown::Shortcuts(Message::RemoveCustomNow(index, expected)) => {
                remove_custom_in(&mut self.kept, index, &expected);
            }
            Shown::Shortcuts(Message::RemoveApp(index)) => {
                self.page.confirm_remove_app_in(&self.kept, index);
            }
            Shown::Shortcuts(Message::RemoveAppNow(index, app_id, id)) => {
                remove_app_in(&mut self.kept, index, &app_id, &id);
            }
            _ => {}
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        let body: View<Shown> =
            match &self.asked {
                Some(asked) => {
                    meridian_toolkit::alert(asked.heading.clone())
                        .body(asked.body.clone())
                        .answers(asked.answers.iter().enumerate().map(|(at, reply)| {
                            (reply.label.clone(), reply.look, Shown::Answer(at))
                        }))
                        .into()
                }
                None => meridian_toolkit::empty(),
            };
        vec![window("shortcuts-confirm", WindowOptions::default(), body)]
    }
}

#[test]
fn shortcuts_resolves_app_names_from_cached_map_without_disk_lookup() {
    let driver = Driver::new(|_| Empty);
    let mut page = Shortcuts {
        sender: driver.sender(),
        catalog: AppCatalog::new(),
        app_names: Rc::default(),
        recording: None,
        editing: None,
    };
    assert_eq!(page.app_name("org.example.Demo"), "org.example.Demo");

    let ui = Ui::default();
    let names = HashMap::from([
        ("org.example.Demo.desktop".to_owned(), "Demo App".to_owned()),
        ("org.example.Demo".to_owned(), "Demo App".to_owned()),
    ]);
    page.update(&ui, &Shown::Shortcuts(Message::AppNames(Rc::new(names))));
    assert_eq!(page.app_name("org.example.Demo"), "Demo App");
    assert_eq!(page.app_name("org.example.Demo.desktop"), "Demo App");
}

#[test]
fn replace_accelerator_moves_chord_atomically_between_holders() {
    let minimize_index = ACTIONS
        .iter()
        .position(|action| action.key == "minimize")
        .expect("minimize action");
    let mut kept = Kept {
        apps: vec![
            AppShortcut {
                app_id: "org.example.Pulse".to_owned(),
                id: "play".to_owned(),
                description: "Play / Restart".to_owned(),
                accelerator: String::new(),
            },
            AppShortcut {
                app_id: "org.example.Pulse".to_owned(),
                id: "pause".to_owned(),
                description: "Pause / Unpause".to_owned(),
                accelerator: "<Control><Alt>p".to_owned(),
            },
        ],
        ..Kept::default()
    };

    // Moving a desktop action's chord to an app shortcut updates both in one mutation.
    replace_accelerator(
        &mut kept,
        Holder::Action(minimize_index),
        Holder::App(0),
        "<Super>h",
    );
    assert_eq!(kept.of("minimize"), Vec::<String>::new());
    assert_eq!(kept.apps[0].accelerator, "<Super>h");

    // Moving one app shortcut's chord to another app shortcut updates both in one mutation.
    replace_accelerator(&mut kept, Holder::App(1), Holder::App(0), "<Control><Alt>p");
    assert_eq!(kept.apps[1].accelerator, "");
    assert_eq!(kept.apps[0].accelerator, "<Control><Alt>p");
}

#[test]
fn removing_custom_shortcut_requires_confirmation_and_supports_cancel_escape_and_confirm() {
    let files = CustomShortcut {
        name: "Files".to_owned(),
        command: "my-files".to_owned(),
        accelerator: "<Super>n".to_owned(),
    };
    let top = CustomShortcut {
        name: String::new(),
        command: "foot -e htop".to_owned(),
        accelerator: String::new(),
    };
    let kept = Kept {
        custom: vec![files.clone(), top.clone()],
        ..Kept::default()
    };
    let mut driver = Driver::new(move |sender| ConfirmHarness::new(sender, kept, HashMap::new()));

    // Requesting removal opens the alert naming the shortcut without deleting it.
    driver.send(Shown::Shortcuts(Message::RemoveCustom(0)));
    let heading = tr!("remove-shortcut", shortcut = "Files");
    assert!(driver.shows(&heading));
    assert!(driver.shows(&tr!("remove-custom-shortcut-body")));
    assert_eq!(driver.with(|h| h.kept.custom.len()), 2);
    assert!(driver.with(|h| {
        h.asked
            .as_ref()
            .is_some_and(|asked| asked.answers[1].look == Answer::Destructive)
    }));

    // Cancel closes the alert and preserves both custom shortcuts.
    driver.press(&tr!("cancel"));
    assert!(driver.with(|h| h.asked.is_none()));
    assert_eq!(
        driver.with(|h| h.kept.custom.clone()),
        vec![files.clone(), top.clone()]
    );

    // Escape closes the alert and preserves the unnamed shortcut (named by command).
    driver.send(Shown::Shortcuts(Message::RemoveCustom(1)));
    assert!(driver.shows(&tr!("remove-shortcut", shortcut = "foot -e htop")));
    driver.send(Shown::Escape);
    assert!(driver.with(|h| h.asked.is_none()));
    assert_eq!(
        driver.with(|h| h.kept.custom.clone()),
        vec![files, top.clone()]
    );

    // Confirming Remove deletes only the targeted custom shortcut.
    driver.send(Shown::Shortcuts(Message::RemoveCustom(0)));
    driver.press(&tr!("remove"));
    assert!(driver.with(|h| h.asked.is_none()));
    assert_eq!(driver.with(|h| h.kept.custom.clone()), vec![top]);
}

#[test]
fn removing_app_shortcut_requires_confirmation_and_supports_cancel_escape_and_confirm() {
    let mute = AppShortcut {
        app_id: "org.example.Talk".to_owned(),
        id: "mute".to_owned(),
        description: "Mute".to_owned(),
        accelerator: "<Control><Alt>m".to_owned(),
    };
    let kept = Kept {
        apps: vec![mute.clone()],
        ..Kept::default()
    };
    let names = HashMap::from([("org.example.Talk".to_owned(), "Talk".to_owned())]);
    let mut driver = Driver::new(move |sender| ConfirmHarness::new(sender, kept, names));

    // Requesting removal opens the alert naming the shortcut and resolved app without deleting.
    driver.send(Shown::Shortcuts(Message::RemoveApp(0)));
    assert!(driver.shows(&tr!("remove-shortcut", shortcut = "Mute")));
    assert!(driver.shows(&tr!("remove-app-shortcut-body", app = "Talk")));
    assert_eq!(driver.with(|h| h.kept.apps.clone()), vec![mute.clone()]);

    // Cancel keeps the app shortcut.
    driver.press(&tr!("cancel"));
    assert!(driver.with(|h| h.asked.is_none()));
    assert_eq!(driver.with(|h| h.kept.apps.clone()), vec![mute.clone()]);

    // Escape keeps the app shortcut.
    driver.send(Shown::Shortcuts(Message::RemoveApp(0)));
    driver.send(Shown::Escape);
    assert!(driver.with(|h| h.asked.is_none()));
    assert_eq!(driver.with(|h| h.kept.apps.clone()), vec![mute]);

    // Confirming Remove deletes the app shortcut.
    driver.send(Shown::Shortcuts(Message::RemoveApp(0)));
    driver.press(&tr!("remove"));
    assert!(driver.with(|h| h.asked.is_none()));
    assert!(driver.with(|h| h.kept.apps.is_empty()));
}

#[test]
fn confirmed_removal_tracks_identity_when_list_shifts_and_ignores_missing_entries() {
    let first = CustomShortcut {
        name: "First".to_owned(),
        command: "one".to_owned(),
        accelerator: String::new(),
    };
    let second = CustomShortcut {
        name: "Second".to_owned(),
        command: "two".to_owned(),
        accelerator: String::new(),
    };
    let mut kept = Kept {
        custom: vec![second.clone(), first.clone()],
        apps: vec![
            AppShortcut {
                app_id: "org.example.One".to_owned(),
                id: "other".to_owned(),
                description: "Other".to_owned(),
                accelerator: String::new(),
            },
            AppShortcut {
                app_id: "org.example.Talk".to_owned(),
                id: "mute".to_owned(),
                description: "Mute".to_owned(),
                accelerator: String::new(),
            },
        ],
        ..Kept::default()
    };

    // Index 0 now holds `second`, while confirmation targeted `first`.
    assert!(remove_custom_in(&mut kept, 0, &first));
    assert_eq!(kept.custom, vec![second.clone()]);
    // Re-confirming an already-gone entry leaves remaining shortcuts untouched.
    assert!(!remove_custom_in(&mut kept, 0, &first));
    assert_eq!(kept.custom, vec![second]);

    // Index 0 now holds `other`, while confirmation targeted `org.example.Talk` / `mute`.
    assert!(remove_app_in(&mut kept, 0, "org.example.Talk", "mute"));
    assert_eq!(kept.apps.len(), 1);
    assert_eq!(kept.apps[0].id, "other");
    assert_eq!(
        kept.denied_apps, [""; 0],
        "removing an allowed app shortcut must not add the app to denied_apps"
    );
    assert!(!remove_app_in(&mut kept, 0, "org.example.Talk", "mute"));
    assert_eq!(kept.apps.len(), 1);
}

struct AppsGroupHarness {
    page: Shortcuts,
    kept: Kept,
}

impl AppsGroupHarness {
    fn new(sender: Sender<Shown>, kept: Kept, app_names: HashMap<String, String>) -> Self {
        Self {
            page: Shortcuts {
                sender,
                catalog: AppCatalog::new(),
                app_names: Rc::new(app_names),
                recording: None,
                editing: None,
            },
            kept,
        }
    }
}

impl Component for AppsGroupHarness {
    type Message = Shown;

    fn update(&mut self, message: Shown) {
        if let Shown::Shortcuts(Message::AllowDeniedApp(app_id)) = message {
            allow_denied_app_in(&mut self.kept, &app_id);
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        let body = self
            .page
            .apps_group_in(&self.kept)
            .unwrap_or_else(meridian_toolkit::empty);
        vec![window("shortcuts-apps", WindowOptions::default(), body)]
    }
}

#[test]
fn denied_apps_appear_without_allowed_shortcuts_and_reset_removes_only_target() {
    let kept = Kept {
        denied_apps: vec!["org.example.Talk".to_owned()],
        ..Kept::default()
    };
    let names = HashMap::from([("org.example.Talk".to_owned(), "Talk".to_owned())]);
    let mut driver = Driver::new(move |sender| AppsGroupHarness::new(sender, kept, names));

    assert!(driver.shows(&tr!("apps")));
    assert!(driver.shows("Talk"));
    assert!(driver.shows(&tr!("global-shortcuts-declined")));
    assert!(driver.shows(&tr!("reset")));

    driver.press(&tr!("reset"));
    assert_eq!(
        driver.with(|harness| harness.kept.denied_apps.clone()),
        [""; 0]
    );
    assert!(driver.with(|harness| harness.page.apps_group_in(&harness.kept).is_none()));

    let mut multi = Kept {
        apps: vec![AppShortcut {
            app_id: "org.example.Music".to_owned(),
            id: "play".to_owned(),
            description: "Play".to_owned(),
            accelerator: "<Control><Alt>p".to_owned(),
        }],
        denied_apps: vec![
            "org.example.Talk".to_owned(),
            "org.example.Notes".to_owned(),
        ],
        ..Kept::default()
    };
    assert!(allow_denied_app_in(&mut multi, "org.example.Talk"));
    assert_eq!(multi.denied_apps, ["org.example.Notes"]);
    assert_eq!(multi.apps.len(), 1);
    assert!(!allow_denied_app_in(&mut multi, "org.example.Talk"));
}
