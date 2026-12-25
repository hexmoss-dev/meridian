use super::super::*;
use super::HideableApp;
use crate::{Page, label, testing::Driver};

struct ReopenApp {
    show: bool,
}

impl App for ReopenApp {
    type Message = bool;

    fn update(&mut self, show: bool) {
        self.show = show;
    }

    fn body(&self, _: &Context) -> Body<bool> {
        Body::page(Page::new(label("Main")))
    }

    fn windows(&self) -> Vec<ExtraWindow<bool>> {
        if !self.show {
            return Vec::new();
        }
        vec![ExtraWindow::new("logs", "Logs", |_| {
            Body::page(Page::new(label("Log lines")))
        })]
    }
}

#[test]
fn closed_extra_window_reopens_under_same_key_after_leaving_windows() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            |_| ReopenApp { show: true },
        )
    });
    assert!(driver.shows("Log lines"));

    driver.with(|windowed| {
        windowed
            .chrome_queue
            .borrow_mut()
            .push(ChromeEvent::CloseExtra(Key::of("logs")));
    });
    driver.settle();
    assert!(
        !driver.shows("Log lines"),
        "closed extra window stays hidden while still listed"
    );

    driver.send(false);
    assert!(!driver.shows("Log lines"));
    driver.send(true);
    assert!(
        driver.shows("Log lines"),
        "pruned closed key must allow reopening under the same key"
    );
}

struct BackgroundApp {
    custom_footer: bool,
    custom_quits: usize,
}

impl App for BackgroundApp {
    type Message = ();

    fn update(&mut self, (): ()) {
        self.custom_quits += 1;
    }

    fn body(&self, _: &Context) -> Body<()> {
        let body = Body::page(Page::new(label("Running")))
            .menu(vec![vec![crate::MenuItem::new("Preferences", ())]]);
        if self.custom_footer {
            body.menu_footer(vec![crate::MenuItem::new("Exit App", ()).destructive()])
        } else {
            body
        }
    }
}

#[test]
fn keeps_running_places_quit_after_about_and_menu_footer_overrides_trailing_section() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: true,
            },
            |_| BackgroundApp {
                custom_footer: false,
                custom_quits: 0,
            },
        )
    });
    driver.press("Window Menu");
    let labels = driver.texts();
    let about_at = labels
        .iter()
        .position(|l| l.starts_with("About"))
        .expect("About item");
    let quit_at = labels.iter().position(|l| l == "Quit").expect("Quit item");
    assert!(
        quit_at > about_at,
        "Quit must appear after About: {labels:?}"
    );
    driver.press("Quit");
    assert!(driver.quit_requested(), "Quit item should request quit");

    let mut custom = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: true,
            },
            |_| BackgroundApp {
                custom_footer: true,
                custom_quits: 0,
            },
        )
    });
    custom.press("Window Menu");
    let labels = custom.texts();
    let about_at = labels
        .iter()
        .position(|l| l.starts_with("About"))
        .expect("About item");
    let exit_at = labels
        .iter()
        .position(|l| l == "Exit App")
        .expect("Exit App item");
    assert!(
        exit_at > about_at,
        "menu_footer must appear after About: {labels:?}"
    );
    custom.press("Exit App");
    assert_eq!(custom.with(|w| w.app().custom_quits), 1);
}

#[test]
fn narrow_body_list_detail_page_keeps_custom_menu_footer() {
    struct NarrowListApp {
        exits: usize,
    }
    impl App for NarrowListApp {
        type Message = ();
        fn update(&mut self, (): ()) {
            self.exits += 1;
        }
        fn body(&self, _: &Context) -> Body<()> {
            Body::list(
                label("List"),
                Some(Page::new(label("Detail")).title("Detail")),
                (),
            )
            .menu_footer(vec![crate::MenuItem::new("Exit App", ()).destructive()])
        }
    }
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: true,
            },
            |_| NarrowListApp { exits: 0 },
        )
    });
    driver.resize(400.0, 600.0);
    driver.press("Window Menu");
    let labels = driver.texts();
    assert!(
        labels.iter().any(|l| l == "Exit App"),
        "narrow detail page must keep custom menu_footer: {labels:?}"
    );
    driver.press("Exit App");
    assert_eq!(driver.with(|w| w.app().exits), 1);
}

struct GeometryApp {
    changes: Vec<WindowGeometry>,
}

impl App for GeometryApp {
    type Message = WindowGeometry;

    fn update(&mut self, geometry: WindowGeometry) {
        self.changes.push(geometry);
    }

    fn body(&self, _: &Context) -> Body<WindowGeometry> {
        Body::page(Page::new(label("Tracked"))).on_window_change(|geo| geo)
    }
}

