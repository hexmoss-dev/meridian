use std::rc::Rc;

use meridian_config::groups::NotifyingApp;
use meridian_toolkit::{App as ToolkitApp, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::{App, AppCatalog, Message, Notifications, page_with};
use crate::window::{Message as Shown, Page, Preload, PreloadMessage, Ui};

struct NotificationsHarness {
    page: Notifications,
    ui: Ui,
    current: Option<Vec<NotifyingApp>>,
}

impl ToolkitApp for NotificationsHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let (Some(current), Shown::Notifications(Message::Preloaded(listed, apps))) =
            (&self.current, &message)
        {
            self.page.apply_preloaded(listed, apps, current.clone());
            return;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

fn notifying_app(name: &str) -> NotifyingApp {
    NotifyingApp {
        name: name.to_owned(),
        id: name.to_owned(),
    }
}

#[test]
fn stale_async_app_resolution_is_ignored() {
    let mut driver = meridian_toolkit::testing::Driver::new(|sender| {
        let mut page = Notifications {
            sender,
            catalog: AppCatalog::new(),
            reading: 2,
            listed: Vec::new(),
            apps: Rc::from([]),
        };
        let ui = Ui::default();
        let stale: Rc<[App]> = Rc::from([App {
            child: "old".to_owned(),
            name: "Old App".to_owned(),
            icon: None,
        }]);
        page.update(&ui, &Shown::Notifications(Message::Apps(1, stale)));
        assert!(page.apps.is_empty());

        let fresh: Rc<[App]> = Rc::from([App {
            child: "new".to_owned(),
            name: "Current App".to_owned(),
            icon: None,
        }]);
        page.update(&ui, &Shown::Notifications(Message::Apps(2, fresh)));
        assert_eq!(page.apps.len(), 1);
        assert_eq!(page.apps[0].name, "Current App");
        Noop
    });
    driver.settle();
}

#[test]
fn stale_preloaded_notifications_while_local_fs_pending_still_reads_current_apps() {
    let stale_entry = notifying_app("Old Notifier");
    let current_entry = notifying_app("Fresh Notifier");
    let mut preload = Preload::for_test();
    preload.set_local_fs_pending(true);
    preload.apply_test(&PreloadMessage::Notifications(
        vec![stale_entry],
        Rc::from([App {
            child: "Old Notifier".to_owned(),
            name: "Old Notifier".to_owned(),
            icon: None,
        }]),
    ));

    let mut app = AppDriver::new(|sender| NotificationsHarness {
        page: page_with(&sender, &preload, vec![current_entry]),
        ui: Ui::default(),
        current: None,
    });
    app.run_until("current notifications resolved", |driver| {
        driver.with(|h| h.page.apps.len() == 1 && h.page.apps[0].name == "Fresh Notifier")
    });
    assert!(app.shows("Fresh Notifier"));
}

#[test]
fn late_mismatched_preloaded_notifications_still_reads_current_apps() {
    let stale_entry = notifying_app("Old Notifier");
    let current_entry = notifying_app("Fresh Notifier");
    let mut preload = Preload::for_test();
    preload.set_local_fs_pending(true);

    let mut app = AppDriver::new(|sender| NotificationsHarness {
        page: page_with(&sender, &preload, vec![current_entry.clone()]),
        ui: Ui::default(),
        current: Some(vec![current_entry]),
    });
    assert!(app.with(|h| h.page.apps.is_empty() && h.page.listed.is_empty()));

    let stale_apps: Rc<[App]> = Rc::from([App {
        child: "Old Notifier".to_owned(),
        name: "Old Notifier".to_owned(),
        icon: None,
    }]);
    app.send(Shown::Notifications(Message::Preloaded(
        vec![stale_entry],
        stale_apps,
    )));
    app.run_until(
        "current notifications resolved after stale preload",
        |driver| driver.with(|h| h.page.apps.len() == 1 && h.page.apps[0].name == "Fresh Notifier"),
    );
    assert!(app.shows("Fresh Notifier"));
}

struct Noop;

impl meridian_toolkit::surface::Component for Noop {
    type Message = Shown;
    fn update(&mut self, _: Self::Message) {}
    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Self::Message>> {
        Vec::new()
    }
}
