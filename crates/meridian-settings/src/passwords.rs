//! The keyrings and what they keep: each keyring to lock, unlock or give a
//! new password, the passwords saved in the login keyring to delete, and
//! the ssh keys with whether each is unlocked. A saved secret is never read
//! here; reading one is for the app that saved it.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use futures_util::{
    StreamExt,
    future::{join, join_all},
};
use meridian_desktop::DesktopEntry;
use meridian_loop::bus::object_path;
use meridian_services::secret::{
    self, COLLECTION, ITEM, SERVICE as SECRETS, SERVICE_IFACE as SERVICE, SERVICE_PATH,
};
use meridian_toolkit::{
    Align, Sender, Spring, View, Widget, WidgetLayout, WidgetLook, WidgetMotion, card_list, label,
    list_row, section, sections, style::DIM,
};

use serde::Serialize;
use zbus::{Connection, DynamicType, OwnedObjectPath};

use crate::{
    app_catalog::{self, AppCatalog},
    bus::{Properties, get},
    privacy::Message,
    rows::row_button,
    window::Message as Shown,
};

const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const SESSION: &str = "/org/freedesktop/secrets/collection/session";
const KEYRING_PATH: &str = "/org/hexmoss/meridian/Keyring";
const KEYRING: &str = "org.hexmoss.meridian.Keyring1";
const APP_SECRET: &str = "org.freedesktop.impl.portal.Secret";

#[derive(Debug, Clone)]
pub struct Keyring {
    pub path: String,
    pub label: String,
    pub locked: bool,
}

#[derive(Debug, Clone)]
pub struct Saved {
    pub path: String,
    pub label: String,
    pub app: String,
    pub modified: u64,
    /// A sandboxed app's own secret, which the passwords it keeps itself
    /// are locked with.
    pub app_secret: bool,
}

#[derive(Debug, Clone)]
pub struct SshKey {
    pub path: String,
    pub name: String,
    pub loaded: bool,
}

/// What the keyrings hold, as last read.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub keyrings: Vec<Keyring>,
    /// None while the login keyring is locked or there is none.
    pub saved: Option<Vec<Saved>>,
    /// Whether the login keyring is locked, none while there is none.
    pub login_locked: Option<bool>,
    pub keys: Vec<SshKey>,
}

pub(crate) const SECRETS_SERVICE: &str = SECRETS;

/// Follows the keyrings, telling the page what they hold as it changes.
pub struct Passwords {
    connection: Connection,
    sender: Sender<Shown>,
    wrap: fn(Message) -> Shown,
    catalog: Rc<AppCatalog>,
    /// Counts readings, so that only the latest is told.
    reading: Cell<u64>,
    due: Cell<bool>,
    following: RefCell<Option<meridian_loop::Task>>,
}

/// Connects to the secret service on `connection`, starts watching signals,
/// and returns the handle ready for an initial [`Passwords::read_all`].
pub(crate) async fn connect(
    connection: Connection,
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    wrap: fn(Message) -> Shown,
) -> zbus::Result<Rc<Passwords>> {
    // Apps writing their secrets have the keyring say so as often as
    // they like: what it says is taken as soon as it is followed.
    let (there, said) = futures_util::future::try_join(
        meridian_loop::bus::presence(&connection, SECRETS),
        meridian_loop::bus::signals_of(&connection, SECRETS),
    )
    .await?;
    let there = there.skip(1).map(drop);
    let said = said.map(drop);
    let told = futures_util::stream::select(said, there);
    let passwords = Rc::new(Passwords {
        connection,
        sender,
        wrap,
        catalog,
        reading: Cell::new(0),
        due: Cell::new(false),
        following: RefCell::default(),
    });
    let changed = Rc::downgrade(&passwords);
    let following = meridian_loop::Task::start(async move {
        let mut told = std::pin::pin!(told);
        while told.next().await.is_some() {
            if let Some(changed) = changed.upgrade() {
                changed.show_soon();
            }
        }
    });
    passwords.following.replace(Some(following));
    Ok(passwords)
}

impl std::fmt::Debug for Passwords {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Passwords").finish_non_exhaustive()
    }
}

impl Passwords {
    fn show_soon(self: &Rc<Self>) {
        if self.due.replace(true) {
            return;
        }
        let passwords = Rc::clone(self);
        meridian_loop::after(Duration::from_millis(100), move || {
            passwords.due.set(false);
            passwords.show();
        })
        .keep();
    }

