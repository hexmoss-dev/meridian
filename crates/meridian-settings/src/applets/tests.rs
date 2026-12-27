use std::{path::PathBuf, rc::Rc};

use meridian_applets::{
    Place,
    program::{Found, Manifest},
};
use meridian_toolkit::{App, Body, Context, Page, empty, testing::AppDriver};

use super::{Applets, Message, Owner, Shown, Ui, move_placed, step};

struct ScanHarness {
    applets: Applets,
    ui: Ui,
    captured_looks: Vec<u64>,
    deliver_found: bool,
}

impl App for ScanHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        match message {
            Shown::Refresh => self.deliver_found = true,
            Shown::Applets(Owner::Panel, Message::Found(look, ..)) if !self.deliver_found => {
                self.captured_looks.push(look);
            }
            other => self.applets.update(&self.ui, &other),
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(Page::new(empty()))
    }
}

fn found_applet(id: &str) -> Found {
    Found {
        source: "local".to_owned(),
        commit: String::new(),
        manifest: Manifest {
            id: id.to_owned(),
            name: id.to_owned(),
            description: String::new(),
            icon: String::new(),
            exec: PathBuf::from("/tmp/applet"),
            places: vec![Place::Panel],
            shared: false,
            protocol: 1,
            folder: PathBuf::from("/tmp"),
            settings: Vec::new(),
        },
    }
}

fn start_two_overlapping_scans() -> (AppDriver<ScanHarness>, u64, u64) {
    let mut app = AppDriver::new(|sender| ScanHarness {
        applets: Applets::new(Owner::Panel, &sender),
        ui: Ui::default(),
        captured_looks: Vec::new(),
        deliver_found: false,
    });
    let pick = Shown::Applets(Owner::Panel, Message::Pick(None));
    app.send(pick.clone());
    app.run_until("first scan id", |driver| {
        driver.with(|harness| harness.captured_looks.len() == 1)
    });
    app.send(pick);
    app.run_until("second scan id", |driver| {
        driver.with(|harness| harness.captured_looks.len() == 2)
    });
    let (first, second) =
        app.with(|harness| (harness.captured_looks[0], harness.captured_looks[1]));
    app.send(Shown::Refresh);
    (app, first, second)
}

fn found_message(look: u64, id: &str) -> Shown {
    Shown::Applets(
        Owner::Panel,
        Message::Found(look, Rc::from([found_applet(id)]), Rc::from([])),
    )
}

fn found_ids(app: &AppDriver<ScanHarness>) -> Vec<String> {
    app.with(|harness| {
        harness
            .applets
            .found
            .iter()
            .map(|found| found.manifest.id.clone())
            .collect()
    })
}

fn placed(groups: &[(usize, &str)]) -> Vec<(usize, String)> {
    groups
        .iter()
        .map(|&(group, instance)| (group, instance.to_owned()))
        .collect()
}

#[test]
fn a_step_goes_past_its_lane_into_the_next() {
    let mut lanes = placed(&[(0, "a"), (0, "b"), (2, "c")]);
    step(&mut lanes, 3, "a", false);
    assert_eq!(lanes, placed(&[(0, "b"), (0, "a"), (2, "c")]));
    step(&mut lanes, 3, "a", false);
    assert_eq!(lanes, placed(&[(0, "b"), (1, "a"), (2, "c")]));
    step(&mut lanes, 3, "a", false);
    assert_eq!(lanes, placed(&[(0, "b"), (2, "a"), (2, "c")]));
    step(&mut lanes, 3, "c", false);
    assert_eq!(lanes, placed(&[(0, "b"), (2, "a"), (2, "c")]));
    step(&mut lanes, 3, "c", true);
    assert_eq!(lanes, placed(&[(0, "b"), (2, "c"), (2, "a")]));
    step(&mut lanes, 3, "b", true);
    assert_eq!(lanes, placed(&[(0, "b"), (2, "c"), (2, "a")]));
    step(&mut lanes, 3, "c", true);
    assert_eq!(lanes, placed(&[(0, "b"), (1, "c"), (2, "a")]));
}

#[test]
fn overlapping_scans_apply_the_later_result_after_the_earlier_arrives() {
    let (mut app, first, second) = start_two_overlapping_scans();
    app.send(found_message(first, "test/stale"));
    assert!(
        found_ids(&app).is_empty(),
        "superseded scan {first} should be ignored while scan {second} is pending"
    );
    app.send(found_message(second, "test/latest"));
    assert_eq!(found_ids(&app), vec!["test/latest"]);
}

