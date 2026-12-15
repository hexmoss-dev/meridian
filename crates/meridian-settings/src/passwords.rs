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

use futures_util::StreamExt;
use meridian_loop::bus::object_path;
use meridian_services::secret::{
    self, COLLECTION, ITEM, SERVICE as SECRETS, SERVICE_IFACE as SERVICE, SERVICE_PATH,
};
use meridian_toolkit::{
    Align, Sender, View, Widget, WidgetInput, WidgetLayout, WidgetLook, card_list, dialog, icon,
    label, list_row, section, sections,
    style::{DIM, DISABLED},
};

use serde::Serialize;
use zbus::{
    Connection,
    zvariant::{DynamicType, OwnedObjectPath},
};

use crate::{
    bus::{Properties, get},
    privacy::Message,
    rows::row_button,
    window::{Message as Shown, Ui},
};

const DIALOG_WIDTH: f32 = 460.0;
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const SESSION: &str = "/org/freedesktop/secrets/collection/session";
const KEYRING_PATH: &str = "/io/github/meridian_de/Keyring";
const KEYRING: &str = "io.github.meridian_de.Keyring1";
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

/// Follows the keyrings, telling the page what they hold as it changes.
pub struct Passwords {
    connection: Connection,
    sender: Sender<Shown>,
    /// Counts readings, so that only the latest is told.
    reading: Cell<u64>,
    due: Cell<bool>,
    following: RefCell<Option<meridian_loop::Task>>,
}

