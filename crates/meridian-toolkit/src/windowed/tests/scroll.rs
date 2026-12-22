use super::super::*;
use super::HideableApp;
use crate::{Page, label, testing::Driver};

struct FilteredApp {
    count: u32,
    builds: Rc<Cell<u32>>,
}

impl App for FilteredApp {
    type Message = Option<u32>;

    fn update(&mut self, message: Self::Message) {
        if let Some(value) = message {
            self.count = value;
        }
    }

    fn update_changed(&mut self, message: Self::Message) -> bool {
        let Some(value) = message else {
            return false;
        };
        if self.count == value {
            return false;
        }
        self.count = value;
        true
    }

    fn body(&self, _: &Context) -> Body<Self::Message> {
        self.builds.set(self.builds.get() + 1);
        Body::page(Page::new(label(format!("Count {}", self.count)))).on_window_change(|_| None)
    }
}

#[test]
fn app_update_changed_false_skips_body_rebuild() {
    let builds = Rc::new(Cell::new(0));
    let tracked = Rc::clone(&builds);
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
            move |_| FilteredApp {
                count: 1,
                builds: tracked,
            },
        )
    });
    let initial = builds.get();
    driver.send(None);
    driver.send(Some(1));
    assert_eq!(builds.get(), initial);

    driver.with(|windowed| {
        windowed
            .chrome_queue
            .borrow_mut()
            .push(ChromeEvent::Main(AppWindowMessage::Sized(920.0, 620.0)));
    });
    driver.settle();
    assert_eq!(builds.get(), initial);

    driver.send(Some(2));
    assert_eq!(builds.get(), initial + 1);
    assert!(driver.shows("Count 2"));
}

#[test]
fn keeps_running_ctrl_q_quits_instead_of_on_close_and_keeps_shortcut_entry() {
    #[derive(Clone)]
    enum Msg {
        CloseWindow,
    }

    struct TrayApp {
        closes: usize,
    }

    impl App for TrayApp {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::CloseWindow => self.closes += 1,
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(Page::new(label("Running"))).on_close(Msg::CloseWindow)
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
            |_| TrayApp { closes: 0 },
        )
    });

    driver.shortcut("<Control>w");
    assert_eq!(driver.with(|w| w.app.closes), 1);
    assert!(!driver.quit_requested());

    driver.shortcut("<Control>question");
    assert!(
        driver.shows("Quit"),
        "built-in Quit must stay in shortcuts dialog when keeps_running is set"
    );
    driver.shortcut("Escape");

    driver.shortcut("<Control>q");
    assert!(
        driver.quit_requested(),
        "Ctrl+Q must invoke quit instead of Body::on_close when keeps_running is set"
    );
    assert_eq!(
        driver.with(|w| w.app.closes),
        1,
        "Ctrl+Q must not route through Body::on_close when keeps_running is set"
    );
}

#[test]
fn extra_window_surface_preserves_key_without_double_hashing() {
    let driver = Driver::new(|sender| {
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
    let style = meridian_style::Style::new(Choices::default());
    let cx = Context::of(&style);
    let keys: Vec<Key> = driver.with(|windowed| {
        windowed
            .view(&cx)
            .into_iter()
            .map(|surface| surface.laid_out(&style).key)
            .collect()
    });
    assert_eq!(keys, vec![Key::of("main"), Key::of("extra")]);
}

#[test]
fn fixed_size_windows_omit_maximize_button_and_keep_close_and_minimize() {
    fn has_key<M>(node: &crate::tree::Node<M>, target: Key) -> bool {
        node.key == Some(target) || node.children.iter().any(|child| has_key(child, target))
    }

    struct NoWake;

    impl crate::sender::Wake for NoWake {
        fn wake(self: Rc<Self>) {}
    }

    struct FixedExtraApp;

    impl App for FixedExtraApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            Body::page(Page::new(label("Main")))
        }

        fn windows(&self) -> Vec<ExtraWindow<()>> {
            vec![
                ExtraWindow::new("tool", "Tool", |_| Body::page(Page::new(label("Tool"))))
                    .size(320, 240)
                    .resizable(false),
            ]
        }
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let layout = crate::ButtonLayout::parse("appmenu:minimize,maximize,close");
    let style = meridian_style::Style::new(Choices::default());
    let cx = Context::of(&style);

    let inspect = |options: WindowOptions| -> Vec<(bool, bool, bool)> {
        let sender = Sender::<()>::new(Rc::default(), std::rc::Weak::<NoWake>::new());
        let mut windowed = Windowed::new(
            &sender,
            None,
            Made {
                options,
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            |_| FixedExtraApp,
        );
        windowed
            .window
            .update(AppWindowMessage::Layout(layout.clone()));
        let _ = windowed.view(&cx);
        for extra in windowed.extras.borrow_mut().values_mut() {
            extra.update(AppWindowMessage::Layout(layout.clone()));
        }
        windowed
            .view(&cx)
            .into_iter()
            .map(|surface| {
                let root = crate::tree::Node::new(surface.into_root());
                (
                    has_key(&root, Key::of("window-close-symbolic")),
                    has_key(&root, Key::of("window-minimize-symbolic")),
                    has_key(&root, Key::of("window-maximize-symbolic")),
                )
            })
            .collect()
    };

    let resizable = inspect(WindowOptions::new().size(420, 560));
    assert_eq!(resizable, [(true, true, true), (true, true, false)]);

    let fixed = inspect(WindowOptions::new().size(420, 560).resizable(false));
    assert_eq!(fixed, [(true, true, false), (true, true, false)]);
}

#[test]
fn fixed_size_app_and_extra_window_report_no_maximize_on_initial_body() {
    struct ObservedFixed {
        main_no_maximize: Cell<Option<bool>>,
        extra_no_maximize: Rc<Cell<Option<bool>>>,
    }

    impl App for ObservedFixed {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, cx: &Context) -> Body<()> {
            self.main_no_maximize
                .set(Some(cx.window_state().no_maximize));
            Body::page(Page::new(label("Fixed Main")))
        }

        fn windows(&self) -> Vec<ExtraWindow<()>> {
            let extra = Rc::clone(&self.extra_no_maximize);
            vec![
                ExtraWindow::new("tool", "Tool", move |win_cx| {
                    extra.set(Some(win_cx.window_state().no_maximize));
                    Body::page(Page::new(label("Fixed Extra")))
                })
                .size(320, 240)
                .min_size(320, 240)
                .max_size(320, 240),
            ]
        }
    }

    let extra_seen = Rc::new(Cell::new(None));
    let extra_for_app = Rc::clone(&extra_seen);
    let driver = Driver::new(move |sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::new().size(420, 560).resizable(false),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            move |_| ObservedFixed {
                main_no_maximize: Cell::new(None),
                extra_no_maximize: extra_for_app,
            },
        )
    });
    assert_eq!(
        driver.with(|windowed| windowed.app().main_no_maximize.get()),
        Some(true)
    );
    assert_eq!(extra_seen.get(), Some(true));
}