#[test]
fn body_on_window_change_reports_size_and_state_without_duplicates() {
    let mut driver = crate::testing::AppDriver::new(|_| GeometryApp {
        changes: Vec::new(),
    });
    assert_eq!(driver.with(|app| app.changes.len()), 1);
    assert_eq!(
        driver.with(|app| (app.changes[0].width, app.changes[0].height)),
        (800.0, 600.0)
    );

    // Same state again does not emit a duplicate message.
    driver.set_window_state(WindowState::default());
    assert_eq!(driver.with(|app| app.changes.len()), 1);

    // Maximizing emits a change with maximized = true.
    driver.set_window_state(WindowState {
        maximized: true,
        ..WindowState::default()
    });
    assert_eq!(driver.with(|app| app.changes.len()), 2);
    assert!(driver.with(|app| app.changes[1].state.maximized));

    // Resizing emits updated dimensions.
    driver.resize(1024.0, 720.0);
    assert_eq!(driver.with(|app| app.changes.len()), 3);
    assert_eq!(
        driver.with(|app| (
            app.changes[2].width,
            app.changes[2].height,
            app.changes[2].scale
        )),
        (1024.0, 720.0, 1.0)
    );

    // Same scale does not emit a duplicate; scale change emits updated geometry.
    driver.set_scale(1.0);
    assert_eq!(driver.with(|app| app.changes.len()), 3);
    driver.set_scale(2.0);
    assert_eq!(driver.with(|app| app.changes.len()), 4);
    assert_eq!(driver.with(|app| app.changes[3].scale), 2.0);
}

#[test]
fn batched_state_and_size_events_emit_one_combined_geometry() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            |_| GeometryApp {
                changes: Vec::new(),
            },
        )
    });
    assert_eq!(driver.with(|w| w.app().changes.len()), 1);

    driver.with(|w| {
        w.send_window_message(AppWindowMessage::State(WindowState {
            maximized: true,
            ..WindowState::default()
        }));
        w.send_window_message(AppWindowMessage::Sized(1920.0, 1080.0));
    });
    driver.settle();

    assert_eq!(
        driver.with(|w| w.app().changes.len()),
        2,
        "batched State + Sized must emit one combined geometry instead of an intermediate pair"
    );
    let latest = driver.with(|w| w.app().changes.last().expect("latest geometry").clone());
    assert_eq!((latest.width, latest.height), (1920.0, 1080.0));
    assert!(latest.state.maximized);
}

#[test]
fn output_and_transform_changes_notify_on_window_change() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            |_| GeometryApp {
                changes: Vec::new(),
            },
        )
    });
    assert_eq!(driver.with(|w| w.app().changes.len()), 1);
    assert!(driver.with(|w| w.app().changes[0].output.is_none()));

    let panel = crate::surface::Output {
        name: "DSI-1".to_owned(),
        description: String::new(),
        x: 0,
        y: 0,
        width: 1440,
        height: 900,
        transform: crate::Transform::_270,
        mode: Some((1800, 2880)),
    };
    driver.with(|w| w.send_window_message(AppWindowMessage::Output(Some(panel.clone()))));
    driver.settle();
    assert_eq!(driver.with(|w| w.app().changes.len()), 2);
    assert_eq!(
        driver.with(|w| w.app().changes[1].output.clone()),
        Some(panel.clone())
    );

    let rotated = crate::surface::Output {
        transform: crate::Transform::Normal,
        width: 900,
        height: 1440,
        ..panel
    };
    driver.with(|w| w.send_window_message(AppWindowMessage::Output(Some(rotated.clone()))));
    driver.settle();
    assert_eq!(driver.with(|w| w.app().changes.len()), 3);
    assert_eq!(
        driver.with(|w| w.app().changes[2].output.clone()),
        Some(rotated)
    );
}

#[test]
fn app_choices_re_evaluated_after_update() {
    struct SchemeApp {
        dark: bool,
    }

    impl App for SchemeApp {
        type Message = bool;

        fn update(&mut self, dark: bool) {
            self.dark = dark;
        }

        fn choices(&self, session: Choices) -> Choices {
            Choices {
                scheme: if self.dark {
                    meridian_style::Scheme::Dark
                } else {
                    meridian_style::Scheme::Light
                },
                ..session
            }
        }

        fn body(&self, cx: &Context) -> Body<bool> {
            let text = match cx.style.scheme {
                meridian_style::Scheme::Dark => "scheme-dark",
                meridian_style::Scheme::Light => "scheme-light",
            };
            Body::page(Page::new(label(text)))
        }
    }

    let mut driver = crate::testing::AppDriver::new(|_| SchemeApp { dark: false });
    assert!(driver.shows("scheme-light"));
    driver.send(true);
    assert!(driver.shows("scheme-dark"));
    driver.send(false);
    assert!(driver.shows("scheme-light"));
}

struct PortalGuard(Rc<Cell<bool>>);