    pub(crate) async fn read_all(&self) -> Read {
        let keyrings = self.read_keyrings().await;
        let login = keyrings.iter().find(|keyring| keyring.path == LOGIN);
        let read_saved_needed = matches!(login, Some(login) if !login.locked);
        let login_locked = login.map(|login| login.locked);
        let (saved, keys) = join(
            async {
                if read_saved_needed {
                    Some(self.read_saved().await)
                } else {
                    None
                }
            },
            self.read_keys(),
        )
        .await;
        Read {
            keyrings,
            saved,
            login_locked,
            keys,
        }
    }

    pub(crate) fn show(self: &Rc<Self>) {
        let reading = self.reading.get() + 1;
        self.reading.set(reading);
        let passwords = Rc::clone(self);
        meridian_loop::spawn(async move {
            let read = passwords.read_all().await;
            if passwords.reading.get() == reading {
                passwords
                    .sender
                    .send((passwords.wrap)(Message::Keyrings(Rc::new(read))));
            }
        });
    }

    async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> Option<zbus::Message> {
        self.connection
            .call_method(Some(SECRETS), path, Some(interface), method, body)
            .await
            .inspect_err(|error| tracing::debug!("{interface}.{method} at {path}: {error}"))
            .ok()
    }

    async fn properties(&self, path: &str, interface: &str) -> Properties {
        crate::bus::properties(&self.connection, SECRETS, path, interface).await
    }

    async fn read_keyrings(&self) -> Vec<Keyring> {
        let paths: Vec<OwnedObjectPath> =
            get(&self.properties(SERVICE_PATH, SERVICE).await, "Collections").unwrap_or_default();
        let mut keyrings: Vec<Keyring> = join_all(
            paths
                .iter()
                .filter(|path| path.as_str() != SESSION)
                .map(|path| async move {
                    let properties = self.properties(path.as_str(), COLLECTION).await;
                    Keyring {
                        path: path.as_str().to_owned(),
                        label: get(&properties, "Label").unwrap_or_default(),
                        locked: get(&properties, "Locked").unwrap_or(true),
                    }
                }),
        )
        .await;
        keyrings
            .sort_by_cached_key(|keyring| (keyring.path != LOGIN, keyring.label.to_lowercase()));
        keyrings
    }

    async fn read_saved(&self) -> Vec<Saved> {
        let paths: Vec<OwnedObjectPath> =
            get(&self.properties(LOGIN, COLLECTION).await, "Items").unwrap_or_default();
        let fetched = join_all(paths.iter().map(|path| async move {
            let properties = self.properties(path.as_str(), ITEM).await;
            let attributes: HashMap<String, String> =
                get(&properties, "Attributes").unwrap_or_default();
            (
                path.as_str().to_owned(),
                get(&properties, "Label").unwrap_or_default(),
                attributes,
                get(&properties, "Modified").unwrap_or_default(),
            )
        }))
        .await;
        let mut app_ids = Vec::new();
        for (_, _, attributes, _) in &fetched {
            if attributes.get("xdg:schema").map(String::as_str) == Some(APP_SECRET)
                && let Some(app_id) = attributes.get("app_id")
                && !app_ids.contains(app_id)
            {
                app_ids.push(app_id.clone());
            }
        }
        let cached = self.catalog.cached();
        let app_names = if app_ids.is_empty() {
            HashMap::new()
        } else {
            meridian_loop::off_thread(move || resolve_app_names(app_ids, cached.as_deref()))
                .await
                .unwrap_or_default()
        };
        let ssh_label = tr!("ssh-key-passphrase");
        let mut saved: Vec<Saved> = fetched
            .into_iter()
            .map(|(path, label, attributes, modified)| Saved {
                path,
                label,
                app: app_of(&attributes, &app_names, &ssh_label),
                modified,
                app_secret: attributes.get("xdg:schema").map(String::as_str) == Some(APP_SECRET),
            })
            .collect();
        saved.sort_by_cached_key(|saved| saved.label.to_lowercase());
        saved
    }

    async fn read_keys(&self) -> Vec<SshKey> {
        self.call(KEYRING_PATH, KEYRING, "SshKeys", &())
            .await
            .and_then(|reply| {
                reply
                    .body()
                    .deserialize::<(Vec<(String, String, bool)>,)>()
                    .ok()
            })
            .map(|(keys,)| keys)
            .unwrap_or_default()
            .into_iter()
            .map(|(path, name, loaded)| SshKey { path, name, loaded })
            .collect()
    }

    /// Calls `method` of the service, and runs the prompt it answers with.
    pub fn ask(
        self: &Rc<Self>,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + 'static,
    ) {
        self.ask_at(SERVICE_PATH, interface, method, body);
    }

