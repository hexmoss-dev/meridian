//! When the screen locks; whether the shell keeps a clipboard history;
//! screen sharing and remote control that apps may
//! start again without asking, as the portal frontend keeps them in the
//! permission store; and the keyrings.

use meridian_locale::{tr, tr_noop};
use std::{cell::Cell, collections::HashMap, rc::Rc};

use futures_util::{
    StreamExt,
    future::{join, join_all},
};
use meridian_config::groups::Privacy as Kept;
use meridian_desktop::DesktopEntry;
use meridian_toolkit::{
    Answer, Sender, Spring, View, Widget, WidgetInput, WidgetMotion, alert, card_list,
    desktop_icon, icon, list_row, section, sections,
};

use crate::{
    app_catalog::{self, AppCatalog},
    bus, config,
    passwords::{self, Passwords, Read, SECRETS_SERVICE},
    rows::{app_name_and_icon, describe_seconds, group, row_button, subpage_row},
    window::{Message as Shown, Page, Preload, SubpageView, Ui},
};

const SUBPAGE_SCREEN_LOCK: &str = "screen-lock";
const SUBPAGE_REMEMBERED: &str = "remembered-sharing";
const SUBPAGE_KEYRINGS: &str = "keyrings";
const SUBPAGE_SSH_KEYS: &str = "ssh-keys";

pub(crate) const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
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

#[derive(Debug, Clone)]
pub struct Initial {
    pub store: Option<Rc<Store>>,
    pub remembered: Rc<[Granted]>,
    pub remembered_loaded: bool,
    pub passwords: Option<Rc<Passwords>>,
    pub keyrings: Rc<Read>,
    pub keyrings_loaded: bool,
}

#[derive(Clone, Debug)]
pub enum Message {
    Loaded(Rc<Initial>),
    Remembered(Rc<[Granted]>),
    Forget(Rc<Granted>),
    Keyrings(Rc<Read>),
    Lock(String, bool),
    ChangePassword(String),
    LockKey(String),
    AskDelete {
        path: String,
        label: String,
        warning: String,
    },
    Delete(String),
    Failed(String),
    Close,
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
    remembered_loaded: bool,
    passwords: Option<Rc<Passwords>>,
    keyrings: Rc<Read>,
    keyrings_loaded: bool,
    asking: Option<Asking>,
}

pub(crate) async fn connect_and_read(
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    only_if_owned: bool,
    wrap: fn(Message) -> Shown,
) -> Option<Initial> {
    let connection = match meridian_loop::bus::session().await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!("no session bus for privacy services: {error}");
            return Some(Initial {
                store: None,
                remembered: Rc::from([]),
                remembered_loaded: true,
                passwords: None,
                keyrings: Rc::default(),
                keyrings_loaded: true,
            });
        }
    };
    connect_and_read_on(connection, sender, catalog, only_if_owned, wrap).await
}

async fn connect_and_read_on(
    connection: zbus::Connection,
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    only_if_owned: bool,
    wrap: fn(Message) -> Shown,
) -> Option<Initial> {
    let (store_owned, secrets_owned) = if only_if_owned {
        let (store_owned, secrets_owned) = join(
            bus::name_has_owner(&connection, STORE),
            bus::name_has_owner(&connection, SECRETS_SERVICE),
        )
        .await;
        if !store_owned && !secrets_owned {
            return None;
        }
        (store_owned, secrets_owned)
    } else {
        (true, true)
    };
    let store_fut = async {
        let store = connect_store(
            connection.clone(),
            sender.clone(),
            Rc::clone(&catalog),
            wrap,
        )
        .await?;
        let remembered = if store_owned {
            store.read().await
        } else {
            Vec::new()
        };
        Ok::<_, zbus::Error>((store, remembered))
    };
    let passwords_fut = async {
        let passwords = passwords::connect(
            connection.clone(),
            sender.clone(),
            Rc::clone(&catalog),
            wrap,
        )
        .await?;
        let keyrings = if secrets_owned {
            passwords.read_all().await
        } else {
            Read::default()
        };
        Ok::<_, zbus::Error>((passwords, keyrings))
    };
    let (store_result, passwords_result) = join(store_fut, passwords_fut).await;
    let (store, remembered, remembered_loaded) = match store_result {
        Ok((store, remembered)) => (Some(store), remembered.into(), store_owned),
        Err(error) => {
            tracing::warn!("no session bus to read remembered sharing from: {error}");
            (None, Rc::from([]), true)
        }
    };
    let (passwords, keyrings, keyrings_loaded) = match passwords_result {
        Ok((passwords, keyrings)) => (Some(passwords), Rc::new(keyrings), secrets_owned),
        Err(error) => {
            tracing::warn!("no session bus to read the keyrings from: {error}");
            (None, Rc::default(), true)
        }
    };
    Some(Initial {
        store,
        remembered,
        remembered_loaded,
        passwords,
        keyrings,
        keyrings_loaded,
    })
}