impl Drop for PortalGuard {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

#[test]
fn hiding_main_window_clears_portal_parent() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: true,
            },
            |_| HideableApp {
                shown: true,
                extra: false,
            },
        )
    });
    assert!(driver.shows("Main"));

    let dropped = Rc::new(Cell::new(false));
    let guard = PortalGuard(Rc::clone(&dropped));
    portal::over(move || {
        let _ = &guard;
        None
    });

    driver.send(false);
    assert!(!driver.shows("Main"));
    assert!(
        dropped.get(),
        "hiding the main window must clear the portal parent exporter"
    );
}

#[test]
fn closing_main_window_with_extra_window_clears_portal_parent() {
    let mut driver = Driver::new(|sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::default(),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            |_| HideableApp {
                shown: true,
                extra: true,
            },
        )
    });
    assert!(driver.shows("Main"));
    assert!(driver.shows("Extra body"));

    let dropped = Rc::new(Cell::new(false));
    let guard = PortalGuard(Rc::clone(&dropped));
    portal::over(move || {
        let _ = &guard;
        None
    });

    driver.with(|windowed| {
        windowed
            .chrome_queue
            .borrow_mut()
            .push(ChromeEvent::CloseMain);
    });
    driver.settle();
    assert!(!driver.shows("Main"));
    assert!(driver.shows("Extra body"));
    assert!(
        dropped.get(),
        "closing the main window must clear the portal parent exporter"
    );
}

#[test]
fn sender_resize_and_body_size_limits_clamp_and_respect_window_state() {
    #[derive(Clone)]
    enum Msg {
        ResizeMain(u32, u32),
        ResizeExtra(u32, u32),
        SetBounds((u32, u32), (u32, u32)),
    }

    struct ResizableApp {
        sender: Sender<Msg>,
        min_size: (u32, u32),
        max_size: (u32, u32),
    }

    impl App for ResizableApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::ResizeMain(w, h) => self.sender.resize(w, h),
                Msg::ResizeExtra(w, h) => self.sender.resize_window("inspector", w, h),
                Msg::SetBounds(min, max) => {
                    self.min_size = min;
                    self.max_size = max;
                }
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(label("Main")))
                .window_min_size(self.min_size.0, self.min_size.1)
                .window_max_size(self.max_size.0, self.max_size.1)
        }

        fn windows(&self) -> Vec<ExtraWindow<Msg>> {
            vec![
                ExtraWindow::new("inspector", "Inspector", |_| {
                    Body::page(Page::new(label("Inspector")))
                })
                .size(320, 240)
                .min_size(240, 180)
                .max_size(600, 500),
            ]
        }
    }

    let mut driver = crate::testing::AppDriver::with_size(600.0, 420.0, |sender| ResizableApp {
        sender,
        min_size: (360, 280),
        max_size: (900, 700),
    });

    // Programmatic resize updates main window size and clamps to Body min/max limits.
    driver.send(Msg::ResizeMain(720, 500));
    assert_eq!(driver.window_size(), Some((720.0, 500.0)));

    driver.send(Msg::ResizeMain(1500, 100));
    assert_eq!(driver.window_size(), Some((900.0, 280.0)));

    // Dynamic Body::window_min_size / window_max_size updates clamp subsequent resizes.
    driver.send(Msg::SetBounds((400, 300), (640, 480)));
    driver.send(Msg::ResizeMain(700, 200));
    assert_eq!(driver.window_size(), Some((640.0, 300.0)));

    // Extra window resizes independently by key and clamps to ExtraWindow limits.
    driver.send(Msg::ResizeExtra(500, 400));
    assert_eq!(driver.surface_size("inspector"), Some((500.0, 400.0)));
    driver.send(Msg::ResizeExtra(999, 50));
    assert_eq!(driver.surface_size("inspector"), Some((600.0, 180.0)));

    // Maximized and fullscreen states ignore programmatic resize requests.
    driver.set_window_state(WindowState {
        maximized: true,
        ..WindowState::default()
    });
    driver.send(Msg::ResizeMain(420, 320));
    assert_eq!(
        driver.window_size(),
        Some((640.0, 300.0)),
        "maximized window must ignore programmatic resize"
    );

    driver.set_window_state(WindowState {
        fullscreen: true,
        ..WindowState::default()
    });
    driver.send(Msg::ResizeMain(420, 320));
    assert_eq!(
        driver.window_size(),
        Some((640.0, 300.0)),
        "fullscreen window must ignore programmatic resize"
    );

    driver.set_window_state(WindowState::default().tiled(true));
    driver.send(Msg::ResizeMain(420, 320));
    assert_eq!(
        driver.window_size(),
        Some((640.0, 300.0)),
        "tiled window must ignore programmatic resize"
    );

    // Restoring floating state re-enables programmatic resize.
    driver.set_window_state(WindowState::default());
    driver.send(Msg::ResizeMain(480, 360));
    assert_eq!(driver.window_size(), Some((480.0, 360.0)));
}