    pub fn ask_at(
        self: &Rc<Self>,
        path: &str,
        interface: &str,
        method: &str,
        body: impl Serialize + DynamicType + 'static,
    ) {
        let passwords = Rc::clone(self);
        let (path, interface, method) = (path.to_owned(), interface.to_owned(), method.to_owned());
        meridian_loop::spawn(async move {
            let reply = passwords
                .connection
                .call_method(
                    Some(SECRETS),
                    path.as_str(),
                    Some(interface.as_str()),
                    method.as_str(),
                    &body,
                )
                .await;
            let reply = match reply {
                Ok(reply) => reply,
                Err(error) => {
                    tracing::warn!("{interface}.{method} at {path}: {error}");
                    let words = meridian_loop::bus::error_message(&error)
                        .map_or_else(|| error.to_string(), str::to_owned);
                    passwords
                        .sender
                        .send((passwords.wrap)(Message::Failed(words)));
                    passwords.show();
                    return;
                }
            };
            // Each answers with a prompt last, "/" when it needs none.
            if let Some(prompt) = secret::prompt_from_reply(&reply)
                && let Err(error) = secret::prompted(&passwords.connection, &prompt).await
                && !matches!(error, secret::SecretError::Dismissed)
            {
                tracing::warn!("secret prompt at {prompt}: {error}");
            }
            passwords.show();
        });
    }

    pub fn lock(self: &Rc<Self>, keyring: &str, locked: bool) {
        let method = if locked { "Unlock" } else { "Lock" };
        self.ask(SERVICE, method, (vec![object_path(keyring)],));
    }

    pub fn change(self: &Rc<Self>, keyring: &str) {
        self.ask(SERVICE, "ChangeLock", (object_path(keyring),));
    }

    pub fn delete(self: &Rc<Self>, item: &str) {
        self.ask_at(item, ITEM, "Delete", ());
    }

    pub fn lock_key(self: &Rc<Self>, key: &str) {
        self.ask_at(KEYRING_PATH, KEYRING, "LockSshKey", (key.to_owned(),));
    }
}

/// Summary subtitle for the `Keyrings & Passwords` subpage row on Privacy & Security.
pub fn keyrings_summary(read: &Read, loaded: bool) -> String {
    if !loaded {
        return String::new();
    }
    let Some(locked) = read.login_locked else {
        return if read.keyrings.is_empty() {
            tr!("no-login-keyring-yet")
        } else {
            String::new()
        };
    };
    if locked {
        return tr!("locked");
    }
    format!(
        "{} · {}",
        tr!("unlocked"),
        saved_summary_subtitle(false, read.saved.as_deref())
    )
}

/// Summary subtitle for the `SSH Keys` subpage row on Privacy & Security.
pub fn ssh_keys_summary(read: &Read, loaded: bool) -> String {
    if !loaded {
        return String::new();
    }
    if read.keys.is_empty() {
        tr!("none")
    } else {
        ssh_keys_summary_subtitle(&read.keys)
    }
}

/// Level-2 subpage listing keyrings and saved passwords in the login keyring.
pub fn keyrings_subpage(read: &Read, loaded: bool) -> View<Shown> {
    if !loaded {
        return sections([section(tr!("keyrings")).key("keyrings")]).into();
    }
    let rows: Vec<View<Shown>> = read.keyrings.iter().map(keyring_row).collect();
    let keyrings = if rows.is_empty() {
        section(tr!("keyrings"))
            .description(tr!("no-login-keyring-yet"))
            .key("keyrings")
            .into()
    } else {
        section(tr!("keyrings"))
            .contents(Some(card_list(rows).fade_transition(Spring::QUICK)))
            .key("keyrings")
            .into()
    };
    let mut groups: Vec<View<Shown>> = vec![keyrings];
    if let Some(locked) = read.login_locked {
        let saved = match (locked, read.saved.as_deref()) {
            (false, Some([])) => section(tr!("saved-passwords"))
                .description(tr!("none-saved"))
                .key("saved")
                .into(),
            (false, Some(items)) => {
                let rows: Vec<View<Shown>> = items.iter().map(saved_row).collect();
                section(tr!("saved-passwords"))
                    .contents(Some(card_list(rows).fade_transition(Spring::QUICK)))
                    .key("saved")
                    .into()
            }
            _ => section(tr!("saved-passwords"))
                .description(tr!("locked"))
                .key("saved")
                .into(),
        };
        groups.push(saved);
    }
    sections(groups).into()
}

/// Level-2 subpage listing SSH keys from `~/.ssh`.
pub fn ssh_keys_subpage(read: &Read, loaded: bool) -> View<Shown> {
    let group: View<Shown> = if !loaded {
        section(tr!("ssh-keys")).key("keys").into()
    } else if read.keys.is_empty() {
        section(tr!("ssh-keys"))
            .description(tr!("no-ssh-keys"))
            .key("keys")
            .into()
    } else {
        let rows: Vec<View<Shown>> = read.keys.iter().map(ssh_key_row).collect();
        section(tr!("ssh-keys"))
            .contents(Some(card_list(rows).fade_transition(Spring::QUICK)))
            .key("keys")
            .into()
    };
    sections([group]).into()
}

