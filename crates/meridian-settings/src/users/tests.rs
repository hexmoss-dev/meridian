use meridian_toolkit::{
    App, Body, Context, Page as ToolkitPage,
    surface::{Component, Surface},
    testing::{AppDriver, Driver},
};

use super::*;

struct Empty;
impl Component for Empty {
    type Message = Shown;
    fn update(&mut self, _: Shown) {}
    fn view(&self, _: &meridian_toolkit::Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

struct UsersHarness {
    page: Users,
    ui: Ui,
}

impl App for UsersHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

#[test]
fn dropping_users_removes_temp_picture_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let picture = dir.path().join("meridian-settings-picture-test.png");
    std::fs::write(&picture, b"png").expect("write temp picture");
    let driver = Driver::new(|_| Empty);
    let users = Users {
        sender: driver.sender(),
        user: String::new(),
        connection: None,
        accounts: Rc::default(),
        loaded: false,
        picture: Some(picture.clone()),
        kept: Kept::Unkept,
        open: None,
    };
    assert!(picture.exists());
    drop(users);
    assert!(!picture.exists());
}

#[test]
fn atomic_loaded_updates_accounts_and_pin_state_together() {
    let mut app = AppDriver::new(|sender| UsersHarness {
        page: Users {
            sender,
            user: "ada".to_owned(),
            connection: None,
            accounts: Rc::default(),
            loaded: false,
            picture: None,
            kept: Kept::Reading,
            open: None,
        },
        ui: Ui::default(),
    });
    assert!(!app.shows(&tr!("account-service-unavailable")));
    assert!(!app.shows("Other Accounts"));
    assert!(!app.shows("PIN"));

    let accounts = vec![
        Account {
            path: "/org/freedesktop/Accounts/User1000".to_owned(),
            uid: 1000,
            login: "ada".to_owned(),
            name: "Ada Lovelace".to_owned(),
            picture: None,
            administrator: true,
        },
        Account {
            path: "/org/freedesktop/Accounts/User1001".to_owned(),
            uid: 1001,
            login: "grace".to_owned(),
            name: "Grace Hopper".to_owned(),
            picture: None,
            administrator: false,
        },
    ];
    app.send(Shown::Users(Message::Loaded {
        connection: None,
        accounts: Rc::new(accounts),
        pin: Some(pin::Reply::State {
            length: Some(6),
            left: 5,
        }),
    }));

    assert!(app.with(|h| h.page.loaded));
    assert!(app.shows("Ada Lovelace"));
    assert!(app.shows("Other Accounts"));
    assert!(app.shows("Grace Hopper"));
    assert!(app.shows("PIN"));
}
