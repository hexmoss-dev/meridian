//! When the screen locks; whether the shell keeps a clipboard history;
//! screen sharing and remote control that apps may
//! start again without asking, as the portal frontend keeps them in the
//! permission store; and the keyrings.

use meridian_locale::{tr, tr_noop};
use std::{cell::Cell, collections::HashMap, rc::Rc};

use futures_util::StreamExt;
use meridian_config::groups::Privacy as Kept;
use meridian_toolkit::{
    Answer, Sender, View, Widget, WidgetInput, WidgetLook, alert, card_list, desktop_icon, icon,
    list_row, section, sections, style::DISABLED,
};

use crate::{
    config,
    passwords::{self, Passwords, Read},
    rows::{app_name_and_icon, describe_seconds, group, row_button},
    window::{Message as Shown, Page, Ui},
};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

const TABLES: [(&str, &str); 2] = [
    ("screencast", tr_noop!("shares-the-screen-without-asking")),
    (
        "remote-desktop",
        tr_noop!("controls-this-computer-without-asking"),
    ),
];

const SHORTCUTS_INHIBIT_TABLE: &str = "meridian-shortcuts-inhibit";
const SHORTCUTS_INHIBIT_ID: &str = "inhibit";

/// An entry of a table, for one app.
#[derive(Debug, Clone)]
pub struct Granted {
    table: &'static str,
    id: String,
    app: Option<String>,
    name: String,
    icon: Option<meridian_desktop::Icon>,
    does: &'static str,
}

#[derive(Clone, Debug)]
pub enum Message {
    Store(Rc<Store>),
    Remembered(Rc<[Granted]>),
    Forget(Rc<Granted>),
    Passwords(Rc<Passwords>),
    Keyrings(Rc<Read>),
    Lock(String, bool),
    ChangePassword(String),
    LockKey(String),
    OpenSaved,
    OpenSshKeys,
    AskDelete {
        path: String,
        label: String,
        warning: String,
    },
    Delete(String),
    Failed(String),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Manage {
    SavedPasswords,
    SshKeys,
}

enum Asking {
    Delete {
        path: String,
        label: String,
        warning: String,
    },
    Failed(String),
}

struct Privacy {
    store: Option<Rc<Store>>,
    remembered: Rc<[Granted]>,
    passwords: Option<Rc<Passwords>>,
    keyrings: Rc<Read>,
    manage: Option<Manage>,
    asking: Option<Asking>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    passwords::follow(sender);
    let told = sender.clone();
    meridian_loop::spawn(async move {
        let followed = async {
            let connection = meridian_loop::bus::session().await?;
            let names = (Some(STORE), STORE_PATH, STORE);
            let changes = meridian_loop::bus::signals(&connection, names, Some("Changed")).await?;
            zbus::Result::Ok((connection, changes))
        };
        let (connection, said) = match followed.await {
            Ok(followed) => followed,
            Err(error) => {
                tracing::warn!("no session bus to read remembered sharing from: {error}");
                return;
            }
        };
        let store = Rc::new(Store {
            connection,
            sender: told.clone(),
            reading: Cell::new(0),
            following: std::cell::OnceCell::new(),
        });
        let changed = Rc::downgrade(&store);
        let following = meridian_loop::Task::start(async move {
            let mut said = std::pin::pin!(said);
            while said.next().await.is_some() {
                if let Some(changed) = changed.upgrade() {
                    changed.show();
                }
            }
        });
        let _ = store.following.set(following);
        store.show();
        told.send(Shown::Privacy(Message::Store(store)));
    });
    Box::new(Privacy {
        store: None,
        remembered: Rc::from([]),
        passwords: None,
        keyrings: Rc::default(),
        manage: None,
        asking: None,
    })
}

struct RawGranted {
    table: &'static str,
    id: String,
    app: Option<String>,
    app_id: String,
    does: &'static str,
}

impl Granted {
    fn from_raw(raw: RawGranted, unknown_app: &str) -> Self {
        let info = (!raw.app_id.is_empty())
            .then(|| meridian_desktop::apps::find(&raw.app_id))
            .flatten();
        let (name, icon) = if raw.app_id.is_empty() {
            (Some(unknown_app.to_owned()), None)
        } else {
            app_name_and_icon(&raw.app_id, info.as_ref())
        };
        Self {
            table: raw.table,
            id: raw.id,
            app: raw.app,
            name: name.unwrap_or(raw.app_id),
            icon,
            does: raw.does,
        }
    }
}

impl Privacy {
    fn reconcile_manage(&mut self) {
        match self.manage {
            Some(Manage::SavedPasswords)
                if self.keyrings.login_locked != Some(false) || self.keyrings.saved.is_none() =>
            {
                self.manage = None;
                if matches!(self.asking, Some(Asking::Delete { .. })) {
                    self.asking = None;
                }
            }
            Some(Manage::SshKeys) if self.keyrings.keys.is_empty() => {
                self.manage = None;
            }
            _ => {}
        }
    }

