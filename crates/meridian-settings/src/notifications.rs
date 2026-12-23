//! Notifications: Do Not Disturb, by hand and on a schedule, whether they
//! show on the lock screen, and what each app that sent one may do.

use meridian_locale::tr;
use meridian_toolkit::Widget;
use std::rc::Rc;

use meridian_config::groups::{self, NotifyingApp, NotifyingApps, Toggles};
use meridian_desktop::DesktopEntry;
use meridian_toolkit::{
    Sender, View, desktop_icon, expander_row, list_row, section, sections, switch_row,
};

use crate::{
    app_catalog::{self, AppCatalog},
    config,
    rows::{app_name_and_icon, clock, group, schedule_subtitle},
    window::{Message as Shown, Page, Preload, Ui},
};

const SCHEDULE: &str = "schedule";

type List = fn(&mut groups::Notifications) -> &mut Vec<String>;

#[derive(Clone)]
pub enum Message {
    Apps(u64, Rc<[App]>),
    Preloaded(Vec<NotifyingApp>, Rc<[App]>),
}

#[derive(Clone)]
pub struct App {
    child: String,
    name: String,
    icon: Option<meridian_desktop::Icon>,
}

struct Notifications {
    sender: Sender<Shown>,
    catalog: Rc<AppCatalog>,
    reading: u64,
    listed: Vec<NotifyingApp>,
    apps: Rc<[App]>,
}

pub fn page(sender: &Sender<Shown>, preload: &Preload) -> Box<dyn Page> {
    Box::new(page_with(
        sender,
        preload,
        config::get::<NotifyingApps>().apps,
    ))
}

fn page_with(
    sender: &Sender<Shown>,
    preload: &Preload,
    current: Vec<NotifyingApp>,
) -> Notifications {
    let preloaded = preload.notifications();
    let has_preloaded = preloaded.is_some();
    if let Some((listed, apps)) = preloaded
        && listed == current
    {
        return Notifications {
            sender: sender.clone(),
            catalog: preload.apps(),
            reading: 1,
            listed,
            apps,
        };
    }
    let mut page = Notifications {
        sender: sender.clone(),
        catalog: preload.apps(),
        reading: 0,
        listed: Vec::new(),
        apps: Rc::from([]),
    };
    if has_preloaded || !preload.local_fs_pending() {
        page.read_apps_for(current);
    }
    page
}

impl Notifications {
    fn read_apps(&mut self) {
        self.read_apps_for(config::get::<NotifyingApps>().apps);
    }

    fn read_apps_for(&mut self, listed: Vec<NotifyingApp>) {
        if listed == self.listed {
            return;
        }
        self.listed.clone_from(&listed);
        self.reading = self.reading.wrapping_add(1);
        let reading = self.reading;
        let sender = self.sender.clone();
        let cached = self.catalog.cached();
        meridian_loop::spawn(async move {
            if let Ok(apps) =
                meridian_loop::off_thread(move || resolve_apps_with(&listed, cached.as_deref()))
                    .await
            {
                sender.send(Shown::Notifications(Message::Apps(reading, apps.into())));
            }
        });
    }

    fn apply_preloaded(
        &mut self,
        listed: &[NotifyingApp],
        apps: &Rc<[App]>,
        current: Vec<NotifyingApp>,
    ) {
        if listed == current.as_slice() {
            self.listed = current;
            self.reading = self.reading.wrapping_add(1);
            self.apps = Rc::clone(apps);
        } else {
            self.read_apps_for(current);
        }
    }
}

pub(crate) fn resolve_apps_with(
    listed: &[NotifyingApp],
    catalog: Option<&[DesktopEntry]>,
) -> Vec<App> {
    listed
        .iter()
        .map(|app| {
            let (name, icon) = name_and_icon(&app.id, &app.name, catalog);
            App {
                child: app.name.clone(),
                name,
                icon,
            }
        })
        .collect()
}

impl Page for Notifications {
    fn update(&mut self, _: &Ui, message: &Shown) {
        match message {
            Shown::Refresh => self.read_apps(),
            Shown::Notifications(Message::Apps(reading, apps)) if *reading == self.reading => {
                self.apps = Rc::clone(apps);
            }
            Shown::Notifications(Message::Preloaded(listed, apps)) => {
                self.apply_preloaded(listed, apps, config::get::<NotifyingApps>().apps);
            }
            _ => {}
        }
    }