#[test]
fn an_earlier_scan_arriving_after_a_later_one_is_ignored() {
    let (mut app, first, second) = start_two_overlapping_scans();
    assert!(
        second > first,
        "second scan id {second} should exceed {first}"
    );
    app.send(found_message(second, "test/latest"));
    assert_eq!(found_ids(&app), vec!["test/latest"]);
    app.send(found_message(first, "test/stale"));
    assert_eq!(found_ids(&app), vec!["test/latest"]);
}

struct ColorConfirmHarness {
    applets: Applets,
    ui: Ui,
    undrafted: Vec<String>,
}

impl ColorConfirmHarness {
    fn record(&mut self, message: &Shown) {
        match message {
            Shown::Both(messages) => {
                for inner in messages.iter() {
                    self.record(inner);
                }
            }
            Shown::Undraft(id) => self.undrafted.push(id.clone()),
            Shown::Applets(_, Message::Set(..)) => {}
            other => self.applets.update(&self.ui, other),
        }
    }
}

impl App for ColorConfirmHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.record(&message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(Page::new(empty())).over(self.applets.dialog(&self.ui))
    }
}

#[test]
fn color_chooser_cancel_and_escape_clear_hex_draft() {
    let mut app = AppDriver::new(|sender| crate::window::Settings::new(sender, None));
    app.send(Shown::Show("panel".to_owned()));
    let open = Shown::Applets(
        Owner::Panel,
        Message::Color("test-applet".to_owned(), "accent".to_owned()),
    );
    app.send(open.clone());
    let initial = app.value_of("#rrggbb").expect("hex entry");
    app.type_into("#rrggbb", "#123456");
    app.press("Close");

    app.send(open.clone());
    assert_eq!(
        app.value_of("#rrggbb").as_deref(),
        Some(initial.as_str()),
        "closing the applet color chooser must clear the hex draft"
    );

    app.type_into("#rrggbb", "#654321");
    app.send(Shown::Escape);
    app.send(open);
    assert_eq!(
        app.value_of("#rrggbb").as_deref(),
        Some(initial.as_str()),
        "escaping the applet color chooser must clear the hex draft"
    );
}

#[test]
fn color_chooser_confirm_clears_hex_draft() {
    let mut app = AppDriver::new(|sender| ColorConfirmHarness {
        applets: Applets::new(Owner::Panel, &sender),
        ui: Ui::default(),
        undrafted: Vec::new(),
    });
    app.send(Shown::Applets(
        Owner::Panel,
        Message::Color("test-applet".to_owned(), "accent".to_owned()),
    ));
    app.press("#3584e4");
    assert!(
        app.with(|harness| harness.undrafted.iter().any(|id| id == "color:accent")),
        "confirming an applet color must clear its hex draft"
    );
}

struct DockAppsHarness {
    applets: Applets,
    ui: Ui,
    chosen: usize,
}

impl App for DockAppsHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        match message {
            Shown::Choose(_) => self.chosen += 1,
            other => self.applets.update(&self.ui, &other),
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(Page::new(empty())).over(self.applets.dialog(&self.ui))
    }
}

#[test]
fn dock_apps_applet_settings_shows_opt_in_force_quit_switch() {
    assert!(!meridian_config::groups::Dock::default().show_force_quit);
    let mut app = AppDriver::new(|sender| DockAppsHarness {
        applets: Applets::new(Owner::Dock, &sender),
        ui: Ui::default(),
        chosen: 0,
    });
    app.send(Shown::Applets(
        Owner::Dock,
        Message::Settings("apps".to_owned()),
    ));
    assert!(app.shows("Show Running Apps"));
    assert!(app.shows("Show Force Quit"));
    assert!(app.shows("Add Force Quit to a running app's menu to kill unresponsive windows"));
    assert_eq!(
        app.check_state("Show Force Quit"),
        Some(meridian_toolkit::CheckState::Unchecked)
    );
    app.press("Show Force Quit");
    assert_eq!(app.with(|harness| harness.chosen), 1);
}

