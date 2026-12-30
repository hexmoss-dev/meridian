//! Global shortcuts: an app's shortcuts working whatever window has the
//! keyboard, once the user allows them, and changed in Settings.

use crate::support;
use std::{collections::HashMap, sync::mpsc};

use meridian_config::groups;
use meridian_testing::{Session, value, wait_until};
use support::{BACKEND, OBJECT, Portal, Props, SignalLog, get, object_path, response};
use zbus::OwnedObjectPath;

const INTERFACE: &str = "GlobalShortcuts";
const APP: &str = "org.example.Talk";
const OTHER_APP: &str = "org.example.Notes";
const PORTAL_APP: &str = "xdg-desktop-portal-meridian";

type Described = Vec<(String, Props)>;

struct Shortcuts {
    portal: Portal,
    asked: std::cell::Cell<u32>,
    heard: Heard,
}

impl Shortcuts {
    fn start() -> Self {
        Self::start_with(Portal::start())
    }

    fn start_accessible() -> Self {
        Self::start_with(Portal::start_in(Session::builder().accessible().start()))
    }

    fn start_with(portal: Portal) -> Self {
        let heard = Heard::listen(&portal);
        Self {
            portal,
            asked: std::cell::Cell::new(0),
            heard,
        }
    }

    fn start_bind(
        &self,
        session: &str,
        shortcuts: &[(&str, &str, &str)],
    ) -> mpsc::Receiver<zbus::Result<zbus::Message>> {
        let asked: Vec<(String, Props)> = shortcuts
            .iter()
            .map(|(id, description, trigger)| {
                let mut details = HashMap::from([("description".to_owned(), value(*description))]);
                if !trigger.is_empty() {
                    details.insert("preferred_trigger".to_owned(), value(*trigger));
                }
                ((*id).to_owned(), details)
            })
            .collect();
        self.portal.call(
            INTERFACE,
            "BindShortcuts",
            (
                object_path(&self.path("request")),
                object_path(session),
                asked,
                String::new(),
                Props::new(),
            ),
        )
    }

    fn dialog_texts(&self) -> Vec<String> {
        self.portal
            .session
            .access()
            .views(PORTAL_APP)
            .into_iter()
            .map(|view| view.name)
            .collect()
    }

    fn wait_dialog_text(&self, needle: &str) {
        self.portal.session.compositor().wait_window("Shortcuts");
        wait_until(&format!("dialog text containing {needle:?}"), || {
            self.dialog_texts().iter().any(|text| text.contains(needle))
        });
    }

    fn path(&self, what: &str) -> String {
        self.asked.set(self.asked.get() + 1);
        format!("{OBJECT}/{what}/test/{}", self.asked.get())
    }

    fn create(&self, app_id: &str) -> String {
        let (handle, session) = (self.path("request"), self.path("session"));
        let answer = self.portal.call(
            INTERFACE,
            "CreateSession",
            (
                object_path(&handle),
                object_path(&session),
                app_id.to_owned(),
                Props::new(),
            ),
        );
        assert_eq!(response(&answer).0, 0);
        session
    }

    fn bind(
        &self,
        session: &str,
        shortcuts: &[(&str, &str, &str)],
        keys: Option<&[&str]>,
    ) -> (u32, Described) {
        let asked: Vec<(String, Props)> = shortcuts
            .iter()
            .map(|(id, description, trigger)| {
                let mut details = HashMap::from([("description".to_owned(), value(*description))]);
                if !trigger.is_empty() {
                    details.insert("preferred_trigger".to_owned(), value(*trigger));
                }
                ((*id).to_owned(), details)
            })
            .collect();
        let answer = self.portal.call(
            INTERFACE,
            "BindShortcuts",
            (
                object_path(&self.path("request")),
                object_path(session),
                asked,
                String::new(),
                Props::new(),
            ),
        );
        if let Some(keys) = keys {
            self.portal.answer("Shortcuts", keys);
        }
        let (code, results) = response(&answer);
        let described = results.get("shortcuts").and_then(get).unwrap_or_default();
        (code, described)
    }

    fn close(&self, session: &str) {
        let closed = self.portal.call_at(session, "Session", "Close", ());
        closed
            .recv_timeout(meridian_testing::PATIENCE)
            .expect("an answer")
            .expect("closed");
    }

