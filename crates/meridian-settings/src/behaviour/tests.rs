use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;
use crate::window::PreloadMessage;

struct BehaviourHarness {
    page: Box<dyn Page>,
    ui: Ui,
    refreshes: usize,
}

impl App for BehaviourHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if let Shown::Show(ref name) = message {
            self.page.showing(name == "behaviour");
            return;
        }
        if matches!(message, Shown::Behaviour(Message::DesktopIconsState { .. })) {
            self.refreshes += 1;
            return;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

#[test]
fn a_folder_in_home_is_shown_from_it() {
    let chosen = meridian_dirs::home().join("Clips");
    assert_eq!(
        shown_folder(&chosen.display().to_string(), Folder::Recordings),
        "~/Clips"
    );
    assert_eq!(shown_folder("/srv/clips", Folder::Recordings), "/srv/clips");
}

#[test]
fn first_show_after_preload_refreshes_desktop_icons_silently() {
    let mut preload = Preload::for_test();
    preload.apply_test(&PreloadMessage::DesktopIcons(true, true));
    let mut app = AppDriver::new(|sender| BehaviourHarness {
        page: page(&sender, &preload),
        ui: Ui::default(),
        refreshes: 0,
    });
    assert!(app.shows("Icons on the Desktop"));

    app.send(Shown::Show("behaviour".to_owned()));
    assert!(app.shows("Icons on the Desktop"));
    app.run_until("silent desktop icons refresh", |driver| {
        driver.with(|h| h.refreshes == 1)
    });

    app.send(Shown::Show("other".to_owned()));
    app.send(Shown::Show("behaviour".to_owned()));
    app.run_until("re-show desktop icons refresh", |driver| {
        driver.with(|h| h.refreshes == 2)
    });
}

#[test]
fn desktop_icons_spawn_failure_emits_toast_and_refreshes_state() {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    struct ToastSink {
        toasts: Rc<RefCell<Vec<String>>>,
        refreshed: Rc<Cell<bool>>,
    }

    impl App for ToastSink {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            match message {
                Shown::Toast(text) => self.toasts.borrow_mut().push(text),
                Shown::Behaviour(Message::DesktopIconsState { .. }) => self.refreshed.set(true),
                _ => {}
            }
        }

        fn body(&self, _: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(meridian_toolkit::empty()))
        }
    }

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let refreshed = Rc::new(Cell::new(false));
    let t = Rc::clone(&toasts);
    let r = Rc::clone(&refreshed);
    let mut app = AppDriver::new(move |sender| {
        meridian_loop::spawn(async move {
            report_desktop_icons_spawn_error(&sender, &"not installed").await;
        });
        ToastSink {
            toasts: t,
            refreshed: r,
        }
    });
    app.run_until("desktop icons refreshed after spawn error", |_| {
        refreshed.get()
    });
    assert_eq!(
        toasts.borrow().as_slice(),
        &[tr!("could-not-save-changes", error = "not installed")]
    );
}