/// Starts following the keyrings once the session bus is there.
pub fn follow(sender: &Sender<Shown>) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        // Whatever the keyring says changed, and the keyring coming or going.
        let followed = async {
            let connection = meridian_loop::bus::session().await?;
            // Apps writing their secrets have the keyring say so as often as
            // they like: what it says is taken as soon as it is followed.
            let there = meridian_loop::bus::presence(&connection, SECRETS)
                .await?
                .skip(1)
                .map(drop);
            let said = meridian_loop::bus::signals_of(&connection, SECRETS)
                .await?
                .map(drop);
            zbus::Result::Ok((connection, futures_util::stream::select(said, there)))
        };
        let (connection, told) = match followed.await {
            Ok(followed) => followed,
            Err(error) => {
                tracing::warn!("no session bus to read the keyrings from: {error}");
                return;
            }
        };
        let passwords = Rc::new(Passwords {
            connection,
            sender: sender.clone(),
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
        passwords.show();
        sender.send(Shown::Privacy(Message::Passwords(Rc::clone(&passwords))));
    });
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

    fn show(self: &Rc<Self>) {
        let reading = self.reading.get() + 1;
        self.reading.set(reading);
        let passwords = Rc::clone(self);
        meridian_loop::spawn(async move {
            let keyrings = passwords.read_keyrings().await;
            let login = keyrings.iter().find(|keyring| keyring.path == LOGIN);
            let saved = match login {
                Some(login) if !login.locked => Some(passwords.read_saved().await),
                _ => None,
            };
            let login_locked = login.map(|login| login.locked);
            let keys = passwords.read_keys().await;
            if passwords.reading.get() == reading {
                passwords
                    .sender
                    .send(Shown::Privacy(Message::Keyrings(Rc::new(Read {
                        keyrings,
                        saved,
                        login_locked,
                        keys,
                    }))));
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
        let mut keyrings = Vec::new();
        for path in paths.iter().filter(|path| path.as_str() != SESSION) {
            let properties = self.properties(path.as_str(), COLLECTION).await;
            keyrings.push(Keyring {
                path: path.as_str().to_owned(),
                label: get(&properties, "Label").unwrap_or_default(),
                locked: get(&properties, "Locked").unwrap_or(true),
            });
        }
        keyrings
            .sort_by_cached_key(|keyring| (keyring.path != LOGIN, keyring.label.to_lowercase()));
        keyrings
    }

    async fn read_saved(&self) -> Vec<Saved> {
        let paths: Vec<OwnedObjectPath> =
            get(&self.properties(LOGIN, COLLECTION).await, "Items").unwrap_or_default();
        let mut raw = Vec::with_capacity(paths.len());
        let mut app_ids = Vec::new();
        for path in &paths {
            let properties = self.properties(path.as_str(), ITEM).await;
            let attributes: HashMap<String, String> =
                get(&properties, "Attributes").unwrap_or_default();
            if attributes.get("xdg:schema").map(String::as_str) == Some(APP_SECRET)
                && let Some(app_id) = attributes.get("app_id")
                && !app_ids.contains(app_id)
            {
                app_ids.push(app_id.clone());
            }
            raw.push((
                path.as_str().to_owned(),
                get(&properties, "Label").unwrap_or_default(),
                attributes,
                get(&properties, "Modified").unwrap_or_default(),
            ));
        }
        let app_names = meridian_loop::off_thread(move || resolve_app_names(app_ids))
            .await
            .unwrap_or_default();
        let ssh_label = tr!("ssh-key-passphrase");
        let mut saved: Vec<Saved> = raw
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
                    let words = match error {
                        zbus::Error::MethodError(_, Some(words), _) => words,
                        error => error.to_string(),
                    };
                    passwords
                        .sender
                        .send(Shown::Privacy(Message::Failed(words)));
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

/// The single compact Keyrings section for Privacy & Security.
pub fn group(read: &Read) -> View<Shown> {
    let mut rows: Vec<View<Shown>> = read.keyrings.iter().map(keyring_row).collect();
    if let Some(locked) = read.login_locked {
        rows.push(saved_summary_row(locked, read.saved.as_deref()));
    }
    if !read.keys.is_empty() {
        rows.push(ssh_keys_summary_row(&read.keys));
    }
    if rows.is_empty() {
        return section(tr!("keyrings"))
            .description(tr!("no-login-keyring-yet"))
            .key("keyrings")
            .into();
    }
    section(tr!("keyrings"))
        .contents(Some(card_list(rows)))
        .key("keyrings")
        .into()
}

/// Scrollable dialog listing saved passwords in the login keyring.
pub fn saved_dialog(ui: &Ui, read: &Read) -> View<Shown> {
    let content = match (read.login_locked, read.saved.as_deref()) {
        (Some(false), Some([])) => section("").description(tr!("none-saved")),
        (Some(false), Some(saved)) => {
            let rows: Vec<View<Shown>> = saved.iter().map(saved_row).collect();
            section("").contents(Some(card_list(rows)))
        }
        _ => section("").description(tr!("locked")),
    };
    let body = sections([content])
        .scrolled()
        .max_content_size(ui.dialog_room());
    dialog(tr!("saved-passwords"), Shown::Privacy(Message::Close), body)
        .width(DIALOG_WIDTH)
        .into()
}

/// Scrollable dialog listing SSH keys from `~/.ssh`.
pub fn ssh_keys_dialog(ui: &Ui, read: &Read) -> View<Shown> {
    let rows: Vec<View<Shown>> = read.keys.iter().map(ssh_key_row).collect();
    let body = sections([section("").contents((!rows.is_empty()).then(|| card_list(rows)))])
        .scrolled()
        .max_content_size(ui.dialog_room());
    dialog(tr!("ssh-keys"), Shown::Privacy(Message::Close), body)
        .width(DIALOG_WIDTH)
        .into()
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

fn saved_summary_row(locked: bool, saved: Option<&[Saved]>) -> View<Shown> {
    let openable = !locked && saved.is_some();
    let row = list_row(tr!("saved-passwords"))
        .subtitle(saved_summary_subtitle(locked, saved))
        .suffix(
            icon("go-next-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Center, Align::Center),
        )
        .key("saved");
    if openable {
        row.on_press(Shown::Privacy(Message::OpenSaved)).into()
    } else {
        row.enabled(false).opacity(DISABLED).into()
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

fn ssh_keys_summary_row(keys: &[SshKey]) -> View<Shown> {
    list_row(tr!("ssh-keys"))
        .subtitle(ssh_keys_summary_subtitle(keys))
        .suffix(
            icon("go-next-symbolic", 16.0)
                .opacity(DIM)
                .align(Align::Center, Align::Center),
        )
        .on_press(Shown::Privacy(Message::OpenSshKeys))
        .key("keys")
        .into()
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

fn resolve_app_names(app_ids: Vec<String>) -> HashMap<String, String> {
    app_ids
        .into_iter()
        .filter_map(|app_id| {
            let info = meridian_desktop::apps::find(&app_id)?;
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
        Some("io.github.meridian_de.keyring.SshKey") => ssh_label.to_owned(),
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
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use meridian_testing::{Bus, Reply, Service, value};
    use meridian_toolkit::surface::{Component, Surface};
    use meridian_toolkit::testing::Driver;

    use super::*;

    struct Sink(Rc<RefCell<Vec<Shown>>>);

    impl Component for Sink {
        type Message = Shown;
        fn update(&mut self, message: Shown) {
            self.0.borrow_mut().push(message);
        }
        fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
            Vec::new()
        }
    }

    const SERVICE_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Service">
      <method name="ChangeLock"><arg type="o" direction="in"/><arg type="o" direction="out"/></method>
      <property name="Collections" type="ao" access="read"/>
    </interface></node>"#;
    const PROMPT_XML: &str = r#"<node><interface name="org.freedesktop.Secret.Prompt">
      <method name="Prompt"><arg type="s" direction="in"/></method>
      <signal name="Completed"><arg type="b"/><arg type="v"/></signal>
    </interface></node>"#;
    const KEYRING_XML: &str = r#"<node><interface name="io.github.meridian_de.Keyring1">
      <method name="SshKeys"><arg type="a(ssb)" direction="out"/></method>
    </interface></node>"#;
    const PROMPT_PATH: &str = "/org/freedesktop/secrets/prompt/1";

    #[test]
    fn prompted_action_waits_for_completed_before_refreshing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bus = Bus::start(dir.path());
        let service = Service::builder(SECRETS)
            .object_with_properties(
                SERVICE_PATH,
                SERVICE_XML,
                [("Collections", value(Vec::<OwnedObjectPath>::new()))],
                |call, _| {
                    Ok(if call.method == "ChangeLock" {
                        Reply::with((object_path(PROMPT_PATH),))
                    } else {
                        Reply::empty()
                    })
                },
            )
            .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
            .object(KEYRING_PATH, KEYRING_XML, |_| {
                Ok(Reply::with((Vec::<(String, String, bool)>::new(),)))
            })
            .start(bus.address());

        let received = Rc::new(RefCell::new(Vec::new()));
        let sink_log = Rc::clone(&received);
        let mut driver = Driver::new(move |_| Sink(sink_log));
        let sender = driver.sender();

        let connection = zbus::block_on(async {
            zbus::connection::Builder::address(bus.address())
                .expect("bus address")
                .build()
                .await
                .expect("bus connection")
        });
        let passwords = Rc::new(Passwords {
            connection,
            sender,
            reading: Cell::new(0),
            due: Cell::new(false),
            following: RefCell::default(),
        });

        passwords.change(LOGIN);
        let deadline = Instant::now() + Duration::from_secs(3);
        while service.calls_to("Prompt").is_empty() && Instant::now() < deadline {
            driver.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(service.calls_to("Prompt").len(), 1, "Prompt must be called");

        for _ in 0..10 {
            driver.settle();
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            service.calls_to("SshKeys").is_empty(),
            "must not refresh keyring list before Prompt.Completed fires"
        );

        service.emit(
            PROMPT_PATH,
            secret::PROMPT,
            "Completed",
            &(false, value(0_u32)),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while service.calls_to("SshKeys").is_empty() && Instant::now() < deadline {
            driver.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            service.calls_to("SshKeys").len(),
            1,
            "must refresh keyring list once Prompt.Completed fires"
        );
    }

    #[test]
    fn prompted_action_returns_when_secrets_service_vanishes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bus = Bus::start(dir.path());
        let service = Service::builder(SECRETS)
            .object_with_properties(
                SERVICE_PATH,
                SERVICE_XML,
                [("Collections", value(Vec::<OwnedObjectPath>::new()))],
                |call, _| {
                    Ok(if call.method == "ChangeLock" {
                        Reply::with((object_path(PROMPT_PATH),))
                    } else {
                        Reply::empty()
                    })
                },
            )
            .object(PROMPT_PATH, PROMPT_XML, |_| Ok(Reply::empty()))
            .start(bus.address());

        let received = Rc::new(RefCell::new(Vec::new()));
        let sink_log = Rc::clone(&received);
        let mut driver = Driver::new(move |_| Sink(sink_log));
        let sender = driver.sender();

        let connection = zbus::block_on(async {
            zbus::connection::Builder::address(bus.address())
                .expect("bus address")
                .build()
                .await
                .expect("bus connection")
        });
        let passwords = Rc::new(Passwords {
            connection,
            sender,
            reading: Cell::new(0),
            due: Cell::new(false),
            following: RefCell::default(),
        });

        passwords.change(LOGIN);
        let deadline = Instant::now() + Duration::from_secs(3);
        while service.calls_to("Prompt").is_empty() && Instant::now() < deadline {
            driver.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(service.calls_to("Prompt").len(), 1);
        drop(service);

        let deadline = Instant::now() + Duration::from_secs(3);
        while received.borrow().is_empty() && Instant::now() < deadline {
            driver.settle();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !received.borrow().is_empty(),
            "prompt waiter must unblock and refresh when secrets owner vanishes"
        );
    }

    #[test]
    fn app_of_uses_preresolved_desktop_names_without_sync_lookup() {
        let resolved = HashMap::from([("org.example.App".to_owned(), "Example App".to_owned())]);
        let attrs = HashMap::from([
            ("xdg:schema".to_owned(), APP_SECRET.to_owned()),
            ("app_id".to_owned(), "org.example.App".to_owned()),
        ]);
        assert_eq!(app_of(&attrs, &resolved, "SSH key"), "Example App");

        let fallback = HashMap::from([
            ("xdg:schema".to_owned(), APP_SECRET.to_owned()),
            ("app_id".to_owned(), "org.example.Unknown".to_owned()),
        ]);
        assert_eq!(
            app_of(&fallback, &resolved, "SSH key"),
            "org.example.Unknown"
        );
    }

    fn sample_saved(label: &str) -> Saved {
        Saved {
            path: format!("/org/freedesktop/secrets/collection/login/{label}"),
            label: label.to_owned(),
            app: "Browser".to_owned(),
            modified: 1_700_000_000,
            app_secret: false,
        }
    }

    fn sample_key(name: &str, loaded: bool) -> SshKey {
        SshKey {
            path: format!("/home/user/.ssh/{name}"),
            name: name.to_owned(),
            loaded,
        }
    }

    #[test]
    fn saved_summary_subtitle_reflects_lock_and_count() {
        assert_eq!(saved_summary_subtitle(true, None), "Locked");
        assert_eq!(saved_summary_subtitle(false, None), "Locked");
        assert_eq!(saved_summary_subtitle(false, Some(&[])), "None saved");
        assert_eq!(
            saved_summary_subtitle(false, Some(&[sample_saved("one")])),
            "1 saved"
        );
        assert_eq!(
            saved_summary_subtitle(false, Some(&[sample_saved("one"), sample_saved("two")])),
            "2 saved"
        );
    }

    #[test]
    fn ssh_keys_summary_subtitle_reflects_total_and_unlocked() {
        assert_eq!(
            ssh_keys_summary_subtitle(&[sample_key("id_ed25519", false)]),
            "1 key"
        );
        assert_eq!(
            ssh_keys_summary_subtitle(&[
                sample_key("id_ed25519", false),
                sample_key("id_rsa", false),
            ]),
            "2 keys"
        );
        assert_eq!(
            ssh_keys_summary_subtitle(&[
                sample_key("id_ed25519", true),
                sample_key("id_rsa", false),
            ]),
            "2 keys · 1 unlocked"
        );
    }
}