    fn update_keyring_dialog(&mut self, message: &Message) {
        match message {
            Message::OpenSaved => {
                if self.keyrings.login_locked == Some(false) && self.keyrings.saved.is_some() {
                    self.manage = Some(Manage::SavedPasswords);
                }
            }
            Message::OpenSshKeys => {
                if !self.keyrings.keys.is_empty() {
                    self.manage = Some(Manage::SshKeys);
                }
            }
            Message::AskDelete {
                path,
                label,
                warning,
            } => {
                self.asking = Some(Asking::Delete {
                    path: path.clone(),
                    label: label.clone(),
                    warning: warning.clone(),
                });
            }
            Message::Delete(path) => {
                self.asking = None;
                if let Some(passwords) = &self.passwords {
                    passwords.delete(path);
                }
            }
            Message::Failed(text) => self.asking = Some(Asking::Failed(text.clone())),
            Message::Close => {
                if self.asking.is_some() {
                    self.asking = None;
                } else {
                    self.manage = None;
                }
            }
            _ => {}
        }
    }
}

impl Page for Privacy {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Privacy(message) => message,
            Shown::Escape if self.asking.is_some() || self.manage.is_some() => &Message::Close,
            _ => return,
        };
        match message {
            Message::Store(store) => self.store = Some(Rc::clone(store)),
            Message::Remembered(granted) => self.remembered = Rc::clone(granted),
            Message::Forget(granted) => {
                if let Some(store) = &self.store {
                    store.forget(granted);
                }
            }
            Message::Passwords(passwords) => self.passwords = Some(Rc::clone(passwords)),
            Message::Keyrings(read) => {
                self.keyrings = Rc::clone(read);
                self.reconcile_manage();
            }
            Message::Lock(keyring, locked) => {
                if let Some(passwords) = &self.passwords {
                    passwords.lock(keyring, *locked);
                }
            }
            Message::ChangePassword(keyring) => {
                if let Some(passwords) = &self.passwords {
                    passwords.change(keyring);
                }
            }
            Message::LockKey(key) => {
                if let Some(passwords) = &self.passwords {
                    passwords.lock_key(key);
                }
            }
            Message::OpenSaved
            | Message::OpenSshKeys
            | Message::AskDelete { .. }
            | Message::Delete(_)
            | Message::Failed(_)
            | Message::Close => self.update_keyring_dialog(message),
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let mut groups = Vec::new();
        let mut lock = Vec::new();
        lock.push(config::switch::<Kept>(
            |kept| &mut kept.automatic_screen_lock,
            "lock-enabled",
            tr!("automatic-screen-lock"),
            tr!("lock-after-the-screen-turns-off"),
        ));
        let delays: &[u32] = if meridian_device::current().handheld() {
            &[0, 5, 15, 30, 60, 120, 300, 1800]
        } else {
            &[0, 30, 60, 120, 180, 300, 1800, 3600]
        };
        let delay = config::number_choices::<Kept>(
            |kept| &mut kept.lock_delay,
            "lock-delay",
            tr!("lock-delay"),
            tr!("how-long-after-the-screen-turns"),
            delays,
            lock_delay,
        );
        lock.push(if config::get::<Kept>().automatic_screen_lock {
            delay
        } else {
            delay.enabled(false).opacity(DISABLED)
        });
        lock.push(config::switch::<Kept>(
            |kept| &mut kept.lock_on_switch_away,
            "lock-on-switch-away",
            tr!("lock-when-switching-away"),
            tr!("lock-as-the-login-screen-or"),
        ));
        groups.push(group(tr!("screen-lock"), "", lock).key("lock"));
        groups.push(
            group(
                tr!("clipboard"),
                "",
                [config::switch::<Kept>(
                    |kept| &mut kept.clipboard_history,
                    "clipboard-history",
                    tr!("clipboard-history"),
                    tr!("keep-the-text-copied-since-login"),
                )],
            )
            .key("clipboard"),
        );
        let remembered: Vec<View<Shown>> = self
            .remembered
            .iter()
            .map(|granted| {
                let icon = granted.icon.as_ref().map_or_else(
                    || icon("application-x-executable", 32.0).into(),
                    |named| desktop_icon(named, 32.0),
                );
                list_row(granted.name.clone())
                    .subtitle(tr!(granted.does))
                    .prefix(icon)
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("forget"),
                        Shown::Privacy(Message::Forget(Rc::new(granted.clone()))),
                    ))
                    .key((granted.table, granted.id.clone(), granted.name.clone()))
            })
            .map(Into::into)
            .collect();
        let description = if remembered.is_empty() {
            tr!("no-app-shares-the-screen-controls")
        } else {
            tr!("what-apps-were-allowed-or-kept")
        };
        groups.push(
            section(tr!("remembered-sharing"))
                .description(description)
                .contents((!remembered.is_empty()).then(|| card_list(remembered)))
                .key("remembered")
                .into(),
        );
        groups.push(passwords::group(&self.keyrings));
        sections(groups).into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        let close = || (tr!("cancel"), Answer::Plain, Shown::Privacy(Message::Close));
        if let Some(asking) = self.asking.as_ref() {
            return Some(match asking {
                Asking::Delete {
                    path,
                    label,
                    warning,
                } => alert(tr!("delete-label", label = label))
                    .body(warning.clone())
                    .answers([close()])
                    .answer(
                        tr!("delete"),
                        Answer::Destructive,
                        Shown::Privacy(Message::Delete(path.clone())),
                    )
                    .into(),
                Asking::Failed(text) => alert(tr!("the-keyring-did-not-do-it"))
                    .body(text.clone())
                    .answer(tr!("close"), Answer::Plain, Shown::Privacy(Message::Close))
                    .into(),
            });
        }
        match self.manage? {
            Manage::SavedPasswords => Some(passwords::saved_dialog(ui, &self.keyrings)),
            Manage::SshKeys => Some(passwords::ssh_keys_dialog(ui, &self.keyrings)),
        }
    }
}