#[test]
fn move_placed_ignores_removed_instance_instead_of_resurrecting_it() {
    let mut lanes = placed(&[(0, "clock"), (1, "tray")]);
    move_placed(&mut lanes, "removed".to_owned(), 1, 0);
    assert_eq!(
        lanes,
        placed(&[(0, "clock"), (1, "tray")]),
        "a drop for an already-removed applet instance must not reinsert it"
    );

    move_placed(&mut lanes, "clock".to_owned(), 1, 0);
    assert_eq!(lanes, placed(&[(1, "clock"), (1, "tray")]));
}

#[derive(Clone)]
enum CancelMsg {
    Placed(meridian_toolkit::Placed),
    Reorder(meridian_toolkit::ReorderEvent<String>),
    Hide,
    Display(usize),
}

struct ReorderCancelHarness {
    applets: Applets,
    ui: Ui,
    groups: Vec<Vec<meridian_toolkit::ReorderItem<String>>>,
    handle: Option<meridian_toolkit::Placed>,
}

impl App for ReorderCancelHarness {
    type Message = CancelMsg;

    fn update(&mut self, message: Self::Message) {
        match message {
            CancelMsg::Placed(place) => self.handle = Some(place),
            CancelMsg::Reorder(event) => {
                self.applets.reorder.update(&event, &self.groups);
            }
            CancelMsg::Hide => self.applets.showing(false),
            CancelMsg::Display(at) => {
                self.applets.update(
                    &self.ui,
                    &Shown::Applets(Owner::Panel, Message::Display(at)),
                );
            }
        }
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        use meridian_toolkit::{WidgetLayout, drag_handle};

        let handle = drag_handle()
            .min_size(120.0, 44.0)
            .on_placed(CancelMsg::Placed);
        let card = self
            .applets
            .reorder
            .card(0, [("clock".to_owned(), handle)], CancelMsg::Reorder);
        Body::page(Page::new(card))
    }
}

#[test]
fn hiding_page_or_switching_display_cancels_active_reorder() {
    use meridian_toolkit::ReorderItem;

    let shown_sender = AppDriver::new(|sender| ScanHarness {
        applets: Applets::new(Owner::Panel, &sender),
        ui: Ui::default(),
        captured_looks: Vec::new(),
        deliver_found: false,
    })
    .sender();
    let mut app = AppDriver::with_size(320.0, 200.0, |_| {
        let mut applets = Applets::new(Owner::Panel, &shown_sender);
        applets.shown = true;
        ReorderCancelHarness {
            applets,
            ui: Ui::default(),
            groups: vec![vec![ReorderItem::movable("clock".to_owned())]],
            handle: None,
        }
    });
    let start_drag = |app: &mut AppDriver<ReorderCancelHarness>| {
        let place = app.with(|h| h.handle).expect("handle placed");
        let cx = place.x + place.width * 0.5;
        let cy = place.y + place.height * 0.5;
        app.pointer_move(cx, cy);
        app.pointer_down(cx, cy);
        app.pointer_move(cx, cy + 16.0);
        assert_eq!(
            app.with(|h| h.applets.reorder.dragging().cloned()),
            Some("clock".to_owned())
        );
    };

    start_drag(&mut app);
    app.send(CancelMsg::Hide);
    assert!(
        app.with(|h| h.applets.reorder.dragging().is_none()),
        "leaving the applets page must cancel any active drag"
    );
    app.pointer_up();

    start_drag(&mut app);
    app.send(CancelMsg::Display(1));
    assert!(
        app.with(|h| h.applets.reorder.dragging().is_none()),
        "switching the selected display must cancel any active drag"
    );
    app.pointer_up();
}

#[test]
fn secret_copy_failure_emits_keyring_toast() {
    use std::cell::RefCell;

    struct ToastSink(Rc<RefCell<Vec<String>>>);
    impl App for ToastSink {
        type Message = Shown;
        fn update(&mut self, message: Self::Message) {
            if let Shown::Toast(text) = message {
                self.0.borrow_mut().push(text);
            }
        }
        fn body(&self, _: &Context) -> Body<Self::Message> {
            Body::page(Page::new(empty()))
        }
    }

    let toasts = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&toasts);
    let mut app = AppDriver::new(move |_| ToastSink(captured));
    super::editor::report_secret_copy_result(
        &app.sender(),
        "a",
        "b",
        Err(meridian_services::secret::SecretError::NoKeyring),
    );
    app.settle();
    assert_eq!(
        toasts.borrow().as_slice(),
        &[meridian_locale::tr!("the-keyring-did-not-do-it")]
    );
}