struct GlassFocusApp {
    active_only: Cell<bool>,
    main_glass: Cell<Option<bool>>,
    extra_glass: Rc<Cell<Option<bool>>>,
}

impl App for GlassFocusApp {
    type Message = bool;

    fn choices(&self, choices: Choices) -> Choices {
        Choices {
            glass: true,
            glass_apps: true,
            glass_apps_active_only: self.active_only.get(),
            ..choices
        }
    }

    fn update(&mut self, active_only: bool) {
        self.active_only.set(active_only);
    }

    fn body(&self, cx: &Context) -> Body<bool> {
        use crate::{Widget, menu::menu_card};

        self.main_glass.set(Some(cx.style().app_glass()));
        Body::page(Page::new(menu_card(label("Main")).key("main-card")).title("Main"))
    }

    fn windows(&self) -> Vec<ExtraWindow<bool>> {
        use crate::{Widget, menu::menu_card};

        let extra_glass = Rc::clone(&self.extra_glass);
        vec![
            ExtraWindow::new("tool", "Tool", move |win_cx| {
                extra_glass.set(Some(win_cx.style().app_glass()));
                Body::page(Page::new(menu_card(label("Tool")).key("extra-card")).title("Tool"))
            })
            .size(320, 240),
        ]
    }
}

fn find_key_glass<M>(node: &crate::tree::Node<M>, target: Key) -> Option<bool> {
    if node.key == Some(target) {
        return Some(node.look.glass.is_some());
    }
    node.children
        .iter()
        .find_map(|child| find_key_glass(child, target))
}

#[test]
fn glass_apps_active_only_disables_app_glass_for_unfocused_window_and_restores_on_focus() {
    use crate::surface::WindowState;

    let extra_seen = Rc::new(Cell::new(None));
    let extra_for_app = Rc::clone(&extra_seen);
    let mut driver = Driver::new(move |sender| {
        Windowed::new(
            &sender,
            None,
            Made {
                options: WindowOptions::new().size(640, 480),
                about: About::default(),
                shortcuts: Vec::new(),
                keeps_running: false,
            },
            move |_| GlassFocusApp {
                active_only: Cell::new(true),
                main_glass: Cell::new(None),
                extra_glass: extra_for_app,
            },
        )
    });
    let card_glass = |driver: &Driver<Windowed<GlassFocusApp>>, surface: &str, card: &str| {
        find_key_glass(
            driver.root_of(Key::of(surface)).expect(surface),
            Key::of(card),
        )
    };

    assert_eq!(driver.with(|w| w.app().main_glass.get()), Some(false));
    assert_eq!(extra_seen.get(), Some(false));
    assert_eq!(card_glass(&driver, "main", "main-card"), Some(false));
    assert_eq!(card_glass(&driver, "tool", "extra-card"), Some(false));

    driver.with(|w| {
        w.send_window_message(AppWindowMessage::State(WindowState::default().active(true)));
    });
    driver.settle();
    assert_eq!(driver.with(|w| w.app().main_glass.get()), Some(true));
    assert_eq!(extra_seen.get(), Some(false));
    assert_eq!(card_glass(&driver, "main", "main-card"), Some(true));
    assert_eq!(card_glass(&driver, "tool", "extra-card"), Some(false));

    driver.with(|w| {
        w.send_window_message(AppWindowMessage::State(
            WindowState::default().active(false),
        ));
    });
    driver.settle();
    assert_eq!(driver.with(|w| w.app().main_glass.get()), Some(false));
    assert_eq!(card_glass(&driver, "main", "main-card"), Some(false));

    driver.send(false);
    assert_eq!(driver.with(|w| w.app().main_glass.get()), Some(true));
    assert_eq!(extra_seen.get(), Some(true));
}