/// The permission store, read again as it changes.
pub struct Store {
    connection: zbus::Connection,
    sender: Sender<Shown>,
    /// Counts readings, so that only the latest is told.
    reading: Cell<u64>,
    following: std::cell::OnceCell<meridian_loop::Task>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    fn show(self: &Rc<Self>) {
        let reading = self.reading.get() + 1;
        self.reading.set(reading);
        let store = Rc::clone(self);
        meridian_loop::spawn(async move {
            let granted = store.read().await;
            if store.reading.get() == reading {
                store
                    .sender
                    .send(Shown::Privacy(Message::Remembered(granted.into())));
            }
        });
    }

    fn forget(self: &Rc<Self>, granted: &Granted) {
        let (store, table, id) = (Rc::clone(self), granted.table, granted.id.clone());
        let app = granted.app.clone();
        meridian_loop::spawn(async move {
            let forgotten = match &app {
                Some(app) => {
                    store
                        .call::<()>("DeletePermission", &(table, id.as_str(), app.as_str()))
                        .await
                }
                None => store.call::<()>("Delete", &(table, id.as_str())).await,
            };
            if forgotten.is_none() {
                tracing::warn!("cannot forget {id} in {table}");
            }
            store.show();
        });
    }

    async fn read(&self) -> Vec<Granted> {
        let mut raw = Vec::new();
        for (table, does) in TABLES {
            // A table the frontend has not written yet is not there at all.
            let Some((ids,)) = self.call::<(Vec<String>,)>("List", &(table,)).await else {
                continue;
            };
            for id in ids {
                for (app_id, allowed) in self.answers(table, &id).await {
                    if allowed {
                        raw.push(RawGranted {
                            table,
                            id: id.clone(),
                            app: None,
                            app_id,
                            does,
                        });
                    }
                }
            }
        }
        for (app_id, allowed) in self
            .answers(SHORTCUTS_INHIBIT_TABLE, SHORTCUTS_INHIBIT_ID)
            .await
        {
            raw.push(RawGranted {
                table: SHORTCUTS_INHIBIT_TABLE,
                id: SHORTCUTS_INHIBIT_ID.to_owned(),
                app: Some(app_id.clone()),
                app_id,
                does: if allowed {
                    tr_noop!("inhibits-desktop-shortcuts")
                } else {
                    tr_noop!("kept-from-inhibiting-shortcuts")
                },
            });
        }
        if raw.is_empty() {
            return Vec::new();
        }
        let unknown_app = tr!("an-application");
        meridian_loop::off_thread(move || {
            raw.into_iter()
                .map(|entry| Granted::from_raw(entry, &unknown_app))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    async fn answers(&self, table: &str, id: &str) -> Vec<(String, bool)> {
        let Some((apps, _)) = self
            .call::<(HashMap<String, Vec<String>>, zbus::zvariant::OwnedValue)>(
                "Lookup",
                &(table, id),
            )
            .await
        else {
            return Vec::new();
        };
        apps.into_iter()
            .filter_map(|(app_id, permissions)| {
                if permissions.iter().any(|kept| kept == "yes") {
                    Some((app_id, true))
                } else if permissions.iter().any(|kept| kept == "no") {
                    Some((app_id, false))
                } else {
                    None
                }
            })
            .collect()
    }

    async fn call<T: serde::de::DeserializeOwned + zbus::zvariant::Type>(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> Option<T> {
        self.connection
            .call_method(Some(STORE), STORE_PATH, Some(STORE), method, body)
            .await
            .ok()?
            .body()
            .deserialize()
            .ok()
    }
}

fn lock_delay(seconds: u32) -> String {
    if seconds == 0 {
        tr!("screen-turns-off")
    } else {
        describe_seconds(seconds)
    }
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;
    use crate::passwords::{Keyring, Saved, SshKey};

    #[test]
    fn granted_from_raw_uses_supplied_unknown_app_label_and_id_fallback() {
        let anon = Granted::from_raw(
            RawGranted {
                table: "screencast",
                id: "1".to_owned(),
                app: None,
                app_id: String::new(),
                does: "shares-the-screen-without-asking",
            },
            "An application",
        );
        assert_eq!(anon.name, "An application");
        assert!(anon.icon.is_none());

        let unknown = Granted::from_raw(
            RawGranted {
                table: "screencast",
                id: "2".to_owned(),
                app: None,
                app_id: "org.example.nonexistent.App".to_owned(),
                does: "shares-the-screen-without-asking",
            },
            "An application",
        );
        assert_eq!(unknown.name, "org.example.nonexistent.App");
    }

    struct PrivacyHarness {
        page: Privacy,
        ui: Ui,
    }

    impl PrivacyHarness {
        fn new(keyrings: Read) -> Self {
            Self {
                page: Privacy {
                    store: None,
                    remembered: Rc::from([]),
                    passwords: None,
                    keyrings: Rc::new(keyrings),
                    manage: None,
                    asking: None,
                },
                ui: Ui::default(),
            }
        }
    }

    impl App for PrivacyHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(self.page.view(&self.ui))).over(self.page.dialog(&self.ui))
        }
    }

    fn unlocked_read() -> Read {
        Read {
            keyrings: vec![Keyring {
                path: "/org/freedesktop/secrets/collection/login".to_owned(),
                label: "Login".to_owned(),
                locked: false,
            }],
            saved: Some(vec![
                Saved {
                    path: "/org/freedesktop/secrets/collection/login/1".to_owned(),
                    label: "Mail Password".to_owned(),
                    app: "Mail".to_owned(),
                    modified: 1_700_000_000,
                    app_secret: false,
                },
                Saved {
                    path: "/org/freedesktop/secrets/collection/login/2".to_owned(),
                    label: "Browser Secret".to_owned(),
                    app: "Browser".to_owned(),
                    modified: 1_700_000_000,
                    app_secret: true,
                },
            ]),
            login_locked: Some(false),
            keys: vec![
                SshKey {
                    path: "/home/user/.ssh/id_ed25519".to_owned(),
                    name: "id_ed25519".to_owned(),
                    loaded: true,
                },
                SshKey {
                    path: "/home/user/.ssh/id_rsa".to_owned(),
                    name: "id_rsa".to_owned(),
                    loaded: false,
                },
            ],
        }
    }

    #[test]
    fn empty_keyrings_state_renders_single_compact_section() {
        let app = AppDriver::new(|_| PrivacyHarness::new(Read::default()));
        assert!(app.shows("Keyrings"));
        assert!(app.shows("No login keyring yet"));
        assert!(!app.shows("Saved Passwords"));
        assert!(!app.shows("SSH Keys"));
    }

    #[test]
    fn unlocked_keyring_opens_saved_passwords_and_ssh_keys_dialogs() {
        let mut app = AppDriver::new(|_| PrivacyHarness::new(unlocked_read()));
        assert!(app.shows("Keyrings"));
        assert!(app.shows("Login"));
        assert!(app.shows("Saved Passwords"));
        assert!(app.shows("2 saved"));
        assert!(app.shows("SSH Keys"));
        assert!(app.shows("2 keys · 1 unlocked"));
        assert!(!app.shows("Mail Password"));
        assert!(!app.shows("id_ed25519"));

        app.press("Saved Passwords");
        assert!(app.shows("Mail Password"));
        assert!(app.shows("Browser Secret"));

        app.press_nth("Delete", 0);
        assert!(app.shows("Delete “Mail Password”?"));
        app.press("Cancel");
        assert!(!app.shows("Delete “Mail Password”?"));
        assert!(app.shows("Mail Password"));

        app.send(Shown::Escape);
        assert!(!app.shows("Mail Password"));

        app.press("SSH Keys");
        assert!(app.shows("id_ed25519"));
        assert!(app.shows("id_rsa"));
        app.send(Shown::Escape);
        assert!(!app.shows("id_ed25519"));
    }

    #[test]
    fn locking_login_keyring_closes_open_saved_passwords_dialog() {
        let mut app = AppDriver::new(|_| PrivacyHarness::new(unlocked_read()));
        app.press("Saved Passwords");
        assert!(app.shows("Mail Password"));

        app.send(Shown::Privacy(Message::Keyrings(Rc::new(Read {
            keyrings: vec![Keyring {
                path: "/org/freedesktop/secrets/collection/login".to_owned(),
                label: "Login".to_owned(),
                locked: true,
            }],
            saved: None,
            login_locked: Some(true),
            keys: Vec::new(),
        }))));
        assert!(!app.shows("Mail Password"));
        assert!(app.shows("Saved Passwords"));
        assert!(app.shows("Locked"));
    }
}