async fn connect_store(
    connection: zbus::Connection,
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    wrap: fn(Message) -> Shown,
) -> zbus::Result<Rc<Store>> {
    let names = (Some(STORE), STORE_PATH, STORE);
    let said = meridian_loop::bus::signals(&connection, names, Some("Changed")).await?;
    let store = Rc::new(Store {
        connection,
        sender,
        wrap,
        catalog,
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
    Ok(store)
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    let mut page = Privacy {
        store: None,
        remembered: Rc::from([]),
        remembered_loaded: false,
        passwords: None,
        keyrings: Rc::default(),
        keyrings_loaded: false,
        asking: None,
    };
    if let Some(initial) = preload.privacy() {
        page.apply_initial(&initial);
        return Box::new(page);
    }
    if !preload.privacy_following() {
        let told = sender.clone();
        let catalog = preload.apps();
        meridian_loop::spawn(async move {
            if let Some(initial) =
                connect_and_read(told.clone(), catalog, false, Shown::Privacy).await
            {
                told.send(Shown::Privacy(Message::Loaded(Rc::new(initial))));
            }
        });
    }
    Box::new(page)
}

struct RawGranted {
    table: &'static str,
    id: String,
    app: Option<String>,
    app_id: String,
    does: &'static str,
}

impl Granted {
    #[cfg(test)]
    pub(crate) fn for_test(name: &str) -> Self {
        Self {
            table: "screencast",
            id: "test".to_owned(),
            app: None,
            name: name.to_owned(),
            icon: None,
            does: "shares-the-screen-without-asking",
        }
    }

    fn from_raw(raw: RawGranted, unknown_app: &str, catalog: Option<&[DesktopEntry]>) -> Self {
        let info = (!raw.app_id.is_empty())
            .then(|| app_catalog::find_or_disk(catalog, &raw.app_id))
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
    fn apply_initial(&mut self, initial: &Initial) {
        self.store.clone_from(&initial.store);
        self.remembered = Rc::clone(&initial.remembered);
        self.remembered_loaded = initial.remembered_loaded;
        self.passwords.clone_from(&initial.passwords);
        self.keyrings = Rc::clone(&initial.keyrings);
        self.keyrings_loaded = initial.keyrings_loaded;
        self.reconcile_asking();
        if !self.remembered_loaded {
            if let Some(store) = &self.store {
                store.show();
            } else {
                self.remembered_loaded = true;
            }
        }
        if !self.keyrings_loaded {
            if let Some(passwords) = &self.passwords {
                passwords.show();
            } else {
                self.keyrings_loaded = true;
            }
        }
    }

    fn reconcile_asking(&mut self) {
        if (self.keyrings.login_locked != Some(false) || self.keyrings.saved.is_none())
            && matches!(self.asking, Some(Asking::Delete { .. }))
        {
            self.asking = None;
        }
    }

    fn update_keyring_dialog(&mut self, message: &Message) {
        match message {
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
            Message::Close => self.asking = None,
            _ => {}
        }
    }

    fn screen_lock_subtitle() -> String {
        let kept = config::get::<Kept>();
        if kept.automatic_screen_lock {
            lock_delay(kept.lock_delay)
        } else {
            tr!("off")
        }
    }

    fn remembered_subtitle(&self) -> String {
        if !self.remembered_loaded {
            return String::new();
        }
        if self.remembered.is_empty() {
            tr!("none")
        } else {
            tr!(
                "remembered-permissions-count",
                count = self.remembered.len()
            )
        }
    }

    fn screen_lock_group() -> View<Shown> {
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
        lock.push(delay.enabled(config::get::<Kept>().automatic_screen_lock));
        lock.push(config::switch::<Kept>(
            |kept| &mut kept.lock_on_switch_away,
            "lock-on-switch-away",
            tr!("lock-when-switching-away"),
            tr!("lock-as-the-login-screen-or"),
        ));
        group(tr!("screen-lock"), "", lock).key("lock")
    }

    fn remembered_group(&self) -> View<Shown> {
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
        let description = if !self.remembered_loaded {
            String::new()
        } else if remembered.is_empty() {
            tr!("no-app-shares-the-screen-controls")
        } else {
            tr!("what-apps-were-allowed-or-kept")
        };
        section(tr!("remembered-sharing"))
            .description(description)
            .contents(
                (!remembered.is_empty())
                    .then(|| card_list(remembered).fade_transition(Spring::QUICK)),
            )
            .key("remembered")
            .into()
    }
}

impl Page for Privacy {
    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::Privacy(message) => message,
            Shown::Escape if self.asking.is_some() => &Message::Close,
            _ => return,
        };
        match message {
            Message::Loaded(initial) => self.apply_initial(initial),
            Message::Remembered(granted) => {
                self.remembered = Rc::clone(granted);
                self.remembered_loaded = true;
            }
            Message::Forget(granted) => {
                if let Some(store) = &self.store {
                    store.forget(granted);
                }
            }
            Message::Keyrings(read) => {
                self.keyrings = Rc::clone(read);
                self.keyrings_loaded = true;
                self.reconcile_asking();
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
            Message::AskDelete { .. }
            | Message::Delete(_)
            | Message::Failed(_)
            | Message::Close => self.update_keyring_dialog(message),
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let clipboard = group(
            tr!("clipboard"),
            "",
            [config::switch::<Kept>(
                |kept| &mut kept.clipboard_history,
                "clipboard-history",
                tr!("clipboard-history"),
                tr!("keep-the-text-copied-since-login"),
            )],
        )
        .key("clipboard");
        let subpages = section("")
            .rows([
                subpage_row(
                    tr!("screen-lock"),
                    Self::screen_lock_subtitle(),
                    SUBPAGE_SCREEN_LOCK,
                    "lock-link",
                ),
                subpage_row(
                    tr!("remembered-sharing"),
                    self.remembered_subtitle(),
                    SUBPAGE_REMEMBERED,
                    "remembered-link",
                ),
                subpage_row(
                    tr!("keyrings-and-passwords"),
                    passwords::keyrings_summary(&self.keyrings, self.keyrings_loaded),
                    SUBPAGE_KEYRINGS,
                    "keyrings-link",
                ),
                subpage_row(
                    tr!("ssh-keys"),
                    passwords::ssh_keys_summary(&self.keyrings, self.keyrings_loaded),
                    SUBPAGE_SSH_KEYS,
                    "ssh-keys-link",
                ),
            ])
            .key("privacy-subpages")
            .into();
        sections([clipboard, subpages]).into()
    }

    fn subpage(&self, _: &Ui, id: &str) -> Option<SubpageView> {
        match id {
            SUBPAGE_SCREEN_LOCK => Some(SubpageView::new(
                tr!("screen-lock"),
                sections([Self::screen_lock_group()]),
            )),
            SUBPAGE_REMEMBERED => Some(SubpageView::new(
                tr!("remembered-sharing"),
                sections([self.remembered_group()]),
            )),
            SUBPAGE_KEYRINGS => Some(SubpageView::new(
                tr!("keyrings-and-passwords"),
                passwords::keyrings_subpage(&self.keyrings, self.keyrings_loaded),
            )),
            SUBPAGE_SSH_KEYS => Some(SubpageView::new(
                tr!("ssh-keys"),
                passwords::ssh_keys_subpage(&self.keyrings, self.keyrings_loaded),
            )),
            _ => None,
        }
    }

    fn dialog(&self, _: &Ui) -> Option<View<Shown>> {
        let close = || (tr!("cancel"), Answer::Plain, Shown::Privacy(Message::Close));
        match self.asking.as_ref()? {
            Asking::Delete {
                path,
                label,
                warning,
            } => Some(
                alert(tr!("delete-label", label = label))
                    .body(warning.clone())
                    .answers([close()])
                    .answer(
                        tr!("delete"),
                        Answer::Destructive,
                        Shown::Privacy(Message::Delete(path.clone())),
                    )
                    .into(),
            ),
            Asking::Failed(text) => Some(
                alert(tr!("the-keyring-did-not-do-it"))
                    .body(text.clone())
                    .answer(tr!("close"), Answer::Plain, Shown::Privacy(Message::Close))
                    .into(),
            ),
        }
    }
}

/// The permission store, read again as it changes.
pub struct Store {
    connection: zbus::Connection,
    sender: Sender<Shown>,
    wrap: fn(Message) -> Shown,
    catalog: Rc<AppCatalog>,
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
                    .send((store.wrap)(Message::Remembered(granted.into())));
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
                store
                    .sender
                    .send(Shown::Toast(tr!("could-not-save-changes", error = &id)));
            }
            store.show();
        });
    }

    async fn read(&self) -> Vec<Granted> {
        let (listed_tables, shortcuts_answers) = join(
            join_all(TABLES.iter().map(|&(table, does)| async move {
                // A table the frontend has not written yet is not there at all.
                let ids = self
                    .call::<(Vec<String>,)>("List", &(table,))
                    .await
                    .map(|(ids,)| ids)
                    .unwrap_or_default();
                let lookups = join_all(ids.into_iter().map(|id| async move {
                    let answers = self.answers(table, &id).await;
                    (id, answers)
                }))
                .await;
                (table, does, lookups)
            })),
            self.answers(SHORTCUTS_INHIBIT_TABLE, SHORTCUTS_INHIBIT_ID),
        )
        .await;
        let mut raw = Vec::new();
        for (table, does, lookups) in listed_tables {
            for (id, answers) in lookups {
                for (app_id, allowed) in answers {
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
        for (app_id, allowed) in shortcuts_answers {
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
        let cached = self.catalog.cached();
        meridian_loop::off_thread(move || {
            raw.into_iter()
                .map(|entry| Granted::from_raw(entry, &unknown_app, cached.as_deref()))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    async fn answers(&self, table: &str, id: &str) -> Vec<(String, bool)> {
        let Some((apps, _)) = self
            .call::<(HashMap<String, Vec<String>>, zbus::OwnedVariant)>("Lookup", &(table, id))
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

    async fn call<T: serde::de::DeserializeOwned + zbus::Type>(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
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
mod tests;