    fn kept(&self) -> Vec<String> {
        (self
            .portal
            .session
            .config()
            .get::<groups::Shortcuts>()
            .apps
            .into_iter())
        .map(|shortcut| shortcut.accelerator)
        .collect()
    }
}

fn triggers(described: &Described) -> Vec<(String, String)> {
    described
        .iter()
        .map(|(id, details)| {
            let trigger = details
                .get("trigger_description")
                .and_then(get::<String>)
                .unwrap_or_default();
            (id.clone(), trigger)
        })
        .collect()
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(id, trigger)| ((*id).to_owned(), (*trigger).to_owned()))
        .collect()
}

struct Heard {
    signals: SignalLog,
}

impl Heard {
    fn listen(portal: &Portal) -> Self {
        let signals = SignalLog::subscribe(
            &portal.connection,
            Some(BACKEND),
            "org.freedesktop.impl.portal.GlobalShortcuts",
            None,
            Some(OBJECT),
        );
        portal.version(INTERFACE);
        Self { signals }
    }

    fn wait_used(&self, session: &str, id: &str, count: usize) -> Vec<String> {
        let mut used = Vec::new();
        wait_until("the shortcut used", || {
            used = self
                .signals
                .snapshot()
                .iter()
                .filter(|(_, message)| {
                    message
                        .body()
                        .deserialize::<(OwnedObjectPath, String, u64, Props)>()
                        .is_ok_and(|(path, used, ..)| path.as_str() == session && used == id)
                })
                .map(|(name, _)| name.clone())
                .collect();
            used.len() >= count
        });
        used
    }

    fn wait_changed(&self, session: &str) -> Described {
        self.signals.wait("the shortcuts changed", |name, message| {
            let (path, described) = message
                .body()
                .deserialize::<(OwnedObjectPath, Described)>()
                .ok()?;
            (name == "ShortcutsChanged" && path.as_str() == session).then_some(described)
        })
    }
}