    fn view(&self, ui: &Ui) -> View<Shown> {
        let own = config::get::<groups::Notifications>();
        let mut rows: Vec<View<Shown>> = vec![config::switch::<Toggles>(
            |toggles| &mut toggles.do_not_disturb,
            "do-not-disturb",
            tr!("do-not-disturb"),
            tr!("only-critical-notifications-show-as-banners"),
        )];
        let scheduled = own.do_not_disturb_scheduled;
        let schedule = config::changing::<groups::Notifications>(move |own| {
            own.do_not_disturb_scheduled = !scheduled;
        });
        let enable = if scheduled {
            schedule
        } else {
            Shown::Both(Rc::from([
                schedule,
                Shown::Expand(SCHEDULE.to_owned(), true),
            ]))
        };
        let expanded = ui.is_expanded(SCHEDULE);
        let from = clock(own.do_not_disturb_from, |minutes| {
            config::changing::<groups::Notifications>(move |own| {
                own.do_not_disturb_from = minutes.min(groups::Notifications::LAST_MINUTE);
            })
        });
        let until = clock(own.do_not_disturb_until, |minutes| {
            config::changing::<groups::Notifications>(move |own| {
                own.do_not_disturb_until = minutes.min(groups::Notifications::LAST_MINUTE);
            })
        });
        rows.push(
            expander_row(
                tr!("do-not-disturb-on-a-schedule"),
                [
                    list_row(tr!("from")).suffix(from.key("do-not-disturb-from")),
                    list_row(tr!("until")).suffix(until.key("do-not-disturb-until")),
                ],
            )
            .on_expand(expanded, Shown::Expand(SCHEDULE.to_owned(), !expanded))
            .subtitle(schedule_subtitle(
                scheduled,
                own.do_not_disturb_from,
                own.do_not_disturb_until,
            ))
            .enable_switch(scheduled, enable)
            .key(SCHEDULE)
            .into(),
        );
        rows.push(config::switch::<groups::Notifications>(
            |own| &mut own.on_lock_screen,
            "show-in-lock-screen",
            tr!("on-the-lock-screen"),
            "",
        ));
        let mut groups = vec![group("", "", rows).key("general")];
        if !self.apps.is_empty() {
            let apps = self.apps.iter().map(|app| app_row(ui, app, &own));
            groups.push(
                section(tr!("apps"))
                    .description(tr!("each-app-that-has-sent-a"))
                    .rows(apps)
                    .key("apps")
                    .into(),
            );
        }
        sections(groups).into()
    }
}

fn app_row(ui: &Ui, app: &App, own: &groups::Notifications) -> View<Shown> {
    let id = format!("app:{}", app.child);
    let expanded = ui.is_expanded(&id);
    let icon = app.icon.as_ref().map_or_else(
        || meridian_toolkit::icon("application-x-executable-symbolic", 32.0).into(),
        |icon| desktop_icon(icon, 32.0),
    );
    let subtitle = if own.apps_off.contains(&app.child) {
        tr!("off")
    } else {
        String::new()
    };
    let switch = |without: &[String], list: List, title: String, key: &'static str| {
        unlisted_switch(without, list, title, &app.child).key(key)
    };
    let mut switches = vec![
        switch(
            &own.apps_off,
            |own| &mut own.apps_off,
            tr!("notifications"),
            "enable",
        ),
        switch(
            &own.apps_without_banners,
            |own| &mut own.apps_without_banners,
            tr!("banners"),
            "show-banners",
        ),
        switch(
            &own.apps_without_sound,
            |own| &mut own.apps_without_sound,
            tr!("sound"),
            "enable-sound-alerts",
        ),
        switch(
            &own.apps_hidden_when_locked,
            |own| &mut own.apps_hidden_when_locked,
            tr!("on-the-lock-screen"),
            "show-in-lock-screen",
        ),
    ];
    if ui.motor() {
        let vibrate = unlisted_switch(
            &own.apps_without_vibration,
            |own| &mut own.apps_without_vibration,
            tr!("vibrate"),
            &app.child,
        );
        // Beside Sound, which it goes with.
        switches.insert(3, vibrate.key("apps-without-vibration"));
    }
    expander_row(app.name.clone(), switches)
        .on_expand(expanded, Shown::Expand(id.clone(), !expanded))
        .subtitle(subtitle)
        .prefix(icon)
        .key(id)
        .into()
}

fn unlisted_switch(without: &[String], list: List, title: String, child: &str) -> View<Shown> {
    let on = !without.iter().any(|app| app == child);
    let child = child.to_owned();
    switch_row(
        title,
        on,
        config::changing::<groups::Notifications>(move |own| {
            let without = list(own);
            without.retain(|app| *app != child);
            if on {
                without.push(child.clone());
            }
        }),
    )
    .into()
}

fn name_and_icon(
    id: &str,
    child: &str,
    catalog: Option<&[DesktopEntry]>,
) -> (String, Option<meridian_desktop::Icon>) {
    let (name, icon) = if id.ends_with(".desktop") {
        let info = app_catalog::find_or_disk(catalog, id);
        app_name_and_icon(id, info.as_ref())
    } else {
        (None, None)
    };
    let name = name.unwrap_or_else(|| {
        if id.is_empty() {
            child.to_owned()
        } else {
            id.to_owned()
        }
    });
    (name, icon)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use meridian_config::groups::NotifyingApp;
    use meridian_toolkit::{
        App as ToolkitApp, Body, Context, Page as ToolkitPage, testing::AppDriver,
    };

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
            |driver| {
                driver.with(|h| h.page.apps.len() == 1 && h.page.apps[0].name == "Fresh Notifier")
            },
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
}