fn keyring_row(keyring: &Keyring) -> View<Shown> {
    let (icon_name, tooltip) = if keyring.locked {
        ("changes-allow-symbolic", tr!("unlock"))
    } else {
        ("changes-prevent-symbolic", tr!("lock"))
    };
    list_row(keyring.label.clone())
        .subtitle(if keyring.locked {
            tr!("locked")
        } else {
            tr!("unlocked")
        })
        .suffix(row_button(
            icon_name,
            &tooltip,
            Shown::Privacy(Message::Lock(keyring.path.clone(), keyring.locked)),
        ))
        .suffix(row_button(
            "document-edit-symbolic",
            &tr!("change-password-2"),
            Shown::Privacy(Message::ChangePassword(keyring.path.clone())),
        ))
        .key(keyring.path.clone())
        .into()
}

fn saved_summary_subtitle(locked: bool, saved: Option<&[Saved]>) -> String {
    if locked {
        return tr!("locked");
    }
    match saved {
        None => tr!("locked"),
        Some([]) => tr!("none-saved"),
        Some(items) => tr!("saved-passwords-count", count = items.len()),
    }
}

fn ssh_keys_summary_subtitle(keys: &[SshKey]) -> String {
    let total = tr!("ssh-keys-count", count = keys.len());
    let unlocked = keys.iter().filter(|key| key.loaded).count();
    if unlocked > 0 {
        format!(
            "{total} · {}",
            tr!("ssh-keys-unlocked-count", count = unlocked)
        )
    } else {
        total
    }
}

fn ssh_key_row(key: &SshKey) -> View<Shown> {
    let mut suffixes: Vec<View<_>> = vec![
        label(if key.loaded {
            tr!("unlocked")
        } else {
            tr!("locked")
        })
        .opacity(DIM)
        .align(Align::End, Align::Center)
        .into(),
    ];
    if key.loaded {
        suffixes.push(row_button(
            "changes-prevent-symbolic",
            &tr!("lock"),
            Shown::Privacy(Message::LockKey(key.path.clone())),
        ));
    }
    list_row(key.name.clone())
        .subtitle(key.path.clone())
        .suffixes(suffixes)
        .key(key.path.clone())
        .into()
}

fn saved_row(saved: &Saved) -> View<Shown> {
    let date = jiff::Timestamp::from_second(i64::try_from(saved.modified).unwrap_or(0))
        .map(|date| {
            let day = date.to_zoned_datetime(jiff::tz::TimeZone::system()).date();
            meridian_time::date(day, meridian_time::Written::DayMonthYear)
        })
        .unwrap_or_default();
    let subtitle = match (saved.app.is_empty(), date.is_empty()) {
        (false, false) => format!("{} · {date}", saved.app),
        (false, true) => saved.app.clone(),
        (true, _) => date,
    };
    let warning = if saved.app_secret {
        tr!("app-locks-the-passwords-it-keeps", app = &saved.app)
    } else {
        tr!("the-app-that-saved-it-will")
    };
    list_row(saved.label.clone())
        .subtitle(subtitle)
        .suffix(row_button(
            "user-trash-symbolic",
            &tr!("delete"),
            Shown::Privacy(Message::AskDelete {
                path: saved.path.clone(),
                label: saved.label.clone(),
                warning,
            }),
        ))
        .key(saved.path.clone())
        .into()
}

fn resolve_app_names(
    app_ids: Vec<String>,
    catalog: Option<&[DesktopEntry]>,
) -> HashMap<String, String> {
    app_ids
        .into_iter()
        .filter_map(|app_id| {
            let info = app_catalog::find_or_disk(catalog, &app_id)?;
            Some((app_id, info.name()))
        })
        .collect()
}

fn app_of(
    attributes: &HashMap<String, String>,
    app_names: &HashMap<String, String>,
    ssh_label: &str,
) -> String {
    match attributes.get("xdg:schema").map(String::as_str) {
        Some("org.hexmoss.meridian.keyring.SshKey") => ssh_label.to_owned(),
        Some(APP_SECRET) => attributes
            .get("app_id")
            .map(|app_id| {
                app_names
                    .get(app_id)
                    .cloned()
                    .unwrap_or_else(|| app_id.clone())
            })
            .unwrap_or_default(),
        schema => attributes
            .get("application")
            .cloned()
            .or_else(|| schema.map(ToOwned::to_owned))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests;