#[test]
fn shortcuts_allowed_work_in_any_window() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    let (code, described) = shortcuts.bind(
        &session,
        &[
            ("mute", "Mute", "CTRL+ALT+m"),
            ("menu", "Open the menu", ""),
        ],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    assert_eq!(
        triggers(&described),
        pairs(&[("mute", "Ctrl+Alt+M"), ("menu", "")])
    );
    compositor.chord(&["Control_L", "Alt_L", "m"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "mute", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn an_app_allowed_once_is_not_asked_again() {
    let shortcuts = Shortcuts::start();
    let first = shortcuts.create(APP);
    shortcuts.bind(
        &first,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    shortcuts.close(&first);
    assert_eq!(shortcuts.kept(), ["<Control><Alt>m"]);

    let second = shortcuts.create(APP);
    let (code, described) = shortcuts.bind(&second, &[("mute", "Mute", "CTRL+ALT+k")], None);
    assert_eq!(code, 0);
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+M")]));
    assert_eq!(shortcuts.portal.dialogs("Shortcuts"), 0);
}

#[test]
fn shortcuts_not_allowed_are_neither_bound_nor_kept() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &session,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Escape"]),
    );
    assert_eq!(code, 1);
    assert_eq!(shortcuts.kept(), [""; 0]);
    compositor.chord(&["Control_L", "Alt_L", "m"]);
    compositor.settle();
    shortcuts.portal.version(INTERFACE);
    assert!(shortcuts.heard.signals.snapshot().is_empty());
}

#[test]
fn a_shortcut_changed_in_settings_moves_to_its_new_keys() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    shortcuts.bind(
        &session,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    (shortcuts.portal.session.config())
        .update(|kept: &mut groups::Shortcuts| {
            kept.apps = vec![groups::AppShortcut {
                app_id: APP.to_owned(),
                id: "mute".to_owned(),
                description: "Mute".to_owned(),
                accelerator: "<Control><Alt>j".to_owned(),
            }];
        })
        .expect("the shortcuts written");
    let described = shortcuts.heard.wait_changed(&session);
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+J")]));
    compositor.chord(&["Control_L", "Alt_L", "j"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "mute", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn a_shortcut_meridian_has_is_left_without_keys() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let (code, described) = shortcuts.bind(
        &session,
        &[("terminal", "Open a terminal", "LOGO+Return")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    assert_eq!(triggers(&described), pairs(&[("terminal", "")]));
    assert_eq!(shortcuts.kept(), [""]);
}

#[test]
fn closing_a_session_cancels_in_flight_bind_without_persisting() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let details = HashMap::from([
        ("description".to_owned(), value("Mute")),
        ("preferred_trigger".to_owned(), value("CTRL+ALT+m")),
    ]);
    let asked = vec![("mute".to_owned(), details)];
    let answer = shortcuts.portal.call(
        INTERFACE,
        "BindShortcuts",
        (
            object_path(&shortcuts.path("request")),
            object_path(&session),
            asked,
            String::new(),
            Props::new(),
        ),
    );
    shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");
    shortcuts.close(&session);
    let reply = answer
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("BindShortcuts finishes promptly when session closes")
        .expect("BindShortcuts returns a portal response");
    let (code, _): (u32, Props) = reply.body().deserialize().expect("response code");
    assert_ne!(code, 0, "closed session must not return Response::Success");
    wait_until("the Shortcuts dialog closed", || {
        shortcuts.portal.dialogs("Shortcuts") == 0
    });
    assert_eq!(shortcuts.kept(), [""; 0]);
}

#[test]
fn duplicate_shortcut_ids_are_deduplicated_on_bind() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let (code, described) = shortcuts.bind(
        &session,
        &[
            ("mute", "Mute", "CTRL+ALT+m"),
            ("mute", "Mute duplicate", "CTRL+ALT+k"),
        ],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+M")]));
    assert_eq!(shortcuts.kept(), ["<Control><Alt>m"]);
}

#[test]
fn disconnecting_caller_closes_global_shortcuts_session() {
    let mut shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &session,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);

    shortcuts.portal.reconnect_desktop();
    let list_missing = || {
        let answer = shortcuts.portal.call(
            INTERFACE,
            "ListShortcuts",
            (
                object_path(&shortcuts.path("request")),
                object_path(&session),
            ),
        );
        answer
            .recv_timeout(meridian_testing::PATIENCE)
            .expect("ListShortcuts answer")
            .is_err()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !list_missing() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        list_missing(),
        "global shortcuts session stayed open after caller disconnected"
    );
}

#[test]
fn request_close_during_bind_returns_other() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let handle = shortcuts.path("request");
    let details = HashMap::from([
        ("description".to_owned(), value("Mute")),
        ("preferred_trigger".to_owned(), value("CTRL+ALT+m")),
    ]);
    let answer = shortcuts.portal.call(
        INTERFACE,
        "BindShortcuts",
        (
            object_path(&handle),
            object_path(&session),
            vec![("mute".to_owned(), details)],
            String::new(),
            Props::new(),
        ),
    );
    shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");
    shortcuts
        .portal
        .call_at(&handle, "Request", "Close", ())
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("Close answered")
        .expect("Close succeeds");
    let reply = answer
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("BindShortcuts finishes")
        .expect("BindShortcuts returns response");
    let (code, _): (u32, Props) = reply.body().deserialize().expect("response code");
    assert_eq!(code, 2, "Request.Close must report Response::Other (2)");
    wait_until("the Shortcuts dialog closed", || {
        shortcuts.portal.dialogs("Shortcuts") == 0
    });
    assert_eq!(shortcuts.kept(), [""; 0]);
}

#[test]
fn concurrent_bind_shortcuts_are_serialized_per_session() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let first_handle = shortcuts.path("request");
    let second_handle = shortcuts.path("request");
    let first_details = HashMap::from([
        ("description".to_owned(), value("Mute")),
        ("preferred_trigger".to_owned(), value("CTRL+ALT+m")),
    ]);
    let second_details = HashMap::from([
        ("description".to_owned(), value("Push to talk")),
        ("preferred_trigger".to_owned(), value("CTRL+ALT+p")),
    ]);
    let first = shortcuts.portal.call(
        INTERFACE,
        "BindShortcuts",
        (
            object_path(&first_handle),
            object_path(&session),
            vec![("mute".to_owned(), first_details)],
            String::new(),
            Props::new(),
        ),
    );
    shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");
    let second = shortcuts.portal.call(
        INTERFACE,
        "BindShortcuts",
        (
            object_path(&second_handle),
            object_path(&session),
            vec![("ptt".to_owned(), second_details)],
            String::new(),
            Props::new(),
        ),
    );
    // While the first BindShortcuts waits for approval, the second must stay
    // queued rather than opening a second dialog or mutating session state.
    shortcuts.portal.version(INTERFACE);
    assert_eq!(shortcuts.portal.dialogs("Shortcuts"), 1);

    // Cancel the queued second request via Request.Close -> Response::Other (2).
    shortcuts
        .portal
        .call_at(&second_handle, "Request", "Close", ())
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("Close answered")
        .expect("Close succeeds");
    let second_reply = second
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("queued BindShortcuts finishes on Request.Close")
        .expect("queued BindShortcuts returns response");
    let (second_code, _): (u32, Props) = second_reply.body().deserialize().expect("response code");
    assert_eq!(second_code, 2);

    // Approve the first BindShortcuts and confirm its binding succeeds intact.
    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let first_reply = first
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("first BindShortcuts finishes")
        .expect("first BindShortcuts returns response");
    let (first_code, results): (u32, Props) =
        first_reply.body().deserialize().expect("response code");
    assert_eq!(first_code, 0);
    let described: Vec<(String, Props)> = results["shortcuts"].clone().try_into().expect("list");
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+M")]));
}

#[test]
fn closed_session_receives_no_shortcuts_changed_after_config_update() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &session,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    shortcuts.close(&session);

    (shortcuts.portal.session.config())
        .update(|kept: &mut groups::Shortcuts| {
            kept.apps = vec![groups::AppShortcut {
                app_id: APP.to_owned(),
                id: "mute".to_owned(),
                description: "Mute".to_owned(),
                accelerator: "<Control><Alt>j".to_owned(),
            }];
        })
        .expect("shortcuts config updated");
    shortcuts.portal.version(INTERFACE);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        shortcuts
            .heard
            .signals
            .snapshot()
            .iter()
            .all(|(name, _)| name != "ShortcutsChanged"),
        "closed session must not emit ShortcutsChanged"
    );
}

