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