#[test]
fn desktop_shortcut_conflict_warns_in_dialog_and_leaves_shortcut_unbound() {
    let shortcuts = Shortcuts::start_accessible();
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            kept.actions.insert(
                "pick-color".to_owned(),
                vec!["<Control><Shift>c".to_owned()],
            );
        })
        .expect("desktop shortcut configured");

    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    let answer = shortcuts.start_bind(
        &session,
        &[
            ("copy", "Copy selection", "Ctrl+Shift+C"),
            ("mute", "Mute", "CTRL+ALT+m"),
        ],
    );
    shortcuts.wait_dialog_text("Ctrl+Shift+C is already used by a desktop shortcut.");
    let texts = shortcuts.dialog_texts();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("1 requested shortcut is already in use")),
        "missing conflict banner in dialog texts: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "No shortcut"),
        "conflicting shortcut must show unbound label: {texts:?}"
    );

    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let (code, results) = response(&answer);
    let described: Described = results.get("shortcuts").and_then(get).unwrap_or_default();
    assert_eq!(code, 0);
    assert_eq!(
        triggers(&described),
        pairs(&[("copy", ""), ("mute", "Ctrl+Alt+M")])
    );
    assert_eq!(shortcuts.kept(), ["", "<Control><Alt>m"]);

    compositor.chord(&["Control_L", "Alt_L", "m"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "mute", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn custom_shortcut_conflict_warns_in_dialog_and_leaves_shortcut_unbound() {
    let shortcuts = Shortcuts::start_accessible();
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            kept.custom.push(groups::CustomShortcut {
                name: "Paste Plain".to_owned(),
                command: "true".to_owned(),
                accelerator: "<Control><Shift>v".to_owned(),
            });
        })
        .expect("custom shortcut configured");

    let session = shortcuts.create(APP);
    let answer = shortcuts.start_bind(&session, &[("paste", "Paste plain", "Ctrl+Shift+V")]);
    shortcuts.wait_dialog_text("Ctrl+Shift+V is already used by custom shortcut “Paste Plain”.");
    let texts = shortcuts.dialog_texts();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("1 requested shortcut is already in use")),
        "missing conflict banner in dialog texts: {texts:?}"
    );

    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let (code, results) = response(&answer);
    let described: Described = results.get("shortcuts").and_then(get).unwrap_or_default();
    assert_eq!(code, 0);
    assert_eq!(triggers(&described), pairs(&[("paste", "")]));
    assert_eq!(shortcuts.kept(), [""]);
}

#[test]
fn other_app_conflict_warns_keeps_owner_bound_and_supports_settings_rebind() {
    let shortcuts = Shortcuts::start_accessible();
    let compositor = shortcuts.portal.session.compositor();

    let first_session = shortcuts.create(APP);
    let (first_code, first_described) = shortcuts.bind(
        &first_session,
        &[("undo", "Undo", "Ctrl+Shift+Z")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(first_code, 0);
    assert_eq!(
        triggers(&first_described),
        pairs(&[("undo", "Ctrl+Shift+Z")])
    );

    let second_session = shortcuts.create(OTHER_APP);
    let second_answer = shortcuts.start_bind(&second_session, &[("undo", "Undo", "Ctrl+Shift+Z")]);
    shortcuts.wait_dialog_text(&format!("Ctrl+Shift+Z is already used by {APP}."));
    let texts = shortcuts.dialog_texts();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("1 requested shortcut is already in use")),
        "missing conflict banner in dialog texts: {texts:?}"
    );

    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let (second_code, second_results) = response(&second_answer);
    let second_described: Described = second_results
        .get("shortcuts")
        .and_then(get)
        .unwrap_or_default();
    assert_eq!(second_code, 0);
    assert_eq!(triggers(&second_described), pairs(&[("undo", "")]));

    // Original owner keeps receiving Ctrl+Shift+Z.
    compositor.chord(&["Control_L", "Shift_L", "z"]);
    assert_eq!(
        shortcuts.heard.wait_used(&first_session, "undo", 2),
        ["Activated", "Deactivated"]
    );

    // Assigning a free binding to the second app in Settings emits ShortcutsChanged
    // for that app and routes the new chord to it.
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            if let Some(entry) = kept
                .apps
                .iter_mut()
                .find(|entry| entry.app_id == OTHER_APP && entry.id == "undo")
            {
                entry.accelerator = "<Control><Alt>b".to_owned();
            }
        })
        .expect("second app shortcut updated");
    let changed = shortcuts.heard.wait_changed(&second_session);
    assert_eq!(triggers(&changed), pairs(&[("undo", "Ctrl+Alt+B")]));
    compositor.chord(&["Control_L", "Alt_L", "b"]);
    assert_eq!(
        shortcuts.heard.wait_used(&second_session, "undo", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn empty_and_malformed_triggers_stay_unbound_without_conflict_warning() {
    let shortcuts = Shortcuts::start_accessible();
    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    let answer = shortcuts.start_bind(
        &session,
        &[
            ("empty", "Empty trigger", ""),
            ("trailing-plus", "Trailing plus", "CTRL+"),
            ("unknown-tag", "Unknown tag", "<Hyper>x"),
            ("control-char", "Control newline", "CTRL+m\n"),
            ("modifier-only", "Modifier only", "CTRL+Control_L"),
            ("valid", "Toggle bar", "Ctrl+Shift+B"),
        ],
    );
    shortcuts.wait_dialog_text("Ctrl+Shift+B");
    let texts = shortcuts.dialog_texts();
    assert!(
        texts.iter().all(|text| !text.contains("already in use")),
        "malformed or empty triggers must not show conflict banner: {texts:?}"
    );

    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let (code, results) = response(&answer);
    let described: Described = results.get("shortcuts").and_then(get).unwrap_or_default();
    assert_eq!(code, 0);
    assert_eq!(
        triggers(&described),
        pairs(&[
            ("empty", ""),
            ("trailing-plus", ""),
            ("unknown-tag", ""),
            ("control-char", ""),
            ("modifier-only", ""),
            ("valid", "Ctrl+Shift+B"),
        ])
    );
    assert_eq!(shortcuts.kept(), ["", "", "", "", "", "<Shift><Control>b"]);

    compositor.chord(&["Control_L", "Shift_L", "b"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "valid", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn many_conflicting_shortcuts_scroll_within_bounded_dialog_height() {
    let shortcuts = Shortcuts::start();
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            kept.actions.insert(
                "pick-color".to_owned(),
                vec!["<Control><Shift>c".to_owned()],
            );
        })
        .expect("desktop shortcut configured");

    let session = shortcuts.create(APP);
    let specs: Vec<(String, String, &str)> = (0..16)
        .map(|idx| {
            (
                format!("act-{idx}"),
                format!("Action {idx}"),
                "Ctrl+Shift+C",
            )
        })
        .collect();
    let asked: Vec<(&str, &str, &str)> = specs
        .iter()
        .map(|(id, desc, trigger)| (id.as_str(), desc.as_str(), *trigger))
        .collect();
    let answer = shortcuts.start_bind(&session, &asked);
    let dialog = shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");
    assert!(
        dialog.height <= 680,
        "16 conflicting shortcuts overflowed dialog height: {} px",
        dialog.height
    );
    shortcuts.portal.answer("Shortcuts", &["Tab", "space"]);
    let (code, _) = response(&answer);
    assert_eq!(code, 0);
}

#[test]
fn configure_shortcuts_rejects_unknown_session_handle() {
    let shortcuts = Shortcuts::start();
    let reply = shortcuts
        .portal
        .call(
            INTERFACE,
            "ConfigureShortcuts",
            (
                object_path("/org/freedesktop/portal/desktop/session/missing"),
                String::new(),
                Props::new(),
            ),
        )
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("ConfigureShortcuts answered");
    assert!(
        reply.is_err(),
        "ConfigureShortcuts must reject an unknown session handle"
    );
}

#[test]
fn oversized_bind_shortcuts_batch_is_capped() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let long_desc = "x".repeat(1024);
    let specs: Vec<(String, &str, &str)> = (0..80)
        .map(|idx| (format!("act-{idx}"), long_desc.as_str(), ""))
        .collect();
    let asked: Vec<(&str, &str, &str)> = specs
        .iter()
        .map(|(id, desc, trigger)| (id.as_str(), *desc, *trigger))
        .collect();
    let (code, described) = shortcuts.bind(&session, &asked, Some(&["Tab", "space"]));
    assert_eq!(code, 0);
    assert_eq!(described.len(), 64);
    let first_desc = described[0]
        .1
        .get("description")
        .and_then(get::<String>)
        .expect("description present");
    assert!(
        first_desc.len() <= 512,
        "description exceeded cap: {} bytes",
        first_desc.len()
    );
}
#[test]
fn list_shortcuts_before_bind_returns_persisted_app_shortcuts() {
    let shortcuts = Shortcuts::start();
    let first = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &first,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    shortcuts.close(&first);

    let second = shortcuts.create(APP);
    let reply = shortcuts.portal.call(
        INTERFACE,
        "ListShortcuts",
        (
            object_path(&shortcuts.path("request")),
            object_path(&second),
        ),
    );
    let (list_code, results) = response(&reply);
    assert_eq!(list_code, 0);
    let described: Described = results.get("shortcuts").and_then(get).unwrap_or_default();
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+M")]));
    assert_eq!(
        described[0].1.get("description").and_then(get::<String>),
        Some("Mute".to_owned())
    );

    let anon = shortcuts.create("");
    let anon_reply = shortcuts.portal.call(
        INTERFACE,
        "ListShortcuts",
        (object_path(&shortcuts.path("request")), object_path(&anon)),
    );
    let (anon_code, anon_results) = response(&anon_reply);
    assert_eq!(anon_code, 0);
    let anon_described: Described = anon_results
        .get("shortcuts")
        .and_then(get)
        .unwrap_or_default();
    assert_eq!(triggers(&anon_described), pairs(&[]));
}

#[test]
fn excess_pending_bind_shortcuts_are_rejected_with_limits_exceeded() {
    let shortcuts = Shortcuts::start();
    let session = shortcuts.create(APP);
    let asked = [("a", "Action A", "")];
    let mut pending = Vec::new();
    for _ in 0..8 {
        pending.push(shortcuts.start_bind(&session, &asked));
    }
    let _dialog = shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");

    let overflow = shortcuts.start_bind(&session, &asked);
    let reply = overflow
        .recv_timeout(meridian_testing::PATIENCE)
        .expect("overflow BindShortcuts answered");
    assert_eq!(
        reply
            .as_ref()
            .err()
            .and_then(meridian_loop::bus::error_name)
            .as_deref(),
        Some("org.freedesktop.DBus.Error.LimitsExceeded"),
        "9th concurrent BindShortcuts must fail with LimitsExceeded, got {reply:?}"
    );
    drop(pending);
}

#[test]
fn swapping_chords_between_shortcuts_in_one_sync_binds_both() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    let session = shortcuts.create(APP);
    let (code, described) = shortcuts.bind(
        &session,
        &[
            ("play", "Play", "CTRL+ALT+p"),
            ("pause", "Pause", "CTRL+ALT+s"),
        ],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    assert_eq!(
        triggers(&described),
        pairs(&[("play", "Ctrl+Alt+P"), ("pause", "Ctrl+Alt+S")])
    );

    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            for entry in &mut kept.apps {
                if entry.app_id == APP && entry.id == "play" {
                    entry.accelerator = "<Control><Alt>s".to_owned();
                } else if entry.app_id == APP && entry.id == "pause" {
                    entry.accelerator = "<Control><Alt>p".to_owned();
                }
            }
        })
        .expect("swapped chords written");

    let changed = shortcuts.heard.wait_changed(&session);
    assert_eq!(
        triggers(&changed),
        pairs(&[("play", "Ctrl+Alt+S"), ("pause", "Ctrl+Alt+P")]),
        "swapping chords across earlier and later entries must bind both"
    );

    compositor.chord(&["Control_L", "Alt_L", "s"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "play", 2),
        ["Activated", "Deactivated"]
    );
    compositor.chord(&["Control_L", "Alt_L", "p"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "pause", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn moving_chord_between_app_sessions_in_one_sync_binds_new_owner() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    let first = shortcuts.create(APP);
    let (code1, _) = shortcuts.bind(
        &first,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code1, 0);
    let second = shortcuts.create(OTHER_APP);
    let (code2, _) = shortcuts.bind(&second, &[("talk", "Talk", "")], Some(&["Tab", "space"]));
    assert_eq!(code2, 0);

    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            for entry in &mut kept.apps {
                if entry.app_id == APP && entry.id == "mute" {
                    entry.accelerator.clear();
                } else if entry.app_id == OTHER_APP && entry.id == "talk" {
                    entry.accelerator = "<Control><Alt>m".to_owned();
                }
            }
        })
        .expect("moved chord written");

    let changed = shortcuts.heard.wait_changed(&second);
    assert_eq!(triggers(&changed), pairs(&[("talk", "Ctrl+Alt+M")]));

    compositor.chord(&["Control_L", "Alt_L", "m"]);
    assert_eq!(
        shortcuts.heard.wait_used(&second, "talk", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn rebinding_existing_shortcut_updates_persisted_description() {
    let shortcuts = Shortcuts::start();
    let first = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &first,
        &[("pause", "Pause", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);
    shortcuts.close(&first);

    let second = shortcuts.create(APP);
    let (code2, described) = shortcuts.bind(&second, &[("pause", "Pause / Unpause", "")], None);
    assert_eq!(code2, 0);
    assert_eq!(
        described[0].1.get("description").and_then(get::<String>),
        Some("Pause / Unpause".to_owned())
    );
    assert_eq!(shortcuts.portal.dialogs("Shortcuts"), 0);
    shortcuts.close(&second);

    let stored = shortcuts
        .portal
        .session
        .config()
        .get::<groups::Shortcuts>()
        .apps;
    assert_eq!(
        stored
            .iter()
            .find(|entry| entry.app_id == APP && entry.id == "pause")
            .map(|entry| entry.description.as_str()),
        Some("Pause / Unpause"),
        "persisted description in shortcuts.toml must update when app changes label"
    );

    let third = shortcuts.create(APP);
    let reply = shortcuts.portal.call(
        INTERFACE,
        "ListShortcuts",
        (object_path(&shortcuts.path("request")), object_path(&third)),
    );
    let (list_code, results) = response(&reply);
    assert_eq!(list_code, 0);
    let listed: Described = results.get("shortcuts").and_then(get).unwrap_or_default();
    assert_eq!(
        listed[0].1.get("description").and_then(get::<String>),
        Some("Pause / Unpause".to_owned())
    );
}

#[test]
fn replacing_desktop_shortcut_with_app_shortcut_binds_after_compositor_reload() {
    let shortcuts = Shortcuts::start();
    let compositor = shortcuts.portal.session.compositor();
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            kept.actions
                .insert("pick-color".to_owned(), vec!["<Control><Alt>c".to_owned()]);
        })
        .expect("desktop shortcut configured");

    let session = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(
        &session,
        &[("capture", "Capture", "")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code, 0);

    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| {
            kept.actions.insert("pick-color".to_owned(), Vec::new());
            for entry in &mut kept.apps {
                if entry.app_id == APP && entry.id == "capture" {
                    entry.accelerator = "<Control><Alt>c".to_owned();
                }
            }
        })
        .expect("replaced desktop shortcut with app shortcut");

    wait_until("app shortcut bound after desktop release", || {
        shortcuts
            .heard
            .signals
            .snapshot()
            .iter()
            .any(|(name, msg)| {
                name == "ShortcutsChanged"
                    && msg
                        .body()
                        .deserialize::<(OwnedObjectPath, Described)>()
                        .is_ok_and(|(path, described)| {
                            path.as_str() == session
                                && triggers(&described) == pairs(&[("capture", "Ctrl+Alt+C")])
                        })
            })
    });

    compositor.chord(&["Control_L", "Alt_L", "c"]);
    assert_eq!(
        shortcuts.heard.wait_used(&session, "capture", 2),
        ["Activated", "Deactivated"]
    );
}

#[test]
fn declined_app_is_not_prompted_again_until_reset_in_settings() {
    let shortcuts = Shortcuts::start();
    let first = shortcuts.create(APP);
    let (code, _) = shortcuts.bind(&first, &[("mute", "Mute", "CTRL+ALT+m")], Some(&["Escape"]));
    assert_eq!(code, 1);
    assert_eq!(shortcuts.kept(), [""; 0]);
    assert_eq!(
        shortcuts
            .portal
            .session
            .config()
            .get::<groups::Shortcuts>()
            .denied_apps,
        [APP],
        "declining the prompt must persist app_id in denied_apps"
    );
    shortcuts.close(&first);

    // Relaunching the declined app returns Cancelled immediately without prompting.
    let second = shortcuts.create(APP);
    let (code2, _) = shortcuts.bind(&second, &[("mute", "Mute", "CTRL+ALT+m")], None);
    assert_eq!(code2, 1);
    assert_eq!(shortcuts.portal.dialogs("Shortcuts"), 0);
    shortcuts.close(&second);

    // Closing a session mid-prompt must not record the app as declined.
    let other = shortcuts.create(OTHER_APP);
    let pending = shortcuts.start_bind(&other, &[("note", "New Note", "CTRL+ALT+n")]);
    shortcuts
        .portal
        .session
        .compositor()
        .wait_window("Shortcuts");
    shortcuts.close(&other);
    let (other_code, _) = response(&pending);
    assert_eq!(other_code, 2);
    wait_until("the Shortcuts dialog closed", || {
        shortcuts.portal.dialogs("Shortcuts") == 0
    });
    assert_eq!(
        shortcuts
            .portal
            .session
            .config()
            .get::<groups::Shortcuts>()
            .denied_apps,
        [APP],
        "closing a session must not add the app to denied_apps"
    );

    // Clearing denied_apps (as Settings Reset does) lets the app prompt again.
    shortcuts
        .portal
        .session
        .config()
        .update(|kept: &mut groups::Shortcuts| kept.denied_apps.clear())
        .expect("cleared denied_apps");

    let third = shortcuts.create(APP);
    let (code3, described) = shortcuts.bind(
        &third,
        &[("mute", "Mute", "CTRL+ALT+m")],
        Some(&["Tab", "space"]),
    );
    assert_eq!(code3, 0);
    assert_eq!(triggers(&described), pairs(&[("mute", "Ctrl+Alt+M")]));
    assert_eq!(
        shortcuts
            .portal
            .session
            .config()
            .get::<groups::Shortcuts>()
            .denied_apps,
        [""; 0]
    );
}
